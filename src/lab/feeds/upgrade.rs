//! Turning a fresh TLS connection into a websocket, within a time limit.
//!
//! The upgrade is one HTTP request and one response. A server can finish TLS
//! and then say nothing, or send its response one byte at a time. Either would
//! hold the feed's thread, which then never sees a request to stop. So one
//! deadline covers the whole upgrade.
//!
//! The deadline has to sit below TLS: a single read of plaintext can wait for
//! many socket reads, each of which would restart an ordinary socket timeout.

use std::io::{self, ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use rustls::ClientConnection;
use serde_json::json;
use tungstenite::WebSocket;

use crate::eventlog::EventLog;
use crate::net::{Timed, TlsStream};
use crate::Error;

/// How long the whole upgrade may take, starting when TLS is ready.
pub const LIMIT: Duration = Duration::from_secs(10);

/// An open websocket's reads give up this often, so that its thread can check
/// the deadline, send pings, and notice a new 5-minute window.
const POLL: Duration = Duration::from_secs(1);

pub type Ws = WebSocket<Transport>;

/// The TLS stream under a websocket. Tungstenite keeps the stream it did the
/// upgrade on, along with any frames that arrived beside the response. So the
/// limit is a part of the stream that we switch off, not a wrapper to remove.
pub struct Transport {
    tls: TlsStream,
    /// None once the websocket is open.
    limit: Option<Limit>,
}

#[derive(Clone, Copy)]
struct Limit {
    total: Duration,
    deadline: Instant,
}

impl Limit {
    /// Do one step of the upgrade in whatever time is left.
    fn run<T>(
        self,
        tls: &mut TlsStream,
        step: &str,
        op: impl FnOnce(&mut rustls::Stream<ClientConnection, Timed>) -> io::Result<T>,
    ) -> io::Result<T> {
        let late = || io::Error::new(ErrorKind::TimedOut, format!("timed out {step}: not finished after {:?}", self.total));
        let left = self.deadline.saturating_duration_since(Instant::now());
        // Checked here too because rustls may need no socket call: it hides a
        // failed write until the next call, and can hold decrypted bytes.
        if left.is_zero() {
            return Err(late());
        }
        let mut sock = Timed::new(&mut tls.sock, left, left);
        op(&mut rustls::Stream::new(&mut tls.conn, &mut sock))
            .map_err(|e| if e.kind() == ErrorKind::TimedOut { late() } else { e })
    }
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.limit {
            Some(limit) => limit.run(&mut self.tls, "waiting for the response", |s| s.read(buf)),
            None => self.tls.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.limit {
            Some(limit) => limit.run(&mut self.tls, "sending the request", |s| s.write(buf)),
            None => self.tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.limit {
            Some(limit) => limit.run(&mut self.tls, "sending the request", |s| s.flush()),
            None => self.tls.flush(),
        }
    }
}

/// Upgrade `tls` to a websocket within `total`. On failure the connection is
/// closed, because tungstenite drops the stream.
pub fn open(log: &mut EventLog, conn: u64, tls: TlsStream, url: &str, total: Duration) -> Result<Ws, Error> {
    let limit = Limit { total, deadline: Instant::now() + total };
    let stream = Transport { tls, limit: Some(limit) };
    let (mut ws, resp) = tungstenite::client::client(url, stream).map_err(|e| format!("ws upgrade: {e}"))?;
    let stream = ws.get_mut();
    stream.limit = None;
    // The limit set both socket timeouts. Writes go back to having none.
    stream.tls.sock.set_write_timeout(None)?;
    stream.tls.sock.set_read_timeout(Some(POLL))?;
    log.write(conn, "ws_open", json!(resp.status().as_u16()))?;
    Ok(ws)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::lab::feeds::{keep_running, stopping, ws_read, ws_send, Watchdog, KRAKEN_CONN};
    use crate::net::tests::{ms, tls_pair, TempLog};
    use serde_json::Value;
    use std::net::TcpStream;
    use std::sync::mpsc;
    use std::thread;

    type ServerTls = rustls::StreamOwned<rustls::ServerConnection, TcpStream>;

    /// If the upgrade limit doesn't work, the servers below hang up after this
    /// long, which releases the client and fails the test.
    const OUTER: Duration = Duration::from_secs(20);
    const URL: &str = "wss://localhost/v2";

    fn sock(ws: &Ws) -> &TcpStream {
        &ws.get_ref().tls.sock
    }

    #[derive(Debug, PartialEq)]
    pub enum Ended {
        ClientHungUp,
        ServerGaveUp,
    }

    /// Wait for the client to hang up, or give up after OUTER.
    fn await_hangup(tls: &mut ServerTls) -> Ended {
        tls.sock.set_read_timeout(Some(OUTER)).unwrap();
        loop {
            match tls.sock.read(&mut [0; 4096]) {
                Ok(1..) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ended::ServerGaveUp,
                _ => return Ended::ClientHungUp,
            }
        }
    }

    fn read_request(tls: &mut ServerTls) -> String {
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            tls.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        String::from_utf8(request).unwrap()
    }

    fn key(request: &str) -> String {
        request.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap().to_string()
    }

    fn accept(key: &str) -> String {
        let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n")
    }

    /// An unmasked, unfragmented text frame, as servers send them.
    fn text_frame(text: &str) -> Vec<u8> {
        [&[0x81, u8::try_from(text.len()).unwrap()], text.as_bytes()].concat()
    }

    /// Read the request, call `asked`, and never answer.
    pub fn stall(asked: impl FnOnce() + Send) -> impl FnOnce(ServerTls) -> Ended + Send {
        move |mut tls| {
            read_request(&mut tls);
            asked();
            await_hangup(&mut tls)
        }
    }

    fn data(file: &TempLog, kind: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(&file.0).unwrap();
        let events = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap());
        events.filter(|e| e["kind"] == kind).map(|e| e["data"].clone()).collect()
    }

    /// The upgrade must fail because of its limit, and before the server ends.
    fn times_out(name: &str, total: Duration, step: &str, serve: impl FnOnce(ServerTls) -> Ended + Send + 'static) {
        let (mut log, file) = TempLog::new(name);
        let (tls, server) = tls_pair(&mut log, serve);
        let started = Instant::now();
        let error = open(&mut log, 2, tls, URL, total).err().expect("no upgrade happened").to_string();
        let took = started.elapsed();
        assert_eq!(server.join().unwrap(), Ended::ClientHungUp, "after {took:?}: {error}");
        assert!(took >= total, "{took:?}");
        assert_eq!(error, format!("ws upgrade: IO error: timed out {step}: not finished after {total:?}"));
        assert_eq!(file.kinds(), ["tcp_open", "tls_open"]);
        println!("{name}: client gave up after {took:?}");
    }

    #[test]
    fn a_silent_server_times_out() {
        times_out("up-silent", ms(300), "waiting for the response", stall(|| {}));
    }

    /// Send `next` every 400 ms. That is often enough to restart an idle
    /// timeout as long as the limit, and too slow for tungstenite's own check,
    /// which rejects a response once it has come in 64 tiny pieces.
    fn trickle(mut next: impl FnMut() -> io::Result<()>) -> Ended {
        let started = Instant::now();
        while started.elapsed() < OUTER {
            if next().is_err() {
                return Ended::ClientHungUp;
            }
            thread::sleep(ms(400));
        }
        Ended::ServerGaveUp
    }

    #[test]
    fn a_trickled_response_times_out() {
        times_out("up-trickle", ms(1500), "waiting for the response", |mut tls| {
            let response = accept(&key(&read_request(&mut tls)));
            let mut bytes = response.bytes();
            trickle(|| {
                tls.write_all(&[bytes.next().unwrap()])?;
                tls.flush()
            })
        });
    }

    /// Here rustls never has a whole record to hand up, so one read of
    /// plaintext makes many socket reads.
    #[test]
    fn a_trickled_tls_record_times_out() {
        times_out("up-record", ms(1500), "waiting for the response", |mut tls| {
            read_request(&mut tls);
            tls.sock.write_all(&[0x17, 3, 3, 0x40, 0]).unwrap(); // header: 16 kB follow
            trickle(|| tls.sock.write_all(&[0]))
        });
    }

    #[test]
    fn a_blocked_request_write_times_out() {
        let (mut log, file) = TempLog::new("up-write");
        let (ready, wait_ready) = mpsc::channel::<()>();
        let (returned, wait_returned) = mpsc::channel::<()>();
        let (mut tls, server) = tls_pair(&mut log, move |mut tls| {
            while tls.conn.is_handshaking() {
                tls.conn.complete_io(&mut tls.sock).unwrap();
            }
            // Read nothing more until the client has returned.
            ready.send(()).unwrap();
            match wait_returned.recv_timeout(OUTER) {
                Ok(()) => await_hangup(&mut tls),
                Err(_) => Ended::ServerGaveUp,
            }
        });
        wait_ready.recv_timeout(OUTER).unwrap();
        // Fill the socket's buffers. The kernel may still move bytes along for
        // a moment, so they are full once nothing fits for 200 ms.
        tls.sock.set_nonblocking(true).unwrap();
        let mut refused = 0;
        while refused < 20 {
            match tls.sock.write(&[0; 65536]) {
                Ok(_) => refused = 0,
                Err(e) => {
                    assert_eq!(e.kind(), ErrorKind::WouldBlock);
                    refused += 1;
                    thread::sleep(ms(10));
                }
            }
        }
        tls.sock.set_nonblocking(false).unwrap();

        let started = Instant::now();
        let error = open(&mut log, 2, tls, URL, ms(300)).err().expect("no upgrade happened").to_string();
        let took = started.elapsed();
        let _ = returned.send(());
        assert_eq!(server.join().unwrap(), Ended::ClientHungUp, "after {took:?}: {error}");
        assert!(took >= ms(300), "{took:?}");
        assert_eq!(error, "ws upgrade: IO error: timed out sending the request: not finished after 300ms");
        assert_eq!(file.kinds(), ["tcp_open", "tls_open"]);
        println!("up-write: client gave up after {took:?}");
    }

    #[test]
    fn an_upgrade_keeps_early_frames_and_leaves_no_limit_behind() {
        let (mut log, file) = TempLog::new("up-ok");
        let (go, wait_go) = mpsc::channel::<()>();
        let (tls, server) = tls_pair(&mut log, move |mut tls| {
            let response = accept(&key(&read_request(&mut tls)));
            // One write, so the response and the frame share a TLS record.
            tls.write_all(&[response.as_bytes(), &text_frame("early")].concat()).unwrap();
            wait_go.recv_timeout(OUTER).unwrap();
            tls.write_all(&text_frame("later")).unwrap();
            await_hangup(&mut tls)
        });
        let total = Duration::from_secs(2);
        let started = Instant::now();
        let mut ws = open(&mut log, 2, tls, URL, total).unwrap();
        assert_eq!(sock(&ws).read_timeout().unwrap(), Some(Duration::from_secs(1)));
        assert_eq!(sock(&ws).write_timeout().unwrap(), None);

        let mut dog = Watchdog::new();
        assert_eq!(ws_read(&mut log, 2, &mut ws, &mut dog).unwrap().as_deref(), Some("early"));
        // Stay quiet until the upgrade's limit is well past.
        while started.elapsed() < total + ms(500) {
            let quiet = Instant::now();
            assert_eq!(ws_read(&mut log, 2, &mut ws, &mut dog).unwrap(), None);
            let quiet = quiet.elapsed();
            assert!(quiet >= ms(900) && quiet < OUTER, "{quiet:?}");
            println!("up-ok: quiet read returned after {quiet:?}");
        }
        ws_send(&mut log, 2, &mut ws, "still open".into()).unwrap();
        go.send(()).unwrap();
        let later = (0..20).find_map(|_| ws_read(&mut log, 2, &mut ws, &mut dog).unwrap());
        assert_eq!(later.as_deref(), Some("later"));
        assert_eq!(file.kinds(), ["tcp_open", "tls_open", "ws_open", "ws_out"]);
        assert_eq!(data(&file, "ws_open"), [101]);
        drop(ws);
        assert_eq!(server.join().unwrap(), Ended::ClientHungUp);
    }

    #[test]
    fn a_refused_upgrade_is_logged_without_the_request() {
        let wrong_key = |_: &str| accept("not the client's key");
        let forbidden = |key: &str| format!("HTTP/1.1 403 Forbidden\r\nX-Echo: {key}\r\nContent-Length: 0\r\n\r\n");
        let cases: [(&str, fn(&str) -> String, &str); 2] = [
            ("up-accept", wrong_key, "ws upgrade: WebSocket protocol error: Key mismatch in \"Sec-WebSocket-Accept\" header"),
            ("up-403", forbidden, "ws upgrade: HTTP error: 403 Forbidden"),
        ];
        for (name, response, expected) in cases {
            let (mut log, file) = TempLog::new(name);
            // The retry delay outlasts this deadline, so there is one attempt.
            let deadline = Some(Instant::now() + ms(500));
            let mut servers = Vec::new();
            keep_running(KRAKEN_CONN, name, &mut log, deadline, |log, _| {
                let (tls, server) = tls_pair(log, move |mut tls| {
                    let key = key(&read_request(&mut tls));
                    tls.write_all(response(&key).as_bytes()).unwrap();
                    (key, await_hangup(&mut tls))
                });
                servers.push(server);
                open(log, KRAKEN_CONN, tls, URL, OUTER).map(|_| ())
            }).unwrap();
            assert_eq!(servers.len(), 1);
            let (key, ended) = servers.pop().unwrap().join().unwrap();
            assert_eq!(ended, Ended::ClientHungUp);
            assert_eq!(file.kinds(), ["tcp_open", "tls_open", "feed_error"]);
            assert_eq!(data(&file, "feed_error"), [expected]);
            assert!(!std::fs::read_to_string(&file.0).unwrap().contains(&key));
        }
    }

    #[test]
    fn a_feed_recovers_from_a_stalled_upgrade() {
        let (mut log, file) = TempLog::new("up-retry");
        let mut servers = Vec::new();
        let deadline = Some(Instant::now() + Duration::from_secs(8));
        keep_running(KRAKEN_CONN, "up-retry", &mut log, deadline, |log, d| {
            if servers.is_empty() {
                let (tls, server) = tls_pair(log, stall(|| {}));
                servers.push(server);
                return open(log, KRAKEN_CONN, tls, URL, ms(300)).map(|_| ());
            }
            let (tls, server) = tls_pair(log, |mut tls| {
                let response = accept(&key(&read_request(&mut tls)));
                tls.write_all(&[response.as_bytes(), &text_frame("hello")].concat()).unwrap();
                await_hangup(&mut tls)
            });
            servers.push(server);
            let mut ws = open(log, KRAKEN_CONN, tls, URL, OUTER)?;
            let text = ws_read(log, KRAKEN_CONN, &mut ws, &mut Watchdog::new())?;
            log.write(KRAKEN_CONN, "ws_in", json!(text))?;
            while !stopping(d) {
                thread::sleep(ms(10));
            }
            Ok(())
        }).unwrap();
        let ended: Vec<_> = servers.into_iter().map(|s| s.join().unwrap()).collect();
        assert_eq!(ended, [Ended::ClientHungUp, Ended::ClientHungUp]);
        assert_eq!(
            file.kinds(),
            ["tcp_open", "tls_open", "feed_error", "tcp_open", "tls_open", "ws_open", "ws_in"]
        );
        assert_eq!(data(&file, "ws_in"), ["hello"]);
        // Two connections, not one used twice.
        let opened = data(&file, "tcp_open");
        assert_ne!(opened[0]["peer"], opened[1]["peer"]);
    }
}

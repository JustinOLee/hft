//! Opening encrypted connections, shared by the websocket and the REST client.
//!
//!   TCP     a reliable byte pipe to host:443                  (std::net)
//!   TLS     encrypts that pipe and proves who the server is   (rustls)
//!
//! These calls block, so every step has a time limit. The exception is the DNS
//! lookup: the standard library offers no way to limit it.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::json;

use crate::eventlog::EventLog;
use crate::Error;

/// A TLS session wrapped around a TCP socket. Reading from it gives plaintext.
pub type TlsStream = StreamOwned<ClientConnection, TcpStream>;

/// An extra HTTP header for a request.
pub struct Header {
    pub name: String,
    pub value: String,
    /// Secret values are replaced with "<redacted>" in the log. The log is
    /// a record of what happened, and must never become a credential store.
    pub secret: bool,
}

impl Header {
    pub fn public(name: &str, value: &str) -> Header {
        Header { name: name.into(), value: value.into(), secret: false }
    }
    pub fn secret(name: &str, value: &str) -> Header {
        Header { name: name.into(), value: value.into(), secret: true }
    }
}

/// Append `Name: value\r\n` lines, blanking secret values if `redact`.
pub fn push_headers(out: &mut String, headers: &[Header], redact: bool) {
    for h in headers {
        let value = if redact && h.secret { "<redacted>" } else { h.value.as_str() };
        out.push_str(&format!("{}: {}\r\n", h.name, value));
    }
}

/// How long each blocking step may take. Tests pass shorter ones.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// TCP connect, shared by all of the host's addresses.
    pub connect: Duration,
    /// The whole TLS handshake.
    pub handshake: Duration,
    /// HTTP: the longest wait during which no byte moves.
    pub idle: Duration,
    /// HTTP: sending one request and reading its whole response.
    pub exchange: Duration,
}

pub const LIMITS: Limits = Limits {
    connect: Duration::from_secs(10),
    handshake: Duration::from_secs(10),
    idle: Duration::from_secs(10),
    exchange: Duration::from_secs(30),
};

/// A blocking socket with two limits: `idle` for each read or write, and
/// `total` for everything. A socket timeout alone can't do the second: a server
/// sending one byte a second would restart it forever.
pub struct Timed<'a> {
    sock: &'a mut TcpStream,
    idle: Duration,
    total: Duration,
    deadline: Instant,
    /// Set once a limit is hit; every later call then fails at once. rustls
    /// hides some write errors until the next call, which would wait again.
    expired: Option<String>,
}

impl<'a> Timed<'a> {
    pub fn new(sock: &'a mut TcpStream, idle: Duration, total: Duration) -> Timed<'a> {
        Timed { sock, idle, total, deadline: Instant::now() + total, expired: None }
    }

    /// Remove the socket timeouts again, for whoever uses the socket next.
    fn clear(self) -> io::Result<()> {
        self.sock.set_read_timeout(None)?;
        self.sock.set_write_timeout(None)
    }

    fn limited<T>(
        &mut self,
        set_timeout: fn(&TcpStream, Option<Duration>) -> io::Result<()>,
        mut op: impl FnMut(&mut TcpStream) -> io::Result<T>,
    ) -> io::Result<T> {
        let idle_end = Instant::now() + self.idle;
        while self.expired.is_none() {
            let now = Instant::now();
            if now >= self.deadline {
                self.expired = Some(format!("timed out: not finished after {:?}", self.total));
            } else if now >= idle_end {
                self.expired = Some(format!("timed out: no progress for {:?}", self.idle));
            } else {
                set_timeout(self.sock, Some(idle_end.min(self.deadline) - now))?;
                match op(self.sock) {
                    // WouldBlock is how a socket timeout reports itself. A
                    // signal interrupts any call that has a timeout, even
                    // where it would otherwise be restarted. Neither is an
                    // answer: go round and check the limits.
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    result => return result,
                }
            }
        }
        Err(io::Error::new(ErrorKind::TimedOut, self.expired.clone().unwrap_or_default()))
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.limited(TcpStream::set_read_timeout, |sock| sock.read(buf))
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.limited(TcpStream::set_write_timeout, |sock| sock.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(()) // a TcpStream has no buffer of its own
    }
}

/// Try each address in turn. Each gets an equal share of the time left, so one
/// dead address can't use up the limit before a working one is tried.
fn connect_tcp(addrs: &[SocketAddr], limit: Duration) -> io::Result<TcpStream> {
    let deadline = Instant::now() + limit;
    let mut last = io::Error::new(ErrorKind::NotFound, "no address for host");
    for (i, addr) in addrs.iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // At least 1 ms: a zero timeout is an error.
        let share = (left / (addrs.len() - i) as u32).max(Duration::from_millis(1));
        match TcpStream::connect_timeout(addr, share) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Open TCP, then TLS, to host:443, logging each step. The socket comes back
/// without timeouts; callers set the ones they want.
pub fn tls_connect(log: &mut EventLog, conn: u64, host: &str) -> Result<TlsStream, Error> {
    log.write(conn, "tcp_connect", json!({ "host": host, "port": 443 }))?;
    let addrs: Vec<SocketAddr> =
        (host, 443).to_socket_addrs().map_err(|e| format!("DNS lookup of {host}: {e}"))?.collect();
    // Trust the same root certificate authorities Mozilla's browsers trust.
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    connect_to(log, conn, host, &addrs, roots, LIMITS)
}

fn connect_to(
    log: &mut EventLog,
    conn: u64,
    host: &str,
    addrs: &[SocketAddr],
    roots: RootCertStore,
    limits: Limits,
) -> Result<TlsStream, Error> {
    // ---- TCP ---------------------------------------------------------------
    let tcp = connect_tcp(addrs, limits.connect).map_err(|e| format!("TCP connect to {host}: {e}"))?;
    // Nagle's algorithm delays small writes to batch them into fewer packets.
    // That trades latency for efficiency, which is the wrong trade for us.
    tcp.set_nodelay(true)?;
    log.write(
        conn,
        "tcp_open",
        json!({ "local": tcp.local_addr()?.to_string(), "peer": tcp.peer_addr()?.to_string() }),
    )?;

    // ---- TLS ---------------------------------------------------------------
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    // The server name is used to check the certificate (and sent as SNI).
    let server_name = ServerName::try_from(host.to_string())?;
    let tls_conn = ClientConnection::new(Arc::new(config), server_name)?;
    let mut tls = StreamOwned::new(tls_conn, tcp);

    // rustls would handshake lazily on first use. We drive it to completion
    // now so the log shows exactly when the encrypted channel is ready.
    let mut sock = Timed::new(&mut tls.sock, limits.handshake, limits.handshake);
    while tls.conn.is_handshaking() {
        tls.conn.complete_io(&mut sock).map_err(|e| format!("TLS handshake with {host}: {e}"))?;
    }
    sock.clear()?;
    log.write(
        conn,
        "tls_open",
        json!({
            "version": format!("{:?}", tls.conn.protocol_version()),
            "cipher": format!("{:?}", tls.conn.negotiated_cipher_suite().map(|s| s.suite())),
        }),
    )?;
    Ok(tls)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};

    /// Short enough to test with. The rest are far away, so that a test which
    /// passes shows that the right limit fired.
    const FAR: Duration = Duration::from_secs(60);
    pub const FAR_LIMITS: Limits = Limits { connect: FAR, handshake: FAR, idle: FAR, exchange: FAR };

    pub fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    pub struct TempLog(pub String);

    impl TempLog {
        pub fn new(name: &str) -> (EventLog, TempLog) {
            let path = std::env::temp_dir().join(format!("hft-net-{name}-{}.log", std::process::id()));
            let path = path.to_str().unwrap().to_string();
            let _ = std::fs::remove_file(&path);
            (EventLog::create(&path).unwrap(), TempLog(path))
        }
        pub fn kinds(&self) -> Vec<String> {
            let text = std::fs::read_to_string(&self.0).unwrap();
            let kind = |l| serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"].as_str().unwrap().to_string();
            text.lines().map(kind).collect()
        }
    }

    impl Drop for TempLog {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A loopback server for one connection. It ends when `serve` returns.
    pub fn server<T: Send + 'static>(
        serve: impl FnOnce(TcpStream) -> T + Send + 'static,
    ) -> (SocketAddr, JoinHandle<T>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        (addr, thread::spawn(move || serve(listener.accept().unwrap().0)))
    }

    /// Say nothing until the client hangs up.
    pub fn silent(mut sock: TcpStream) {
        while matches!(sock.read(&mut [0; 4096]), Ok(1..)) {}
    }

    /// Send `start`, then a zero byte every 5 ms until the client hangs up.
    pub fn trickle(start: &'static [u8]) -> impl FnOnce(TcpStream) + Send {
        move |mut sock| {
            sock.write_all(start).unwrap();
            while sock.write_all(&[b'0']).is_ok() {
                thread::sleep(ms(5));
            }
        }
    }

    /// One DER value: tag, length, contents.
    fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        let mut out = vec![tag];
        match body.len() {
            n @ 0..=127 => out.push(n as u8),
            n @ 128..=255 => out.extend([0x81, n as u8]),
            n => out.extend([0x82, (n >> 8) as u8, n as u8]),
        }
        out.extend(body);
        out
    }

    /// A throwaway TLS identity for "localhost", built from fixed bytes so that
    /// no key file is needed. Only the tests trust it.
    fn identity() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        use ed25519_dalek::{Signer, SigningKey};
        let key = SigningKey::from_bytes(&[7; 32]);
        let ed25519 = der(0x30, &[&[0x06, 3, 0x2b, 0x65, 0x70]]);
        let bits = |b: &[u8]| der(0x03, &[&[0], b]);
        let name = der(0x30, &[&der(0x31, &[&der(0x30, &[&[0x06, 3, 0x55, 4, 3], &der(0x0c, &[b"localhost"])])])]);
        let alt_name = der(0x30, &[&[0x06, 3, 0x55, 0x1d, 0x11], &der(0x04, &[&der(0x30, &[&der(0x82, &[b"localhost"])])])]);
        let body = der(0x30, &[
            &der(0xa0, &[&[2, 1, 2]]), // version 3
            &[2, 1, 1],                // serial number
            &ed25519,
            &name, // issuer: itself
            &der(0x30, &[&der(0x17, &[b"000101000000Z"]), &der(0x17, &[b"491231235959Z"])]),
            &name,
            &der(0x30, &[&ed25519, &bits(key.verifying_key().as_bytes())]),
            &der(0xa3, &[&der(0x30, &[&alt_name])]),
        ]);
        let cert = der(0x30, &[&body, &ed25519, &bits(&key.sign(&body).to_bytes())]);
        let pkcs8 = der(0x30, &[&[2, 1, 0], &ed25519, &der(0x04, &[&der(0x04, &[&key.to_bytes()])])]);
        (cert.into(), PrivatePkcs8KeyDer::from(pkcs8).into())
    }

    /// A connected client and the server's end of the same TLS session.
    pub fn tls_pair<T: Send + 'static>(
        log: &mut EventLog,
        serve: impl FnOnce(StreamOwned<rustls::ServerConnection, TcpStream>) -> T + Send + 'static,
    ) -> (TlsStream, JoinHandle<T>) {
        let (cert, key) = identity();
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone()).unwrap();
        let config = rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(vec![cert], key).unwrap();
        let (addr, thread) = server(move |sock| {
            serve(StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), sock))
        });
        let tls = connect_to(log, 2, "localhost", &[addr], roots, FAR_LIMITS);
        (tls.unwrap(), thread)
    }

    fn handshake_error(name: &str, serve: impl FnOnce(TcpStream) + Send + 'static) -> String {
        let (mut log, file) = TempLog::new(name);
        let (addr, thread) = server(serve);
        let limits = Limits { handshake: ms(150), ..FAR_LIMITS };
        let started = Instant::now();
        let result = connect_to(&mut log, 2, "localhost", &[addr], RootCertStore::empty(), limits);
        let error = result.err().expect("no handshake happened").to_string();
        assert!(started.elapsed() >= ms(150));
        thread.join().unwrap(); // the client really hung up
        assert_eq!(file.kinds(), ["tcp_open"]);
        error
    }

    #[test]
    fn a_silent_server_fails_the_handshake() {
        let error = handshake_error("silent", silent);
        assert!(error.contains("TLS handshake") && error.contains("timed out"), "{error}");
    }

    #[test]
    fn a_trickling_server_fails_the_handshake() {
        // The header of a 16 kB handshake record, which then takes forever.
        let error = handshake_error("trickle", trickle(&[0x16, 3, 3, 0x40, 0]));
        assert!(error.contains("TLS handshake") && error.contains("not finished"), "{error}");
    }

    #[test]
    fn a_connected_socket_has_no_timeouts() {
        let (mut log, file) = TempLog::new("ok");
        let (tls, thread) = tls_pair(&mut log, |mut tls| tls.read(&mut [0; 1]).is_ok());
        assert_eq!(tls.sock.read_timeout().unwrap(), None);
        assert_eq!(tls.sock.write_timeout().unwrap(), None);
        assert_eq!(file.kinds(), ["tcp_open", "tls_open"]);
        drop(tls);
        thread.join().unwrap();
    }

    /// Linux drops connection attempts once a listener's queue is full, so
    /// connecting hangs, just as it does with an unreachable host.
    #[cfg(target_os = "linux")]
    #[test]
    fn unreachable_addresses_share_the_connect_limit() {
        use std::os::fd::AsRawFd;
        let full = TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: a plain system call on a listening socket we own.
        assert_eq!(unsafe { libc::listen(full.as_raw_fd(), 0) }, 0);
        let dead = full.local_addr().unwrap();
        let _queued: Vec<_> = (0..3).filter_map(|_| TcpStream::connect_timeout(&dead, ms(50)).ok()).collect();

        let started = Instant::now();
        let error = connect_tcp(&[dead, dead], ms(200)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut, "{error}");
        assert!(started.elapsed() >= ms(190) && started.elapsed() < FAR);

        // A dead address leaves time for one that works.
        let good = TcpListener::bind("127.0.0.1:0").unwrap();
        let good = good.local_addr().map(|a| (good, a)).unwrap();
        let tcp = connect_tcp(&[dead, good.1], Duration::from_secs(4)).unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), good.1);
    }
}

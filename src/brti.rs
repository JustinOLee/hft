//! Bounded, market-data-only capture. Keep the two sockets on independent
//! readers so bursts of book traffic don't delay reading the index.
use crate::{
    eventlog::EventLog,
    kalshi::{Credentials, Env, WS_PATH},
    net, Error,
};
use serde_json::{json, Value};
use std::{
    io::ErrorKind,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tungstenite::{client::IntoClientRequest, Message};

const EXTERNAL: &str = "/trade-api/v2/external-feeds";

/// The longest a connection may go without a data frame or a Ping. Kalshi
/// sends a `heartbeat` Ping after 10 s without sending data, and either one
/// restarts that timer, so a healthy connection is never quiet for much more
/// than 10 s. The other 5 s allow for network and scheduling delay. One missing
/// Ping proves nothing by itself, and a Pong does not restart Kalshi's timer.
/// brti_capture.py applies the same limit to the log.
const MAX_SILENCE: Duration = Duration::from_secs(15);

/// A dead connection and a quiet market both deliver nothing; only the missing
/// heartbeat tells them apart. Times come from the caller, on the monotonic
/// clock, so the rule can be tested without waiting.
struct Liveness {
    heard_at: Instant,
}

impl Liveness {
    /// Silence of exactly the limit passes; anything longer fails.
    fn check(&self, now: Instant) -> Result<(), Error> {
        let silence = now.saturating_duration_since(self.heard_at);
        if silence > MAX_SILENCE {
            return Err(format!(
                "no data or Ping for {:.3} s (limit {} s)",
                silence.as_secs_f64(),
                MAX_SILENCE.as_secs()
            )
            .into());
        }
        Ok(())
    }

    /// A data frame or Ping arrived. It does not excuse the wait before it.
    fn heard(&mut self, now: Instant) -> Result<(), Error> {
        self.check(now)?;
        self.heard_at = now;
        Ok(())
    }
}

pub fn record(args: &[String]) -> Result<(), Error> {
    let [ticker, seconds, dir] = args else {
        return Err("usage: hft brti-record KXBTC15M-TICKER SECONDS NEW_DIR".into());
    };
    let duration = seconds.parse::<u64>()?;
    if !(1..=1200).contains(&duration) || !ticker.starts_with("KXBTC15M-") || ticker.len() <= 9 {
        return Err("expected a KXBTC15M ticker and 1..1200 seconds".into());
    }
    let creds = crate::load_credentials()?;
    if !matches!(creds.env, Env::Prod) {
        return Err("external feed capture requires prod market data".into());
    }
    std::fs::create_dir(dir)?;
    let end = Instant::now() + Duration::from_secs(duration);
    let feeds = [
        (
            "book",
            1,
            WS_PATH,
            json!({"channels":["orderbook_delta"],"market_tickers":[ticker]}),
        ),
        (
            "brti",
            2,
            EXTERNAL,
            json!({"channels":["cfbenchmarks_value"],"index_ids":["BRTI"]}),
        ),
    ];
    thread::scope(|scope| {
        let mut handles = vec![];
        for (name, id, path, params) in feeds {
            let creds = &creds;
            handles.push(scope.spawn(move || -> Result<(), Error> {
                let start = json!({"version":1,"feed":name,"ticker":ticker,"seconds":duration,"path":path});
                capture(Path::new(dir), name, id, start, |log| {
                    listen(creds, log, id, path, params, end)
                })
                .inspect_err(|e| eprintln!("{name}: {e}"))
            }));
        }
        let mut ok = true;
        for handle in handles {
            ok &= handle.join().map_err(|_| "reader panicked")?.is_ok();
        }
        if !ok {
            return Err("incomplete capture".into());
        }
        Ok(())
    })
}
/// One feed's file, from `start` to a finished gzip trailer. A reader that
/// fails is recorded as `ok: false`. If the file itself cannot be completed the
/// capture fails too, and the offline reader rejects what was left behind.
fn capture(
    dir: &Path,
    name: &str,
    id: u64,
    start: Value,
    read: impl FnOnce(&mut EventLog) -> Result<(), Error>,
) -> Result<(), Error> {
    let file = dir.join(format!("{name}.log.gz"));
    let mut log = EventLog::create(file.to_str().ok_or("invalid path")?)?;
    log.write(id, "start", start)?;
    let result = read(&mut log);
    log.write(id, "capture_end", json!({"ok":result.is_ok()}))
        .and_then(|()| log.finish())
        .map_err(|e| match &result {
            Ok(()) => format!("could not finish {}: {e}", file.display()),
            Err(read) => format!("{read}; also could not finish {}: {e}", file.display()),
        })?;
    result
}
fn listen(
    creds: &Credentials,
    log: &mut EventLog,
    id: u64,
    path: &str,
    params: Value,
    end: Instant,
) -> Result<(), Error> {
    let host = creds.env.ws_host();
    let stream = net::tls_connect(log, id, host)?;
    stream.sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream
        .sock
        .set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut request = format!("wss://{host}{path}").into_client_request()?;
    for h in creds.auth_headers(crate::now_ms(), "GET", path) {
        request.headers_mut().insert(
            tungstenite::http::HeaderName::from_bytes(h.name.as_bytes())?,
            h.value.parse()?,
        );
    }
    let (mut ws, _) =
        tungstenite::client(request, stream).map_err(|e| format!("upgrade failed: {e}"))?;
    ws.get_ref()
        .sock
        .set_read_timeout(Some(Duration::from_millis(500)))?;
    let cmd = json!({"id":1,"cmd":"subscribe","params":params}).to_string();
    log.write(id, "ws_out", json!(cmd))?;
    ws.send(Message::text(cmd))?;
    let expected = if path == WS_PATH {
        "orderbook_snapshot"
    } else {
        "cfbenchmarks_value"
    };
    let live = follow(log, id, expected, Instant::now(), end, || {
        let message = ws.read();
        let at = Instant::now();
        // tungstenite queued the Pong while reading; send it now.
        if matches!(message, Ok(Message::Ping(_))) {
            ws.flush()?;
        }
        Ok((at, message))
    })?;
    let _ = ws.close(None);
    // Replying and closing can block: don't succeed if already over the limit.
    live.check(Instant::now())
}

/// Log what arrives from `subscribed` until `end`. `read` returns each result
/// of the socket read, timeouts included, with the time it returned.
fn follow(
    log: &mut EventLog,
    id: u64,
    expected: &str,
    subscribed: Instant,
    end: Instant,
    mut read: impl FnMut() -> Result<(Instant, tungstenite::Result<Message>), Error>,
) -> Result<Liveness, Error> {
    let mut live = Liveness { heard_at: subscribed };
    let mut now = subscribed;
    let mut seen = false;
    while now < end {
        let (at, message) = read()?;
        now = at;
        match message {
            Ok(Message::Text(t)) => {
                log.write(id, "ws_in", json!(t.as_str()))?;
                live.heard(now)?;
                let v: Value = serde_json::from_str(&t)?;
                if v["type"] == "error" {
                    return Err(format!("subscription error code {}", v["msg"]["code"]).into());
                }
                seen |= v["type"] == expected;
            }
            Ok(Message::Ping(p)) => {
                log.write(id, "ws_ping", json!(p.len()))?;
                live.heard(now)?;
            }
            Ok(Message::Close(_)) => return Err("early close".into()),
            Ok(Message::Binary(_)) => return Err("unexpected binary frame".into()),
            // Pongs and read timeouts show nothing new about the connection.
            Ok(_) => live.check(now)?,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                live.check(now)?
            }
            Err(e) => return Err(e.into()),
        }
    }
    if !seen {
        return Err("no expected market data".into());
    }
    Ok(live)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::File, io::Read, path::PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hft-brti-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn a_finished_capture_is_complete_gzip_ending_in_capture_end() {
        let dir = scratch("ok");
        capture(&dir, "book", 1, json!({"version":1}), |log| {
            Ok(log.write(1, "ws_in", json!("{}"))?)
        })
        .unwrap();
        let file = dir.join("book.log.gz");
        let test = std::process::Command::new("gzip").arg("-t").arg(&file).status().unwrap();
        assert!(test.success());
        let mut text = String::new();
        flate2::read::GzDecoder::new(File::open(file).unwrap()).read_to_string(&mut text).unwrap();
        let events: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(events.len(), 3);
        assert_eq!(events[2]["kind"], "capture_end");
        assert_eq!(events[2]["data"]["ok"], true);
        assert!(events.iter().all(|e| e.get("lab_seq").is_none()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_trailer_that_cannot_be_written_fails_the_capture() {
        let dir = scratch("full");
        let error = capture(&dir, "book", 1, json!({"version":1}), |log| {
            log.fill_disk();
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("could not finish"), "{error}");
        // What reached the real file has no trailer, so it cannot look complete.
        let file = File::open(dir.join("book.log.gz")).unwrap();
        assert!(flate2::read::GzDecoder::new(file).read_to_end(&mut Vec::new()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    enum Frame {
        Data,
        Ping,
        Pong,
        Nothing,
    }

    /// Run a book capture on a pretend clock. Each step is (seconds after
    /// subscribing, what the read returned). Data at 0 s is added first, and
    /// the capture ends at the last step. Returns the result and the log.
    fn run(name: &str, steps: Vec<(f64, Frame)>) -> (Result<(), Error>, Vec<Value>) {
        let dir = scratch(name);
        let subscribed = Instant::now();
        let at = move |s: f64| subscribed + Duration::from_secs_f64(s);
        let end = at(steps.last().unwrap().0);
        let mut steps = std::iter::once((0.0, Frame::Data)).chain(steps);
        let result = capture(&dir, "book", 1, json!({"version":1}), |log| {
            follow(log, 1, "orderbook_snapshot", subscribed, end, || {
                let (s, frame) = steps.next().expect("read after the end");
                let message = match frame {
                    Frame::Data => Ok(Message::text(r#"{"type":"orderbook_snapshot"}"#)),
                    Frame::Ping => Ok(Message::Ping("heartbeat".into())),
                    Frame::Pong => Ok(Message::Pong("x".into())),
                    Frame::Nothing => Err(tungstenite::Error::Io(ErrorKind::WouldBlock.into())),
                };
                Ok((at(s), message))
            })
            .map(|_| ())
        });
        let mut text = String::new();
        let file = File::open(dir.join("book.log.gz")).unwrap();
        flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        (result, text.lines().map(|l| serde_json::from_str(l).unwrap()).collect())
    }

    fn assert_silent(name: &str, steps: Vec<(f64, Frame)>, silence: &str) {
        let (result, events) = run(name, steps);
        let error = result.unwrap_err().to_string();
        assert!(error.contains(silence), "{error}");
        assert_eq!(events.last().unwrap()["data"]["ok"], false);
    }

    #[test]
    fn a_quiet_book_with_heartbeats_is_a_good_capture() {
        let (result, events) = run("quiet", vec![
            (10.0, Frame::Ping),
            (15.0, Frame::Nothing),
            (20.0, Frame::Ping),
            (30.0, Frame::Ping),
            (31.0, Frame::Nothing),
        ]);
        result.unwrap();
        let pings: Vec<_> = events.iter().filter(|e| e["kind"] == "ws_ping").collect();
        assert_eq!(pings.len(), 3);
        assert_eq!(pings[0]["data"], 9);
        assert_eq!(events.last().unwrap()["data"]["ok"], true);
    }

    #[test]
    fn silence_fails_the_capture_and_says_how_long() {
        // The next step would be a heartbeat: the capture has already failed.
        let steps = vec![(14.5, Frame::Nothing), (15.5, Frame::Nothing), (16.0, Frame::Ping)];
        assert_silent("dead", steps, "15.500 s");
    }

    #[test]
    fn pongs_do_not_count() {
        let steps = vec![(5.0, Frame::Pong), (10.0, Frame::Pong), (15.5, Frame::Pong), (20.0, Frame::Ping)];
        assert_silent("pongs", steps, "15.500 s");
    }

    #[test]
    fn a_late_frame_does_not_excuse_the_silence_before_it() {
        assert_silent("late-data", vec![(17.0, Frame::Data), (18.0, Frame::Nothing)], "17.000 s");
        assert_silent("late-ping", vec![(17.0, Frame::Ping), (18.0, Frame::Nothing)], "17.000 s");
    }

    #[test]
    fn silence_at_the_very_end_fails() {
        let steps = vec![(10.0, Frame::Ping), (24.0, Frame::Nothing), (26.0, Frame::Nothing)];
        assert_silent("tail", steps, "16.000 s");
    }

    #[test]
    fn the_limit_itself_passes_and_anything_longer_fails() {
        let start = Instant::now();
        let live = Liveness { heard_at: start };
        live.check(start + MAX_SILENCE).unwrap();
        assert!(live.check(start + MAX_SILENCE + Duration::from_nanos(1)).is_err());
    }
}

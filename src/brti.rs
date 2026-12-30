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
    let mut seen = false;
    while Instant::now() < end {
        match ws.read() {
            Ok(Message::Text(t)) => {
                log.write(id, "ws_in", json!(t.as_str()))?;
                let v: Value = serde_json::from_str(&t)?;
                if v["type"] == "error" {
                    return Err(format!("subscription error code {}", v["msg"]["code"]).into());
                }
                seen |= v["type"]
                    == if path == WS_PATH {
                        "orderbook_snapshot"
                    } else {
                        "cfbenchmarks_value"
                    };
            }
            Ok(Message::Ping(_)) => ws.flush()?,
            Ok(Message::Close(_)) => return Err("early close".into()),
            Ok(Message::Binary(_)) => return Err("unexpected binary frame".into()),
            Ok(_) => (),
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(e) => return Err(e.into()),
        }
    }
    let _ = ws.close(None);
    if !seen {
        return Err("no expected market data".into());
    }
    Ok(())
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
}

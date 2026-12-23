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
                let file = Path::new(dir).join(format!("{name}.log"));
                let mut log = EventLog::create(file.to_str().ok_or("invalid path")?)?;
                log.write(
                    id,
                    "start",
                    json!({"version":1,"feed":name,"ticker":ticker,"seconds":duration,"path":path}),
                )?;
                let result = listen(creds, &mut log, id, path, params, end);
                if let Err(e) = &result {
                    eprintln!("{name}: {e}");
                }
                log.write(id, "capture_end", json!({"ok":result.is_ok()}))?;
                result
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

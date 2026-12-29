//! The lab's recorder: public market data only. No keys, no orders, no money.
//!
//! Three feeds, each on its own thread, each writing its own log file:
//!
//!   coinbase.log.gz    BTC-USD ticker from Coinbase (the "spot" price)
//!   kraken.log.gz      BTC/USD best bid/ask from Kraken (a second opinion)
//!   polymarket.log.gz  order books for Polymarket's 5-minute
//!                   "Bitcoin Up or Down" markets, plus which market is which
//!                   ("market" events) and how each one ended ("resolution")
//!
//! Files are gzip-compressed (about 10x smaller; Polymarket's feed is
//! ~3 GB/hour raw). `gunzip -c file.gz | less` to read one.
//!
//! A session is a folder of these files. merge.rs reads them back as one
//! stream, in time order, so backtests see events exactly as they happened.
//!
//! These threads are the edge of the system, so they may read the clock.
//! The simulator (sim.rs) never does.
//!
//! Note: Polymarket's main exchange doesn't let US residents trade. Reading
//! its public data is fine, and that's all we do. For real money later,
//! Kalshi has a similar market (KXBTC15M, every 15 minutes).

use std::collections::BTreeSet;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use crate::eventlog::{now_nanos, EventLog};
use crate::http;
use crate::net::{self, TlsStream};
use crate::Error;

pub const SESSION_CONN: u64 = 0;
pub const COINBASE_CONN: u64 = 10;
pub const KRAKEN_CONN: u64 = 11;
pub const POLY_WS_CONN: u64 = 20;
pub const POLY_REST_CONN: u64 = 21;

/// Each Polymarket market covers 5 minutes, starting on a multiple of 300 s.
pub const WINDOW_S: u64 = 300;

const COINBASE_HOST: &str = "ws-feed.exchange.coinbase.com";
const KRAKEN_HOST: &str = "ws.kraken.com";
const POLY_WS_HOST: &str = "ws-subscriptions-clob.polymarket.com";
const POLY_REST_HOST: &str = "gamma-api.polymarket.com";

/// Every feed the recorder knows, in the default order.
pub const ALL_FEEDS: &[&str] = &["coinbase", "kraken", "polymarket"];

// The CLI runs one recorder per process. The handler only stores a flag.
//
// An in-flight blocking call must return before its worker can see that flag
// and finish the compressor. WebSocket reads time out after 1 s, but DNS,
// TCP connect, TLS and WebSocket handshakes, HTTP requests and socket writes
// have no timeout of ours, so a silent server can hold a worker indefinitely.
// A second Ctrl-C therefore kills the process (SA_RESETHAND), leaving any
// unfinished log without its feed_end and gzip trailer.
static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
struct InterruptHandler(libc::sigaction);

#[cfg(unix)]
impl InterruptHandler {
    fn install() -> io::Result<Self> {
        extern "C" fn interrupt(_: libc::c_int) {
            STOP.store(true, Ordering::Relaxed);
        }

        // SAFETY: initialize an empty mask and a static C handler with the
        // one-argument SIGINT signature. SA_RESETHAND restores the default
        // action after the first signal. Save the old disposition
        // for restoration once all recorder threads have exited.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            let mut previous = std::mem::zeroed();
            action.sa_sigaction = interrupt as *const () as libc::sighandler_t;
            action.sa_flags = libc::SA_RESETHAND;
            if libc::sigemptyset(&mut action.sa_mask) != 0
                || libc::sigaction(libc::SIGINT, &action, &mut previous) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(previous))
        }
    }
}

#[cfg(unix)]
impl Drop for InterruptHandler {
    fn drop(&mut self) {
        // SAFETY: install obtained this action from sigaction for SIGINT.
        unsafe { libc::sigaction(libc::SIGINT, &self.0, std::ptr::null_mut()); }
    }
}

/// Record until `minutes` have passed (or until Ctrl-C on Unix).
///
/// `feeds` picks which feeds to record. Each writes its own file, so a feed
/// can even be added to a session that's already being recorded, by a
/// second `hft lab record --feeds kraken` into the same folder.
pub fn record(dir: &str, minutes: Option<u64>, feeds: &[String]) -> Result<(), Error> {
    record_with(dir, minutes, feeds, run_feed)
}

fn record_with(
    dir: &str,
    minutes: Option<u64>,
    feeds: &[String],
    run: fn(&str, &mut EventLog, Option<Instant>) -> Result<(), Error>,
) -> Result<(), Error> {
    if dir.is_empty() || feeds.is_empty() {
        return Err("record requires a directory and at least one feed".into());
    }
    let mut unique = BTreeSet::new();
    for feed in feeds {
        if !ALL_FEEDS.contains(&feed.as_str()) || !unique.insert(feed) {
            return Err(format!("unknown or repeated feed {feed:?} (known: {ALL_FEEDS:?})").into());
        }
        let root = std::path::Path::new(dir);
        if root.join(format!("{feed}.log.gz")).try_exists()? || root.join(format!("{feed}.log")).try_exists()? {
            return Err(format!("existing recording for {feed} in {dir}").into());
        }
    }
    let deadline = minutes.map(|m| {
        let secs = m.checked_mul(60).filter(|s| *s > 0).ok_or("invalid --minutes")?;
        Instant::now().checked_add(Duration::from_secs(secs)).ok_or("--minutes too large")
    }).transpose()?;
    STOP.store(false, Ordering::Relaxed);
    #[cfg(unix)]
    let _handler = InterruptHandler::install()?;
    #[cfg(not(unix))]
    eprintln!("warning: clean Ctrl-C shutdown requires Unix. Use --minutes to finalize logs.");
    std::fs::create_dir_all(dir)?;
    // One small "start" file per recorder process (named by its start time,
    // so a second recorder in the same folder doesn't collide).
    let mut session = EventLog::create(&format!("{dir}/session-{}.log", now_s()))?;
    session.write(SESSION_CONN, "start", json!({ "feed_schema": 1, "window_s": WINDOW_S, "minutes": minutes, "feeds": feeds }))?;
    eprintln!("recording {feeds:?} to {dir}/ {}", minutes.map_or("until Ctrl-C".into(), |m| format!("for {m} min")));
    #[cfg(unix)]
    eprintln!("Ctrl-C stops and finalizes the logs; a second Ctrl-C kills without finalizing.");

    // Finish opening every sink before any network worker starts.
    let logs = feeds.iter().map(|feed| EventLog::create_lab(&format!("{dir}/{feed}.log.gz")))
        .collect::<io::Result<Vec<_>>>()?;
    let mut threads = Vec::new();
    let mut failures = Vec::new();
    for (feed, mut log) in feeds.iter().zip(logs) {
        let name = feed.clone();
        let worker = thread::Builder::new().spawn(move || -> Result<(), Error> {
            // A failed worker must wake its peers even if the main thread
            // is joining a different, otherwise unbounded recording first.
            let result = std::panic::catch_unwind(move || -> Result<(), Error> {
                run(&name, &mut log, deadline)?;
                log.finish_lab()?;
                Ok(())
            }).unwrap_or_else(|_| Err("recorder thread panicked".into()));
            if result.is_err() {
                STOP.store(true, Ordering::Relaxed);
            }
            result
        });
        match worker {
            Ok(t) => threads.push((feed, t)),
            Err(e) => {
                STOP.store(true, Ordering::Relaxed);
                failures.push(format!("{feed}: {e}"));
                break;
            }
        }
    }
    for (feed, t) in threads {
        if let Err(e) = t.join().unwrap_or_else(|_| Err("recorder thread panicked".into())) {
            failures.push(format!("{feed}: {e}"));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join(", ").into());
    }
    eprintln!("done: {dir}/");
    Ok(())
}

fn run_feed(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
    match name {
        "coinbase" => keep_running(COINBASE_CONN, name, log, deadline, coinbase_once),
        "kraken" => keep_running(KRAKEN_CONN, name, log, deadline, kraken_once),
        "polymarket" => {
            let mut pm = Polymarket::new();
            keep_running(POLY_WS_CONN, name, log, deadline, |log, d| pm.run_once(log, d))?;
            pm.final_resolutions(log)
        }
        _ => unreachable!("validated feed"),
    }
}

fn stopping(deadline: Option<Instant>) -> bool {
    STOP.load(Ordering::Relaxed) || deadline.is_some_and(|d| Instant::now() >= d)
}

fn wait(delay: Duration, deadline: Option<Instant>) {
    let until = Instant::now() + delay;
    let until = deadline.map_or(until, |d| d.min(until));
    while !stopping(Some(until)) {
        thread::sleep(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
    }
}

/// Call `once` again and again until the deadline. `once` returns Ok when it
/// stopped on purpose, Err when something broke; then wait and reconnect,
/// waiting longer each time it breaks in a row (exponential backoff).
fn keep_running(
    conn: u64,
    name: &str,
    log: &mut EventLog,
    deadline: Option<Instant>,
    mut once: impl FnMut(&mut EventLog, Option<Instant>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut backoff = Duration::from_secs(1);
    while !stopping(deadline) {
        match once(log, deadline) {
            Ok(()) => backoff = Duration::from_secs(1),
            Err(e) if log.lab_failed() => return Err(e),
            Err(e) => {
                eprintln!("{name}: {e}; retrying in {backoff:?}");
                log.write(conn, "feed_error", json!(e.to_string()))?;
                wait(backoff, deadline);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
    Ok(())
}

type Ws = WebSocket<TlsStream>;

fn ws_connect(log: &mut EventLog, conn: u64, host: &str, path: &str) -> Result<Ws, Error> {
    let tls = net::tls_connect(log, conn, host)?;
    let url = format!("wss://{host}{path}");
    let (ws, resp) = tungstenite::client::client(url.as_str(), tls).map_err(|e| format!("ws upgrade: {e}"))?;
    log.write(conn, "ws_open", json!(resp.status().as_u16()))?;
    // Wake up at least once a second even if nothing arrives, so we can
    // check the deadline, send pings, and notice a new 5-minute window.
    ws.get_ref().sock.set_read_timeout(Some(Duration::from_secs(1)))?;
    Ok(ws)
}

fn ws_send(log: &mut EventLog, conn: u64, ws: &mut Ws, text: String) -> Result<(), Error> {
    log.write(conn, "ws_out", json!(text))?; // log BEFORE sending
    ws.send(Message::text(text))?;
    Ok(())
}

/// A connection can die without closing: after a network blip, the socket
/// stays "open" but nothing ever arrives again. From the inside, that looks
/// exactly like a quiet market. (This happened: both spot feeds went silent
/// for hours while we waited politely.) So every feed has a watchdog: ping
/// the server when it's been quiet, and reconnect if it stays silent.
struct Watchdog {
    last_msg: Instant,
    last_ping: Instant,
}

const PING_AFTER: Duration = Duration::from_secs(5);
const DEAD_AFTER: Duration = Duration::from_secs(20);

impl Watchdog {
    fn new() -> Watchdog {
        Watchdog { last_msg: Instant::now(), last_ping: Instant::now() }
    }

    /// Call once per loop. Sends a websocket ping when quiet; errors out
    /// (so keep_running reconnects) when silent too long.
    fn check(&mut self, log: &mut EventLog, conn: u64, ws: &mut Ws) -> Result<(), Error> {
        if self.last_msg.elapsed() >= DEAD_AFTER {
            log.write(conn, "tcp_close", json!("watchdog: no data, reconnecting"))?;
            return Err(format!("no data for {DEAD_AFTER:?}, assuming the connection is dead").into());
        }
        if self.last_msg.elapsed() >= PING_AFTER && self.last_ping.elapsed() >= PING_AFTER {
            // Any reply (a pong) counts as life; see ws_read.
            ws.send(Message::Ping(Vec::new().into()))?;
            self.last_ping = Instant::now();
        }
        Ok(())
    }
}

/// Next text message, or None if a second passed with nothing (or the
/// message wasn't text: tungstenite answers pings by itself).
/// Anything at all from the server, pongs included, feeds the watchdog.
fn ws_read(log: &mut EventLog, conn: u64, ws: &mut Ws, dog: &mut Watchdog) -> Result<Option<String>, Error> {
    let r = ws.read();
    if r.is_ok() {
        dog.last_msg = Instant::now();
    }
    match r {
        Ok(Message::Text(t)) => Ok(Some(t.to_string())),
        Ok(Message::Close(frame)) => {
            log.write(conn, "ws_close", json!(format!("{frame:?}")))?;
            Err("server closed the websocket".into())
        }
        Ok(_) => Ok(None),
        // Interrupted: Ctrl-C happened to land on this thread. Not a failure.
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) =>
        {
            let _ = ws.flush(); // send any queued pong
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

fn ws_close(ws: &mut Ws) {
    let _ = ws.close(None);
    let _ = ws.flush();
}

// ---- Coinbase --------------------------------------------------------------

fn coinbase_once(log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
    let mut ws = ws_connect(log, COINBASE_CONN, COINBASE_HOST, "/")?;
    // "ticker" sends best bid/ask and last price after every trade.
    let sub = json!({ "type": "subscribe", "product_ids": ["BTC-USD"], "channels": ["ticker"] });
    ws_send(log, COINBASE_CONN, &mut ws, sub.to_string())?;
    let mut dog = Watchdog::new();
    while !stopping(deadline) {
        dog.check(log, COINBASE_CONN, &mut ws)?;
        if let Some(text) = ws_read(log, COINBASE_CONN, &mut ws, &mut dog)? {
            log.write(COINBASE_CONN, "ws_in", json!(text))?;
        }
    }
    ws_close(&mut ws);
    Ok(())
}

// ---- Kraken ----------------------------------------------------------------

/// A second spot exchange. Chainlink's settlement price blends many
/// exchanges, and a blend of two tracked it better than either alone
/// (RESEARCH.md, E12).
fn kraken_once(log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
    let mut ws = ws_connect(log, KRAKEN_CONN, KRAKEN_HOST, "/v2")?;
    // "ticker" sends the best bid/ask whenever they change.
    let sub = json!({ "method": "subscribe", "params": { "channel": "ticker", "symbol": ["BTC/USD"], "event_trigger": "bbo" } });
    ws_send(log, KRAKEN_CONN, &mut ws, sub.to_string())?;
    let mut dog = Watchdog::new();
    while !stopping(deadline) {
        dog.check(log, KRAKEN_CONN, &mut ws)?;
        if let Some(text) = ws_read(log, KRAKEN_CONN, &mut ws, &mut dog)? {
            log.write(KRAKEN_CONN, "ws_in", json!(text))?;
        }
    }
    ws_close(&mut ws);
    Ok(())
}

// ---- Polymarket ------------------------------------------------------------

struct Polymarket {
    rest: http::Client,
    /// Windows we've already written a "market" event for.
    announced: BTreeSet<u64>,
    /// Windows we've written a "resolution" event for.
    resolved: BTreeSet<u64>,
}

fn now_s() -> u64 {
    now_nanos() / 1_000_000_000
}

impl Polymarket {
    fn new() -> Polymarket {
        Polymarket { rest: http::Client::new(POLY_REST_HOST, POLY_REST_CONN), announced: BTreeSet::new(), resolved: BTreeSet::new() }
    }

    /// One connection's life: look up the current and next markets,
    /// subscribe to their books, and stream until the window changes.
    /// Then return so the caller reconnects with the new markets.
    ///
    /// TODO(later): Polymarket can add subscriptions without reconnecting,
    /// which would avoid the short gap at each window boundary.
    fn run_once(&mut self, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
        let window = now_s() / WINDOW_S * WINDOW_S;
        // HTTP lookups happen here, while no websocket is open, so they
        // never delay (and so mis-timestamp) book messages.
        self.check_resolutions(log, now_s(), deadline)?;
        let mut tokens = Vec::new();
        for start in [window, window + WINDOW_S] {
            if stopping(deadline) { return Ok(()); }
            if let Some(m) = self.fetch_market(log, start)? {
                tokens.push(m["up_token"].clone());
                tokens.push(m["down_token"].clone());
                if self.announced.insert(start) {
                    log.write(POLY_REST_CONN, "market", m)?;
                }
            }
        }
        if stopping(deadline) { return Ok(()); }
        if tokens.is_empty() {
            return Err(format!("no btc-updown-5m market found for window {window}").into());
        }

        let mut ws = ws_connect(log, POLY_WS_CONN, POLY_WS_HOST, "/ws/market")?;
        ws_send(log, POLY_WS_CONN, &mut ws, json!({ "assets_ids": tokens, "type": "market" }).to_string())?;
        let mut last_ping = Instant::now();
        let mut dog = Watchdog::new();
        while !stopping(deadline) && now_s() / WINDOW_S * WINDOW_S == window {
            dog.check(log, POLY_WS_CONN, &mut ws)?;
            // Polymarket drops connections that stay silent; it wants a
            // "PING" text message about every 10 seconds.
            if last_ping.elapsed() >= Duration::from_secs(10) {
                ws_send(log, POLY_WS_CONN, &mut ws, "PING".into())?;
                last_ping = Instant::now();
            }
            if let Some(text) = ws_read(log, POLY_WS_CONN, &mut ws, &mut dog)? {
                log.write(POLY_WS_CONN, "ws_in", json!(text))?;
            }
        }
        ws_close(&mut ws);
        let reason = if stopping(deadline) { "recording stopped" } else { "window rollover" };
        log.write(POLY_WS_CONN, "tcp_close", json!(reason))?;
        Ok(())
    }

    /// Look up one window's market. Returns the "market" event's data.
    fn fetch_market(&mut self, log: &mut EventLog, start: u64) -> Result<Option<Value>, Error> {
        let slug = format!("btc-updown-5m-{start}");
        let resp = self.rest.request(log, "GET", &format!("/events?slug={slug}"), &[], None)?;
        if resp.status != 200 {
            return Ok(None);
        }
        let v: Value = serde_json::from_slice(&resp.body)?;
        let Some(m) = v.get(0).and_then(|e| e["markets"].get(0)) else { return Ok(None) };
        // These two fields are JSON arrays packed inside strings.
        let tokens: Vec<String> = serde_json::from_str(m["clobTokenIds"].as_str().unwrap_or("[]"))?;
        let outcomes: Vec<String> = serde_json::from_str(m["outcomes"].as_str().unwrap_or("[]"))?;
        let prices: Vec<String> = serde_json::from_str(m["outcomePrices"].as_str().unwrap_or("[]"))?;
        let find = |name: &str| outcomes.iter().position(|o| o == name).and_then(|i| tokens.get(i));
        let (Some(up), Some(down)) = (find("Up"), find("Down")) else {
            return Err(format!("{slug}: unexpected outcomes {outcomes:?}").into());
        };
        let up_i = outcomes.iter().position(|o| o == "Up").unwrap_or(0);
        Ok(Some(json!({
            "slug": slug,
            "start": start,
            "end": start + WINDOW_S,
            "question": m["question"],
            "up_token": up,
            "down_token": down,
            "closed": m["closed"].as_bool().unwrap_or(false),
            "up_price": prices.get(up_i),
        })))
    }

    /// Write a "resolution" event for every finished window we know about
    /// that has been settled. Polymarket settles about 5 minutes after the
    /// window ends, so only ask about windows that ended a while ago.
    fn check_resolutions(&mut self, log: &mut EventLog, now: u64, deadline: Option<Instant>) -> Result<(), Error> {
        let due: Vec<u64> = self
            .announced
            .iter()
            .copied()
            .filter(|s| !self.resolved.contains(s) && s + WINDOW_S + 60 <= now)
            .collect();
        for start in due {
            if stopping(deadline) { break; }
            let Some(m) = self.fetch_market(log, start)? else { continue };
            let up_price = m["up_price"].as_str().unwrap_or("");
            // Once settled, the winner's price is exactly 1 and the loser's 0.
            if m["closed"].as_bool() == Some(true) && (up_price == "1" || up_price == "0") {
                log.write(POLY_REST_CONN, "resolution", json!({ "start": start, "up_won": up_price == "1" }))?;
                self.resolved.insert(start);
            }
        }
        Ok(())
    }

    /// After the deadline: wait (up to ~8 min) for the last windows to settle,
    /// so a backtest of this session knows how they ended.
    fn final_resolutions(&mut self, log: &mut EventLog) -> Result<(), Error> {
        self.poll_resolutions(log, Self::check_resolutions)
    }

    /// The polling loop, with the lookup passed in so tests can run it offline.
    fn poll_resolutions(
        &mut self,
        log: &mut EventLog,
        check: fn(&mut Self, &mut EventLog, u64, Option<Instant>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if stopping(None) { return Ok(()); }
        let last_end = self.announced.iter().map(|s| s + WINDOW_S).filter(|&e| e <= now_s()).max();
        let Some(last_end) = last_end else { return Ok(()) };
        let give_up = Instant::now() + Duration::from_secs(480);
        // Settlement takes about 5 minutes after a window ends (measured).
        eprintln!("polymarket: waiting for the last windows to settle (up to 8 min)...");
        while !stopping(Some(give_up)) {
            let pending = self.announced.iter().any(|s| s + WINDOW_S <= last_end && !self.resolved.contains(s));
            if !pending {
                break;
            }
            // Pretend it's later so recently ended windows are asked about too.
            if let Err(e) = check(self, log, now_s() + 60, Some(give_up)) {
                if log.lab_failed() { return Err(e); }
                eprintln!("polymarket: {e}");
            }
            wait(Duration::from_secs(20), Some(give_up));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_capture_never_creates_a_directory() {
        let dir = std::env::temp_dir().join(format!("hft-preflight-{}", std::process::id()));
        assert!(!dir.exists());
        for (minutes, list) in [
            (1, vec!["coinbase", "bad"]), (1, vec!["kraken", "kraken"]),
            (1, vec![]), (0, vec!["coinbase"]), (u64::MAX, vec!["polymarket"]),
        ] {
            let feeds: Vec<_> = list.into_iter().map(String::from).collect();
            assert!(record(dir.to_str().unwrap(), Some(minutes), &feeds).is_err());
            assert!(!dir.exists());
        }
    }

    // STOP and the SIGINT disposition are process-wide, so each scenario runs
    // in its own copy of the test binary. Feeds are synthetic: no network.
    #[cfg(unix)]
    mod interrupt {
        use super::*;
        use crate::lab::source::Source;
        use std::os::unix::process::ExitStatusExt;
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, ExitStatus, Stdio};

        const CASE: &str = "HFT_TEST_RECORD_CASE";
        const DIR: &str = "HFT_TEST_RECORD_DIR";
        const LIMIT: Duration = Duration::from_secs(10);

        fn mark(log_dir: &str, name: &str) {
            std::fs::write(format!("{log_dir}/{name}"), "").unwrap();
        }

        fn dir() -> String {
            std::env::var(DIR).unwrap()
        }

        fn event(name: &str, log: &mut EventLog) -> Result<(), Error> {
            let conn = match name {
                "coinbase" => COINBASE_CONN,
                "kraken" => KRAKEN_CONN,
                _ => POLY_WS_CONN,
            };
            log.write(conn, "ws_in", json!("synthetic"))?;
            Ok(())
        }

        fn stream(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            keep_running(COINBASE_CONN, name, log, deadline, |log, d| {
                event(name, log)?;
                mark(&dir(), &format!("ready-{name}"));
                while !stopping(d) {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(())
            })
        }

        /// One worker streaming, one in a long retry delay, one polling.
        fn clean(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            match name {
                "coinbase" => stream(name, log, deadline),
                "kraken" => {
                    event(name, log)?;
                    mark(&dir(), "ready-kraken");
                    wait(Duration::from_secs(600), deadline);
                    Ok(())
                }
                _ => {
                    event(name, log)?;
                    let mut pm = Polymarket::new();
                    pm.announced.insert(0); // long ended, never resolved
                    pm.poll_resolutions(log, |_, _, _, _| {
                        mark(&dir(), "ready-polymarket");
                        Ok(())
                    })
                }
            }
        }

        fn stuck(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            if name == "coinbase" {
                stream(name, log, deadline)?;
                mark(&dir(), "saw-stop");
            } else {
                event(name, log)?;
                mark(&dir(), "ready-kraken");
                thread::sleep(Duration::from_secs(600)); // a call that never returns
            }
            Ok(())
        }

        fn failing(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            if name == "coinbase" {
                return stream(name, log, deadline);
            }
            event(name, log)?;
            while !Path::new(&format!("{}/ready-coinbase", dir())).exists() {
                thread::sleep(Duration::from_millis(10));
            }
            if std::env::var(CASE).unwrap() == "panic" {
                panic!("synthetic panic");
            }
            Err("synthetic failure".into())
        }

        /// Strict replay's reader: rejects a missing feed_end or gzip trailer.
        fn read_back(dir: &str, feed: &str) -> Result<u64, Error> {
            let mut source = Source::open(&format!("{dir}/{feed}.log.gz"))?;
            while source.next()?.is_some() {}
            Ok(source.coverage.events)
        }

        #[test]
        #[ignore = "helper process for the tests below"]
        fn child() {
            let Ok(case) = std::env::var(CASE) else { return };
            let feeds = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let dir = dir();
            match case.as_str() {
                "clean" => record_with(&dir, None, &feeds(ALL_FEEDS), clean).unwrap(),
                "stuck" => record_with(&dir, None, &feeds(&["coinbase", "kraken"]), stuck).unwrap(),
                _ => {
                    // Join order puts the healthy, unbounded feed first.
                    let e = record_with(&dir, None, &feeds(&["coinbase", "kraken"]), failing).unwrap_err();
                    assert!(e.to_string().starts_with("kraken: "), "{e}");
                    assert_eq!(read_back(&dir, "coinbase").unwrap(), 1);
                    assert!(read_back(&dir, "kraken").is_err());
                }
            }
            mark(&dir, "returned");
        }

        struct Run {
            child: Child,
            dir: PathBuf,
        }

        impl Run {
            fn start(case: &str) -> Run {
                let dir = std::env::temp_dir().join(format!("hft-stop-{case}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                let child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "lab::feeds::tests::interrupt::child", "--ignored", "--nocapture"])
                    .env(CASE, case)
                    .env(DIR, &dir)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                Run { child, dir }
            }

            fn await_file(&self, name: &str) {
                let start = Instant::now();
                while !self.dir.join(name).exists() {
                    assert!(start.elapsed() < LIMIT, "no {name}");
                    thread::sleep(Duration::from_millis(10));
                }
            }

            fn interrupt(&self) {
                // SAFETY: signals only the child this struct spawned and has not reaped.
                assert_eq!(unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGINT) }, 0);
            }

            fn exit(&mut self) -> ExitStatus {
                let start = Instant::now();
                loop {
                    if let Some(status) = self.child.try_wait().unwrap() {
                        return status;
                    }
                    assert!(start.elapsed() < LIMIT, "child did not exit");
                    thread::sleep(Duration::from_millis(10));
                }
            }

            fn path(&self) -> &str {
                self.dir.to_str().unwrap()
            }
        }

        impl Drop for Run {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        #[test]
        fn ctrl_c_finalizes_every_feed_including_delays_and_polling() {
            let mut run = Run::start("clean");
            for feed in ALL_FEEDS {
                run.await_file(&format!("ready-{feed}"));
            }
            run.interrupt();
            assert!(run.exit().success());
            run.await_file("returned");
            for feed in ALL_FEEDS {
                assert_eq!(read_back(run.path(), feed).unwrap(), 1, "{feed}");
            }
        }

        #[test]
        fn second_ctrl_c_kills_a_blocked_recorder() {
            let mut run = Run::start("stuck");
            run.await_file("ready-coinbase");
            run.await_file("ready-kraken");
            run.interrupt();
            run.await_file("saw-stop");
            assert!(run.child.try_wait().unwrap().is_none());
            run.interrupt();
            assert_eq!(run.exit().signal(), Some(libc::SIGINT));
            assert!(read_back(run.path(), "kraken").is_err());
        }

        #[test]
        fn a_failed_or_panicked_feed_stops_its_peers_and_is_reported() {
            for case in ["error", "panic"] {
                let mut run = Run::start(case);
                assert!(run.exit().success(), "{case}");
                run.await_file("returned");
            }
        }
    }
}

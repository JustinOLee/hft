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
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::Message;

use crate::eventlog::{now_nanos, EventLog};
use crate::http;
use crate::net;
use crate::Error;

mod upgrade;
use upgrade::Ws;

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

// The CLI runs one recorder per process. Ctrl-C (SIGINT), a stopped VM
// (SIGTERM) and a closed terminal (SIGHUP) all set this flag, and the workers
// then finish their files. The handler does nothing else: almost nothing else
// is safe to do inside a signal handler.
//
// An in-flight blocking call must return before its worker can see the flag.
// WebSocket reads time out after 1 s. Connecting, TLS handshakes, HTTP requests
// (net.rs) and the WebSocket upgrade (feeds/upgrade.rs) have limits of 10 to
// 30 s. DNS and writes to an open WebSocket have none, so those can still hold
// a worker. A second Ctrl-C, or a second SIGTERM, therefore kills the process
// (SA_RESETHAND), leaving any unfinished log without its feed_end and gzip
// trailer. SIGHUP never does: closing one terminal can deliver it twice, from
// the kernel and from the shell.
static STOP: AtomicBool = AtomicBool::new(false);

/// `eprintln!` panics if the write fails, and after a hangup every write to the
/// terminal does. That panic would lose a recording, so drop the message instead.
macro_rules! say {
    ($($arg:tt)*) => {{ let _ = writeln!(io::stderr(), $($arg)*); }};
}

/// The signals that stop a recording, each with its `sigaction` flags.
#[cfg(unix)]
const STOP_SIGNALS: [(libc::c_int, libc::c_int); 3] =
    [(libc::SIGINT, libc::SA_RESETHAND), (libc::SIGTERM, libc::SA_RESETHAND), (libc::SIGHUP, 0)];

/// The dispositions we replaced. Dropping this puts them back.
#[cfg(unix)]
struct SignalHandlers(Vec<(libc::c_int, libc::sigaction)>);

#[cfg(unix)]
impl SignalHandlers {
    fn install(signals: &[(libc::c_int, libc::c_int)]) -> io::Result<Self> {
        extern "C" fn stop(_: libc::c_int) {
            STOP.store(true, Ordering::Relaxed);
        }

        // Filled one signal at a time, so an early return restores the others.
        let mut installed = Self(Vec::new());
        for &(signal, flags) in signals {
            // SAFETY: an all-zero sigaction is a valid value to be overwritten
            // or filled in. The handler is a static C function with the
            // one-argument signature, and it only stores to an atomic.
            unsafe {
                let mut previous: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, std::ptr::null(), &mut previous) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // `nohup` ignores SIGHUP so the program outlives its terminal.
                if signal == libc::SIGHUP && previous.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = stop as *const () as libc::sighandler_t;
                action.sa_flags = flags;
                if libc::sigemptyset(&mut action.sa_mask) != 0
                    || libc::sigaction(signal, &action, std::ptr::null_mut()) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                installed.0.push((signal, previous));
            }
        }
        Ok(installed)
    }
}

#[cfg(unix)]
impl Drop for SignalHandlers {
    fn drop(&mut self) {
        for (signal, previous) in &self.0 {
            // SAFETY: sigaction itself returned this action for this signal.
            unsafe { libc::sigaction(*signal, previous, std::ptr::null_mut()); }
        }
    }
}

/// Record until `minutes` have passed (or, on Unix, until Ctrl-C, SIGTERM or
/// SIGHUP).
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
    let _handlers = SignalHandlers::install(&STOP_SIGNALS)?;
    #[cfg(not(unix))]
    say!("warning: clean Ctrl-C shutdown requires Unix. Use --minutes to finalize logs.");
    std::fs::create_dir_all(dir)?;
    // One small "start" file per recorder process (named by its start time,
    // so a second recorder in the same folder doesn't collide).
    let mut session = EventLog::create(&format!("{dir}/session-{}.log", now_s()))?;
    session.write(SESSION_CONN, "start", json!({ "feed_schema": 1, "window_s": WINDOW_S, "minutes": minutes, "feeds": feeds }))?;
    say!("recording {feeds:?} to {dir}/ {}", minutes.map_or("until Ctrl-C".into(), |m| format!("for {m} min")));
    #[cfg(unix)]
    say!("Ctrl-C, SIGTERM or a hangup (unless ignored, as under nohup) stops and finalizes the logs; a second Ctrl-C or SIGTERM kills without finalizing.");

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
    say!("done: {dir}/");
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
                say!("{name}: {e}; retrying in {backoff:?}");
                log.write(conn, "feed_error", json!(e.to_string()))?;
                wait(backoff, deadline);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
    Ok(())
}

fn ws_connect(log: &mut EventLog, conn: u64, host: &str, path: &str) -> Result<Ws, Error> {
    let tls = net::tls_connect(log, conn, host)?;
    upgrade::open(log, conn, tls, &format!("wss://{host}{path}"), upgrade::LIMIT)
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
        // Interrupted: a stop signal happened to land on this thread. Not a failure.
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
        market_record(&resp.body, start)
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
        say!("polymarket: waiting for the last windows to settle (up to 8 min)...");
        while !stopping(Some(give_up)) {
            let pending = self.announced.iter().any(|s| s + WINDOW_S <= last_end && !self.resolved.contains(s));
            if !pending {
                break;
            }
            // Pretend it's later so recently ended windows are asked about too.
            if let Err(e) = check(self, log, now_s() + 60, Some(give_up)) {
                if log.lab_failed() { return Err(e); }
                say!("polymarket: {e}");
            }
            wait(Duration::from_secs(20), Some(give_up));
        }
        Ok(())
    }
}

/// The "market" event's data, from the venue's reply to the lookup of `start`.
/// None if the reply lists no market.
fn market_record(reply: &[u8], start: u64) -> Result<Option<Value>, Error> {
    let slug = format!("btc-updown-5m-{start}");
    let v: Value = serde_json::from_slice(reply)?;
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
    let mut record = json!({
        "slug": slug,
        "start": start,
        "end": start + WINDOW_S,
        "question": m["question"],
        "up_token": up,
        "down_token": down,
        "closed": m["closed"].as_bool().unwrap_or(false),
        "up_price": prices.get(up_i),
    });
    // What the venue says it charges, copied as it came: a replay compares it
    // with the fee the run charges (assumptions.rs). Absent stays absent.
    for (ours, theirs) in [("fees_enabled", "feesEnabled"), ("fee_schedule", "feeSchedule")] {
        if let Some(value) = m.get(theirs).filter(|v| !v.is_null()) {
            record[ours] = value.clone();
        }
    }
    Ok(Some(record))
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

    /// A made-up reply to the market lookup, with `extra` fields on the market.
    fn reply(extra: Value) -> Vec<u8> {
        let mut market = json!({
            "question": "Bitcoin Up or Down?", "closed": false, "clobTokenIds": "[\"11\",\"22\"]",
            "outcomes": "[\"Up\",\"Down\"]", "outcomePrices": "[\"0.5\",\"0.5\"]",
        });
        market.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!([{ "markets": [market] }]).to_string().into_bytes()
    }

    #[test]
    fn the_market_record_keeps_what_the_reply_says_about_fees() {
        let plain = json!({
            "slug": "btc-updown-5m-1200", "start": 1200, "end": 1500, "question": "Bitcoin Up or Down?",
            "up_token": "11", "down_token": "22", "closed": false, "up_price": "0.5",
        });
        let schedule = json!({"rate": 0.05, "exponent": 1, "takerOnly": true, "rebateRate": 0.2, "new": [null]});
        for (extra, added) in [
            (json!({"feesEnabled": true, "feeSchedule": schedule}),
             json!({"fees_enabled": true, "fee_schedule": schedule})),
            // Unreadable values are copied too: judging them is the replay's job.
            (json!({"feesEnabled": "yes", "feeSchedule": "none"}),
             json!({"fees_enabled": "yes", "fee_schedule": "none"})),
            (json!({"feesEnabled": false}), json!({"fees_enabled": false})),
            (json!({"feeSchedule": null}), json!({})),
            (json!({}), json!({})),
        ] {
            let record = market_record(&reply(extra), 1200).unwrap().unwrap();
            let mut want = plain.clone();
            want.as_object_mut().unwrap().extend(added.as_object().unwrap().clone());
            assert_eq!(record, want);

            // Through a feed file and back with the recording's reader.
            let path = std::env::temp_dir().join(format!("hft-market-{}.log.gz", std::process::id()));
            let path = path.to_str().unwrap();
            let mut log = EventLog::create_lab(path).unwrap();
            log.write(POLY_REST_CONN, "market", record).unwrap();
            log.finish_lab().unwrap();
            let mut source = crate::lab::source::Source::open(path).unwrap();
            let event = source.next().unwrap().unwrap();
            assert!(matches!(event.kind, crate::event::Kind::Other(ref k, ref d) if k == "market" && *d == want));
            assert!(crate::lab::sim::parse_message(&event).unwrap().is_none());
            assert!(source.next().unwrap().is_none());
            std::fs::remove_file(path).unwrap();
        }
        assert!(market_record(b"[]", 1200).unwrap().is_none());
    }

    // STOP and signal dispositions are process-wide, so each scenario runs
    // in its own copy of the test binary. Feeds are synthetic: no network.
    #[cfg(unix)]
    mod interrupt {
        use super::*;
        use crate::lab::source::Source;
        use std::os::unix::process::ExitStatusExt;
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, ExitStatus, Stdio};
        use std::sync::atomic::AtomicUsize;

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

        /// The first worker keeps working after the stop request, until the
        /// parent creates "release".
        fn slow(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            stream(name, log, deadline)?;
            if name == "coinbase" {
                mark(&dir(), "saw-stop");
                while !Path::new(&format!("{}/release", dir())).exists() {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Ok(())
        }

        /// Every worker reaches one of the recorder's messages: the spot feeds
        /// while stopping, the poller while waiting.
        fn noisy(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            if name == "polymarket" {
                event(name, log)?;
                let mut pm = Polymarket::new();
                pm.announced.insert(0);
                return pm.poll_resolutions(log, |_, _, _, _| {
                    mark(&dir(), "ready-polymarket");
                    Err("synthetic lookup failure".into())
                });
            }
            let conn = if name == "coinbase" { COINBASE_CONN } else { KRAKEN_CONN };
            keep_running(conn, name, log, deadline, |log, d| {
                event(name, log)?;
                mark(&dir(), &format!("ready-{name}"));
                while !stopping(d) {
                    thread::sleep(Duration::from_millis(10));
                }
                Err("synthetic disconnect".into())
            })
        }

        extern "C" fn original_handler(_: libc::c_int) {}

        fn disposition(signal: libc::c_int) -> (libc::sighandler_t, libc::c_int) {
            // SAFETY: a null new action only reads the current one.
            unsafe {
                let mut current: libc::sigaction = std::mem::zeroed();
                assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut current), 0);
                (current.sa_sigaction, current.sa_flags)
            }
        }

        fn set_disposition(signal: libc::c_int, handler: libc::sighandler_t) {
            // SAFETY: SIG_DFL, SIG_IGN, or a handler that does nothing.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler;
                action.sa_flags = libc::SA_RESTART;
                assert_eq!(libc::sigaction(signal, &action, std::ptr::null_mut()), 0);
            }
        }

        /// Returns at once, after checking that our handlers are in place.
        fn brief(name: &str, log: &mut EventLog, _: Option<Instant>) -> Result<(), Error> {
            for (signal, _) in STOP_SIGNALS {
                assert_ne!(disposition(signal).0, original_handler as *const () as libc::sighandler_t);
            }
            event(name, log)
        }

        /// Every connection's server finishes TLS, then never answers the
        /// upgrade request.
        fn stalled(name: &str, log: &mut EventLog, deadline: Option<Instant>) -> Result<(), Error> {
            use crate::net::tests::{tls_pair, TempLog};
            use upgrade::tests::{stall, Ended};
            let mut attempts = 0;
            keep_running(COINBASE_CONN, name, log, deadline, |log, _| {
                attempts += 1;
                mark(&dir(), &format!("attempt-{attempts}"));
                // `tls_pair` logs under the core's connection number, which has
                // no place in a feed's file.
                let (mut setup, _file) = TempLog::new("up-stop");
                let (tls, server) = tls_pair(&mut setup, stall(|| mark(&dir(), "asked")));
                let result = upgrade::open(log, COINBASE_CONN, tls, "wss://localhost/", Duration::from_secs(3));
                if stopping(None) {
                    mark(&dir(), "stopped-during-upgrade");
                }
                let result = result.map(|_| ());
                if server.join().unwrap() == Ended::ClientHungUp {
                    mark(&dir(), "client-hung-up");
                }
                result
            })
        }

        /// `record_with` must leave dispositions as it found them.
        fn check_restoration(dir: &str) {
            for (signal, _) in STOP_SIGNALS {
                set_disposition(signal, original_handler as *const () as libc::sighandler_t);
            }
            let originals = || STOP_SIGNALS.map(|(signal, _)| disposition(signal));
            let before = originals();
            let one = ["coinbase".to_string()];

            record_with(&format!("{dir}/ok"), None, &one, brief).unwrap();
            assert_eq!(originals(), before, "success");

            // Fails before installing: the recording already exists.
            assert!(record_with(&format!("{dir}/ok"), None, &one, brief).is_err());
            assert_eq!(originals(), before, "preflight error");

            // Fails after installing: the session file names are taken.
            let taken = format!("{dir}/taken");
            std::fs::create_dir_all(&taken).unwrap();
            for t in now_s()..now_s() + 30 {
                std::fs::write(format!("{taken}/session-{t}.log"), "").unwrap();
            }
            assert!(record_with(&taken, None, &one, brief).is_err());
            assert_eq!(originals(), before, "setup error");

            // A worker fails.
            let failed = |_: &str, _: &mut EventLog, _: Option<Instant>| Err("synthetic".into());
            assert!(record_with(&format!("{dir}/failed"), None, &one, failed).is_err());
            assert_eq!(originals(), before, "worker error");

            // Installation itself fails partway: SIGKILL cannot be caught.
            let [int, term, hup] = STOP_SIGNALS;
            assert!(SignalHandlers::install(&[int, term, hup, (libc::SIGKILL, 0)]).is_err());
            assert_eq!(originals(), before, "partial install");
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
            // Don't inherit an ignored SIGHUP from whoever ran the tests.
            let hangup = if case == "nohup" { libc::SIG_IGN } else { libc::SIG_DFL };
            set_disposition(libc::SIGHUP, hangup);
            match case.as_str() {
                "clean" => record_with(&dir, None, &feeds(ALL_FEEDS), clean).unwrap(),
                "slow" | "nohup" => record_with(&dir, None, &feeds(&["coinbase", "kraken"]), slow).unwrap(),
                "noisy" => {
                    // The parent closes our stderr first.
                    while !Path::new(&format!("{dir}/stderr-closed")).exists() {
                        thread::sleep(Duration::from_millis(10));
                    }
                    record_with(&dir, None, &feeds(ALL_FEEDS), noisy).unwrap()
                }
                "restore" => check_restoration(&dir),
                "upgrade" => record_with(&dir, None, &feeds(&["coinbase"]), stalled).unwrap(),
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
                Run::start_with(case, Stdio::null())
            }

            fn start_with(case: &str, stderr: Stdio) -> Run {
                // Tests run in parallel and may share a case.
                static RUNS: AtomicUsize = AtomicUsize::new(0);
                let n = RUNS.fetch_add(1, Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!("hft-stop-{case}-{}-{n}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                let child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "lab::feeds::tests::interrupt::child", "--ignored", "--nocapture"])
                    .env(CASE, case)
                    .env(DIR, &dir)
                    .stdout(Stdio::null())
                    .stderr(stderr)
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
                self.signal(libc::SIGINT);
            }

            fn signal(&self, signal: libc::c_int) {
                // SAFETY: signals only the child this struct spawned and has not reaped.
                assert_eq!(unsafe { libc::kill(self.child.id() as libc::pid_t, signal) }, 0);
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

        fn one_signal_finalizes_every_feed(signal: libc::c_int) {
            let mut run = Run::start("clean");
            for feed in ALL_FEEDS {
                run.await_file(&format!("ready-{feed}"));
            }
            run.signal(signal);
            assert!(run.exit().success());
            run.await_file("returned");
            for feed in ALL_FEEDS {
                assert_eq!(read_back(run.path(), feed).unwrap(), 1, "{feed}");
            }
        }

        #[test]
        fn sigterm_finalizes_every_feed() {
            one_signal_finalizes_every_feed(libc::SIGTERM);
        }

        #[test]
        fn sighup_finalizes_every_feed() {
            one_signal_finalizes_every_feed(libc::SIGHUP);
        }

        #[test]
        fn repeated_sighup_never_kills() {
            let mut run = Run::start("slow");
            run.await_file("ready-coinbase");
            run.await_file("ready-kraken");
            run.signal(libc::SIGHUP);
            run.await_file("saw-stop");
            for _ in 0..3 {
                run.signal(libc::SIGHUP);
                // Long enough for a fatal signal to take effect.
                thread::sleep(Duration::from_millis(100));
                assert!(run.child.try_wait().unwrap().is_none());
            }
            mark(run.path(), "release");
            assert!(run.exit().success());
            for feed in ["coinbase", "kraken"] {
                assert_eq!(read_back(run.path(), feed).unwrap(), 1, "{feed}");
            }
        }

        #[test]
        fn a_broken_stderr_does_not_lose_the_recording() {
            let mut run = Run::start_with("noisy", Stdio::piped());
            // Closing the only read end makes every later write fail.
            drop(run.child.stderr.take());
            mark(run.path(), "stderr-closed");
            for feed in ALL_FEEDS {
                run.await_file(&format!("ready-{feed}"));
            }
            run.signal(libc::SIGHUP);
            assert!(run.exit().success());
            run.await_file("returned");
            // The two spot feeds also logged their synthetic disconnect.
            for (feed, events) in [("coinbase", 2), ("kraken", 2), ("polymarket", 1)] {
                assert_eq!(read_back(run.path(), feed).unwrap(), events, "{feed}");
            }
        }

        #[test]
        fn second_sigterm_kills_a_blocked_recorder() {
            let mut run = Run::start("stuck");
            run.await_file("ready-coinbase");
            run.await_file("ready-kraken");
            run.signal(libc::SIGTERM);
            run.await_file("saw-stop");
            assert!(run.child.try_wait().unwrap().is_none());
            run.signal(libc::SIGTERM);
            assert_eq!(run.exit().signal(), Some(libc::SIGTERM));
            assert!(read_back(run.path(), "kraken").is_err());
        }

        #[test]
        fn a_stop_during_a_stalled_upgrade_finalizes_the_log() {
            let mut run = Run::start("upgrade");
            run.await_file("asked");
            run.signal(libc::SIGTERM);
            assert!(run.exit().success());
            for name in ["stopped-during-upgrade", "client-hung-up", "returned"] {
                assert!(run.dir.join(name).exists(), "{name}");
            }
            assert!(!run.dir.join("attempt-2").exists());
            // Only the feed_error: the websocket never opened.
            let mut source = Source::open(&format!("{}/coinbase.log.gz", run.path())).unwrap();
            let mut last = None;
            while let Some(event) = source.next().unwrap() {
                last = Some(event);
            }
            assert_eq!(source.coverage.events, 1);
            let last = format!("{:?}", last.unwrap().kind);
            assert!(last.contains("feed_error") && last.contains("ws upgrade: IO error: timed out"), "{last}");
        }

        #[test]
        fn an_ignored_sighup_stays_ignored() {
            let mut run = Run::start("nohup");
            run.await_file("ready-coinbase");
            run.await_file("ready-kraken");
            run.signal(libc::SIGHUP);
            // A handled signal would reach the workers within milliseconds.
            thread::sleep(Duration::from_millis(500));
            assert!(run.child.try_wait().unwrap().is_none());
            assert!(!run.dir.join("saw-stop").exists());
            run.interrupt();
            run.await_file("saw-stop");
            mark(run.path(), "release");
            assert!(run.exit().success());
            for feed in ["coinbase", "kraken"] {
                assert_eq!(read_back(run.path(), feed).unwrap(), 1, "{feed}");
            }
        }

        #[test]
        fn signal_dispositions_are_restored() {
            let mut run = Run::start("restore");
            assert!(run.exit().success());
            run.await_file("returned");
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

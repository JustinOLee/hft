//! Networking on one thread, state machine on another.
//!
//!   network thread:  Kalshi  ──►  logs/<time>.log   (appends events)
//!   main thread:     logs/<time>.log  ──►  sm.update(event)  ──►  actions
//!   actions:         main thread  ──(channel + wake)──►  network thread  ──►  Kalshi
//!
//! The network thread is an event loop ("reactor", see reactor.rs).
//!
//! Usage:
//!   cargo run -- live [--test-resync] [--place-cancel] [--test-disconnect] <TICKER>...
//!   cargo run -- replay [--check-actions | --check-actions-strict] [--place-cancel] <log_path>
//!   cargo run -- brti-record KXBTC15M-TICKER SECONDS NEW_DIR
//!   cargo run -- balance            (one signed REST request, for testing)
//!   cargo run -- lab ...            the paper-trading playground (src/lab/)
//!
//! Credentials come from secrets/kalshi.env (override with HFT_SECRETS=path).
//! The log goes to logs/<unix seconds>.log (override with HFT_LOG=path).
//!
//! Replay runs only the main thread's half, over a finished file. Because the
//! state machine depends on nothing but the events, replaying a session must
//! print exactly what the live run printed, actions included.
//!
//! `--check-actions-strict` requires a whole file whose logged actions are
//! exactly the replayed ones. `--check-actions` also accepts a log that stops
//! early, and says so. Neither shows that an order reached the exchange or that
//! the file holds the whole session: core logs have no end marker.

mod action;
mod book;
mod brti;
mod event;
mod eventlog;
mod fixed;
mod http;
mod kalshi;
mod lab;
mod net;
mod queue;
mod reactor;
mod sm;
mod tail;

use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::json;

use action::Action;
use eventlog::EventLog;
use kalshi::Credentials;
use sm::{StateMachine, Strategy, REST_CONN};
use queue::{EventReader, FileReader};

/// "Any error at all", boxed. `Send + Sync` lets errors cross between threads.
pub type Error = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: hft live [--test-resync] [--place-cancel] [--test-disconnect] <TICKER>...\n       \
                     hft replay [--check-actions | --check-actions-strict] [--place-cancel] <log_path>\n       hft balance\n       hft brti-record KXBTC15M-TICKER SECONDS NEW_DIR\n       \
                     hft lab record|backtest ... (see src/lab/mod.rs)";

/// Session settings chosen on the command line.
struct Options {
    tickers: Vec<String>,
    test_resync: bool,
    place_cancel: bool,
    /// Testing aid: force one websocket disconnect this long after it opens.
    test_disconnect: Option<Duration>,
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("live") => {
            let opts = Options {
                tickers: args[1..].iter().filter(|a| !a.starts_with("--")).cloned().collect(),
                test_resync: args.iter().any(|a| a == "--test-resync"),
                place_cancel: args.iter().any(|a| a == "--place-cancel"),
                test_disconnect: args.iter().any(|a| a == "--test-disconnect").then(|| Duration::from_secs(10)),
            };
            if opts.tickers.is_empty() {
                return Err(USAGE.into());
            }
            live(opts)
        }
        Some("replay") => {
            let (path, check, strategy) = replay_args(&args[1..])?;
            replay(path, check, strategy)
        }
        Some("balance") => balance(),
        Some("brti-record") => brti::record(&args[1..]),
        Some("get") => get(args.get(1).map(String::as_str)),
        Some("lab") => lab::cli(&args[1..]),
        _ => Err(USAGE.into()),
    }
}

/// What a run of the state machine produced.
struct RunResult {
    /// Actions the state machine returned, in order, with the timestamp of
    /// the event that triggered each one.
    emitted: Vec<(u64, Action)>,
    /// Actions found in the log (written by the network thread), in order,
    /// with the time the network thread received each one.
    logged: Vec<(u64, Action)>,
}

/// Feed every line from the tailer into a fresh state machine, printing the
/// actions it returns and (when live) sending them to the network thread.
/// The same function serves live and replay; only the tailer differs.
/// Stops when there are no more events (end of a replayed file, or the network
/// thread ended) or when the strategy is finished.
fn run_state_machine(
    events: &mut impl EventReader,
    actions_tx: Option<&ActionSink>,
    strategy_override: Option<Strategy>,
) -> Result<RunResult, Error> {
    let mut sm = match strategy_override {
        Some(s) => StateMachine::with_strategy_override(s),
        None => StateMachine::new(),
    };
    let mut result = RunResult { emitted: Vec::new(), logged: Vec::new() };
    while let Some(ev) = events.next_event()? {
        if let event::Kind::Action(a) = &ev.kind {
            result.logged.push((ev.ts, a.clone()));
        }
        for action in sm.update(&ev) {
            println!("{} ACTION {}", sm.now, serde_json::to_string(&action)?);
            result.emitted.push((sm.now, action.clone()));
            if let Some(sink) = actions_tx {
                if let Err(e) = sink.send(action) {
                    eprintln!("{} WARN action dropped: {e}", sm.now);
                }
            }
        }
        if sm.finished() {
            break;
        }
    }
    Ok(result)
}

/// How replay compares its actions with the logged ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    /// Plain replay: no comparison.
    Off,
    /// The log may stop early: its actions must begin the replayed ones.
    Prefix,
    /// The file must be whole and hold exactly the replayed actions.
    Strict,
}

/// The arguments after `replay`. Rejects bad flags before any file is opened.
fn replay_args(args: &[String]) -> Result<(&str, Check, Option<Strategy>), Error> {
    let mut check = Check::Off;
    let mut strategy = None;
    let mut path = None;
    for arg in args {
        let wanted = match arg.as_str() {
            "--check-actions" => Check::Prefix,
            "--check-actions-strict" => Check::Strict,
            // Try the strategy on a log recorded without it.
            "--place-cancel" => {
                strategy = Some(Strategy::PlaceCancel);
                continue;
            }
            flag if flag.starts_with('-') => return Err(format!("unknown replay flag {flag}. {USAGE}").into()),
            _ => {
                path.get_or_insert(arg.as_str());
                continue;
            }
        };
        if check != Check::Off && check != wanted {
            return Err(format!("choose one of --check-actions and --check-actions-strict. {USAGE}").into());
        }
        check = wanted;
    }
    Ok((path.ok_or(USAGE)?, check, strategy))
}

/// A log being checked. It numbers the records, so an input error can say
/// where it is, and never repeats what the record holds.
struct CheckedLog {
    file: FileReader,
    records: u64,
    strict: bool,
}

impl CheckedLog {
    fn open(path: &str, strict: bool) -> Result<CheckedLog, Error> {
        let file = if strict { FileReader::open_strict(path) } else { FileReader::open(path) }?;
        Ok(CheckedLog { file, records: 0, strict })
    }
}

impl EventReader for CheckedLog {
    fn next_event(&mut self) -> Result<Option<event::Event>, Error> {
        let record = self.records + 1;
        let next = self.file.next_event().map_err(|e| {
            // A JSON error can quote the record, which may hold private data.
            let why = if e.is::<serde_json::Error>() { "malformed record".to_string() } else { e.to_string() };
            format!("record {record}: {why}")
        })?;
        if self.strict && record == 1 && !matches!(&next, Some(ev) if matches!(ev.kind, event::Kind::Start(_))) {
            return Err("no leading start record".into());
        }
        if next.is_some() {
            self.records = record;
        }
        Ok(next)
    }
}

/// Replay: read a finished log from start to end. No network, no threads.
/// Actions are printed, never sent.
///
/// With a check, also compare the actions this replay produced with the ones
/// the live run logged (plan step 5). The verdict is one line on stderr that
/// starts with `PASS:` or `FAIL:`; scripts/check_replay.sh shows that line.
fn replay(log_path: &str, check: Check, strategy: Option<Strategy>) -> Result<(), Error> {
    if check == Check::Off {
        run_state_machine(&mut FileReader::open(log_path)?, None, strategy)?;
        return Ok(());
    }
    let read = || -> Result<RunResult, Error> {
        let mut log = CheckedLog::open(log_path, check == Check::Strict)?;
        let mut r = run_state_machine(&mut log, None, strategy)?;
        // The run stops once the strategy is finished, and the network thread
        // may log actions after that. Read the rest of the file, but give the
        // state machine none of it, so that it decides nothing more.
        while let Some(ev) = log.next_event()? {
            if let event::Kind::Action(a) = ev.kind {
                r.logged.push((ev.ts, a));
            }
        }
        Ok(r)
    };
    match read() {
        Ok(r) => compare_actions(&r, check),
        Err(e) => {
            eprintln!("FAIL: cannot check the log: {e}");
            Err("replay check failed".into())
        }
    }
}

/// Print the verdict on `r`. Only indexes, counts and times: no payloads.
fn compare_actions(r: &RunResult, check: Check) -> Result<(), Error> {
    let (logged, emitted) = (r.logged.len(), r.emitted.len());
    let counts = format!("{logged} logged, {emitted} emitted");
    let fail = |what: String| {
        eprintln!("FAIL: {what}: {counts}");
        Err("replay check failed".into())
    };

    // The first place where both have an action and they differ, or else the
    // first logged action that replay never produced.
    let differs = r.logged.iter().zip(&r.emitted).position(|((_, a), (_, b))| a != b);
    if let Some(i) = differs.or((logged > emitted).then_some(emitted)) {
        return fail(format!("actions differ at index {i} (from 0)"));
    }
    // How long each action took from "the event that caused it arrived" to
    // "the network thread has it": our own internal delay.
    let mut delays = Vec::with_capacity(logged);
    for (i, ((at, action), (decided, _))) in r.logged.iter().zip(&r.emitted).enumerate() {
        let Some(delay) = at.checked_sub(*decided) else {
            return fail(format!("action {i} (from 0) was logged {} ns before its trigger event", decided - at));
        };
        delays.push((action, delay));
    }
    let missing = emitted - logged;
    if missing == 0 {
        eprintln!("PASS: exact actions: {counts}");
    } else if check == Check::Strict {
        return fail(format!("actions differ at index {logged} (from 0), the log has no more"));
    } else {
        eprintln!("PASS: prefix only, not exact: {counts} ({missing} missing from the log)");
    }
    for (action, delay) in delays {
        let kind = serde_json::to_value(action)?["action"].as_str().unwrap_or("?").to_string();
        eprintln!("      {kind:<7} reached the network thread {} us after its trigger event", delay / 1000);
    }
    Ok(())
}

fn load_credentials() -> Result<Credentials, Error> {
    let path = std::env::var("HFT_SECRETS").unwrap_or_else(|_| "secrets/kalshi.env".into());
    Credentials::load(&path)
}

fn new_log(prefix: &str) -> Result<(EventLog, String), Error> {
    let path = std::env::var("HFT_LOG")
        .unwrap_or_else(|_| format!("logs/{prefix}{}.log", eventlog::now_nanos() / 1_000_000_000));
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok((EventLog::create(&path)?, path))
}

/// The action queue (state machine -> network thread): an in-memory channel,
/// plus a wake-up so the reactor doesn't wait for its next timeout before
/// noticing. Actions still reach the log, because the reactor writes each
/// one down before carrying it out.
struct ActionSink {
    tx: Sender<Action>,
    waker: Arc<mio::Waker>,
}

impl ActionSink {
    fn send(&self, action: Action) -> Result<(), Error> {
        self.tx.send(action).map_err(|_| "network thread is gone")?;
        self.waker.wake()?;
        Ok(())
    }

    /// Tell the network thread that no more actions will come. It carries out
    /// the ones already queued, then stops. The order matters: woken before the
    /// channel closes, it could look, find nothing, and sleep until its next tick.
    ///
    /// Keep the returned waker until the thread has ended: dropping it closes
    /// it, which loses a wake-up the thread has not seen yet.
    #[must_use = "dropping the waker too early loses the wake-up"]
    fn close(self) -> Arc<mio::Waker> {
        drop(self.tx);
        // If this fails, the thread still notices at its next tick.
        let _ = self.waker.wake();
        self.waker
    }
}

/// How long the network thread may take to stop once asked.
const STOP_LIMIT: Duration = Duration::from_secs(5);

/// The network thread, and a way to know that it ended, whatever the reason.
struct Worker {
    thread: JoinHandle<Result<(), Error>>,
    /// Nothing is ever sent here. The thread holds the sending half, so the
    /// channel closes when the thread returns or panics. `Rc` because the log
    /// reader watches it too (both on the main thread).
    ended: Rc<Receiver<()>>,
}

impl Worker {
    /// `work` must own the log writer.
    fn spawn(work: impl FnOnce() -> Result<(), Error> + Send + 'static) -> Worker {
        let (alive, ended) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            // Dropped after `work()` has returned or unwound. By then everything
            // `work` owned is gone, so the log's last line is in the file.
            let _alive = alive;
            work()
        });
        Worker { thread, ended: Rc::new(ended) }
    }

    fn has_ended(&self) -> impl Fn() -> bool + 'static {
        let ended = self.ended.clone();
        move || ended.try_recv() == Err(TryRecvError::Disconnected)
    }

    /// Wait for the thread, but not longer than `limit`. An error says why it
    /// failed or that it never stopped.
    fn join(self, limit: Duration) -> Result<(), String> {
        if self.ended.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            return Err(format!("network thread did not stop within {limit:?}"));
        }
        match self.thread.join() {
            Ok(result) => result.map_err(|e| format!("network thread failed: {e}")),
            Err(panic) => {
                let text = panic.downcast_ref::<&str>().map(|s| s.to_string());
                let text = text.or_else(|| panic.downcast_ref::<String>().cloned());
                Err(format!("network thread panicked: {}", text.as_deref().unwrap_or("no message")))
            }
        }
    }
}

/// The main thread's half of a live session: follow the log until the strategy
/// finishes or the network thread ends, then stop that thread and report
/// everything that went wrong.
fn follow_live(log_path: &str, worker: Worker, sink: ActionSink, stop_limit: Duration) -> Result<(), Error> {
    let mut problems = Vec::new();
    let mut unfinished = 0;
    let result = FileReader::follow(log_path, Box::new(worker.has_ended())).and_then(|mut events| {
        let result = run_state_machine(&mut events, Some(&sink), None);
        unfinished = events.unfinished();
        result
    });
    if let Err(e) = result {
        problems.push(format!("state machine thread failed: {e}"));
    }
    // It should only end because we close the channel, which is still open.
    let ended_early = worker.has_ended()();
    let _waker = sink.close(); // kept until this function returns
    match worker.join(stop_limit) {
        Err(e) => problems.push(e),
        Ok(()) if ended_early => problems.push("network thread ended early".into()),
        Ok(()) => {}
    }
    if unfinished > 0 {
        problems.push(format!("the log ends in an incomplete line ({unfinished} bytes), which was ignored"));
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(format!("{}. Orders may still be open on the exchange: check there", problems.join("; ")).into())
}

/// Live: network thread writes the log while the main thread follows it.
fn live(opts: Options) -> Result<(), Error> {
    let creds = load_credentials()?;
    // Create the file BEFORE starting either thread, so the reader can't try
    // to open it before it exists.
    let (mut log, log_path) = new_log("")?;
    eprintln!("{:?} environment, logging to {log_path}", creds.env);

    // Everything the state machine needs to know about this session goes in
    // the first event, so replay sees exactly the same settings.
    let start = json!({
        "env": format!("{:?}", creds.env),
        "tickers": opts.tickers,
        "test_resync": opts.test_resync,
        "strategy": if opts.place_cancel { "place_cancel" } else { "none" },
    });
    log.write(0, "start", start)?;

    // A channel is a queue between threads: `tx` sends, `rx` receives.
    let (tx, rx) = mpsc::channel::<Action>();
    let (reactor, waker) = reactor::Reactor::new(Box::new(log), creds, &opts.tickers, rx, opts.test_disconnect)?;

    // `move` gives the closure ownership of everything it uses. Exactly one
    // thread owns the log writer, so Rust can prove no two threads write at
    // once.
    let worker = Worker::spawn(move || reactor.run());
    follow_live(&log_path, worker, ActionSink { tx, waker }, STOP_LIMIT)
}

/// One signed GET, to check REST signing and HTTP parsing with no risk.
fn balance() -> Result<(), Error> {
    let creds = load_credentials()?;
    let (mut log, log_path) = new_log("balance-")?;
    log.write(0, "start", json!({ "env": format!("{:?}", creds.env), "tickers": [] }))?;
    let call = kalshi::balance_call();
    let headers = creds.auth_headers(now_ms(), call.method, &call.path);
    let mut client = http::Client::new(creds.env.rest_host(), REST_CONN);
    let resp = client.request(&mut log, call.method, &call.path, &headers, None)?;
    println!("HTTP {}: {}", resp.status, resp.body_text());
    eprintln!("(logged to {log_path})");
    Ok(())
}

/// `hft get /trade-api/v2/...?query`: one signed, read-only GET, body to
/// stdout. Only GET, so it can't place or cancel anything. Kalshi signs the
/// path WITHOUT the query string.
fn get(path: Option<&str>) -> Result<(), Error> {
    let Some(full) = path.filter(|p| p.starts_with("/trade-api/")) else {
        return Err("usage: hft get /trade-api/v2/PATH[?QUERY]".into());
    };
    let creds = load_credentials()?;
    let (mut log, log_path) = new_log("get-")?;
    log.write(0, "start", json!({ "env": format!("{:?}", creds.env), "tickers": [] }))?;
    let signed = full.split('?').next().unwrap_or(full);
    let headers = creds.auth_headers(now_ms(), "GET", signed);
    let mut client = http::Client::new(creds.env.rest_host(), REST_CONN);
    let resp = client.request(&mut log, "GET", full, &headers, None)?;
    if resp.status != 200 {
        eprintln!("HTTP {}", resp.status);
    }
    println!("{}", resp.body_text());
    eprintln!("(logged to {log_path})");
    Ok(())
}

fn now_ms() -> u64 {
    eventlog::now_nanos() / 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Instant;

    /// Runs `follow_live` with a stand-in for the reactor, which gets the log
    /// (already holding one line) and the actions. Returns the error, how long
    /// it took, and the log's text.
    fn session(
        name: &str,
        limit: Duration,
        work: impl FnOnce(EventLog, Receiver<Action>, String) -> Result<(), Error> + Send + 'static,
    ) -> (Option<String>, Duration, String) {
        let path = std::env::temp_dir().join(format!("hft-live-{name}-{}.log", std::process::id()));
        let path = path.to_str().unwrap().to_string();
        let _ = std::fs::remove_file(&path);
        let mut log = EventLog::create(&path).unwrap();
        log.write(0, "start", json!({ "tickers": ["T"], "strategy": "place_cancel" })).unwrap();
        let (tx, rx) = mpsc::channel();
        let poll = mio::Poll::new().unwrap();
        let waker = Arc::new(mio::Waker::new(poll.registry(), mio::Token(0)).unwrap());
        let (done, result) = mpsc::channel();
        // On its own thread, so that a hang fails the test instead of blocking it.
        let log_path = path.clone();
        thread::spawn(move || {
            let writer_path = log_path.clone();
            let worker = Worker::spawn(move || work(log, rx, writer_path));
            let started = Instant::now();
            let result = follow_live(&log_path, worker, ActionSink { tx, waker }, limit);
            let _ = done.send((result.err().map(|e| e.to_string()), started.elapsed()));
        });
        let result = result.recv_timeout(Duration::from_secs(30));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let (error, took) = result.expect("follow_live hangs");
        (error, took, text)
    }

    /// Log lines after which the strategy wants to place its order.
    fn open_market(log: &mut EventLog) {
        log.write(1, "http_request", json!("")).unwrap();
        log.write(1, "http_response", json!("HTTP/1.1 101 Switching Protocols")).unwrap();
        log.write(1, "ws_in", json!(r#"{"type":"orderbook_snapshot","sid":1,"seq":1,"msg":{"market_ticker":"T","yes_dollars_fp":[["0.5500","10.00"]]}}"#)).unwrap();
    }

    /// Log lines after which the strategy gives up: the market is too cheap.
    fn cheap_market(log: &mut EventLog) {
        log.write(1, "http_request", json!("")).unwrap();
        log.write(1, "http_response", json!("HTTP/1.1 101 Switching Protocols")).unwrap();
        log.write(1, "ws_in", json!(r#"{"type":"orderbook_snapshot","sid":1,"seq":1,"msg":{"market_ticker":"T","yes_dollars_fp":[["0.0100","10.00"]]}}"#)).unwrap();
    }

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_failed_writer_ends_the_session_after_its_last_line() {
        let (error, took, _) = session("failed", LONG, |mut log, rx, _| {
            open_market(&mut log);
            // The order proves that the lines above were processed. It was
            // received, so only then does this thread fail.
            assert!(matches!(rx.recv()?, Action::Place { .. }));
            Err("no space left on device".into())
        });
        let error = error.unwrap();
        assert!(error.contains("network thread failed: no space left on device"), "{error}");
        assert!(error.contains("Orders may still be open"), "{error}");
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn a_panicking_writer_ends_the_session() {
        let (error, took, _) = session("panicked", LONG, |_log, _rx, _| panic!("simulated panic"));
        let error = error.unwrap();
        assert!(error.contains("network thread panicked: simulated panic"), "{error}");
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn a_writer_that_just_returns_is_an_error() {
        let (error, _, _) = session("early", LONG, |_log, _rx, _| Ok(()));
        assert!(error.unwrap().contains("network thread ended early"));
    }

    #[test]
    fn an_incomplete_last_line_is_reported_not_parsed() {
        let (error, _, _) = session("cut", LONG, |_log, _rx, path| {
            // Parsing this would add "state machine thread failed".
            std::fs::OpenOptions::new().append(true).open(path)?.write_all(b"{\"ts\":1,\"da")?;
            Err("disk full".into())
        });
        let error = error.unwrap();
        assert!(error.starts_with("network thread failed: disk full; the log ends in an incomplete line (11 bytes)"), "{error}");
    }

    /// Holds lines back and writes them, slowly, only when dropped, as a
    /// buffered log writer would.
    struct Buffered(Option<EventLog>);

    impl Drop for Buffered {
        fn drop(&mut self) {
            thread::sleep(Duration::from_millis(20));
            let mut log = self.0.take().unwrap();
            log.write(0, "timer", json!({})).unwrap();
            // Malformed on purpose: only a reader that got here reports it.
            log.write(0, "action", json!("the very last line")).unwrap();
        }
    }

    #[test]
    fn lines_flushed_while_the_writer_is_dropped_are_read() {
        for i in 0..5 {
            for panics in [false, true] {
                let (error, _, _) = session(&format!("flush-{i}-{panics}"), LONG, move |log, _rx, _| {
                    let _log = Buffered(Some(log));
                    if panics {
                        panic!("simulated panic");
                    }
                    Err("simulated failure".into())
                });
                let error = error.unwrap();
                assert!(error.contains("state machine thread failed") && error.contains("simulated"), "{error}");
            }
        }
    }

    #[test]
    fn a_finished_strategy_stops_and_joins_the_writer() {
        let (error, _, text) = session("finished", LONG, |mut log, rx, _| {
            cheap_market(&mut log);
            while rx.recv().is_ok() {} // until the channel closes
            thread::sleep(Duration::from_millis(50));
            log.write(0, "timer", json!({}))?; // only a joined thread gets here
            Ok(())
        });
        assert_eq!(error, None);
        assert!(text.contains(r#""kind":"timer""#), "{text}");
    }

    #[test]
    fn a_writer_that_ignores_the_stop_is_given_up_on() {
        let (release, held) = mpsc::channel::<()>();
        let (error, took, _) = session("stuck", Duration::from_millis(100), move |mut log, _rx, _| {
            cheap_market(&mut log);
            let _ = held.recv(); // ignores the closed action channel
            Ok(())
        });
        drop(release);
        let error = error.unwrap();
        assert!(error.contains("did not stop within 100ms"), "{error}");
        assert!(took >= Duration::from_millis(100));
    }
}

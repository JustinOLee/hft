//! `hft replay` action checks, run against hand-written synthetic logs.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Value};

const LENIENT: &str = "--check-actions";
const STRICT: &str = "--check-actions-strict";

/// A log file, deleted at the end of the test.
struct Log(PathBuf);

impl Log {
    fn new(name: &str, bytes: &[u8]) -> Log {
        let path = std::env::temp_dir().join(format!("hft-actions-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        Log(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Run {
    code: i32,
    out: String,
    err: String,
}

fn hft(args: &[&str]) -> Run {
    let o = Command::new(env!("CARGO_BIN_EXE_hft")).args(args).output().unwrap();
    Run {
        code: o.status.code().expect("killed by a signal"),
        out: String::from_utf8(o.stdout).unwrap(),
        err: String::from_utf8(o.stderr).unwrap(),
    }
}

impl Run {
    /// The comparison verdict: the one line starting `PASS:` or `FAIL:`, as
    /// `scripts/check_replay.sh` picks it out.
    fn verdict(&self) -> &str {
        let lines: Vec<&str> = self.err.lines().filter(|l| l.starts_with("PASS:") || l.starts_with("FAIL:")).collect();
        assert_eq!(lines.len(), 1, "want exactly one verdict line in:\n{}", self.err);
        lines[0]
    }

    fn passes(&self, verdict: &str) {
        assert_eq!((self.code, self.verdict()), (0, verdict), "{}", self.err);
    }

    fn fails(&self, verdict: &str) {
        assert_eq!((self.code, self.verdict()), (1, verdict), "{}", self.err);
        assert!(!self.err.contains("panicked"), "{}", self.err);
    }

    fn action_lines(&self) -> Vec<&str> {
        self.out.lines().filter(|l| l.contains(" ACTION ")).collect()
    }
}

fn line(ts: u64, conn: u64, kind: &str, data: Value) -> String {
    format!("{}\n", json!({ "ts": ts, "conn": conn, "kind": kind, "data": data }))
}

fn ws_in(ts: u64, message: Value) -> String {
    line(ts, 1, "ws_in", json!(message.to_string()))
}

fn action(ts: u64, data: &Value) -> String {
    line(ts, 0, "action", data.clone())
}

/// What a gap on subscription `sid` must produce, written out by hand.
fn resync(sid: u64) -> Value {
    json!({ "action": "resync", "sid": sid, "tickers": ["T"] })
}

fn start() -> String {
    line(1_000, 0, "start", json!({ "tickers": ["T"] }))
}

/// Subscribe `sid` to the book, then skip from message 1 to message 3 at `ts`.
fn gap(ts: u64, sid: u64) -> String {
    let subscribed = json!({ "type": "subscribed", "msg": { "channel": "orderbook_delta", "sid": sid } });
    let number = |seq: u64| json!({ "type": "ok", "sid": sid, "seq": seq });
    ws_in(ts - 2, subscribed) + &ws_in(ts - 1, number(1)) + &ws_in(ts, number(3))
}

/// A session with one gap, and the action it emits (triggered at 2000).
fn one_gap() -> String {
    start() + &gap(2_000, 1)
}

/// The exact stdout line for `data` triggered at `ts`. Keys are in the order
/// the program's own types declare them.
fn printed(ts: u64, sid: u64) -> String {
    format!(r#"{ts} ACTION {{"action":"resync","sid":{sid},"tickers":["T"]}}"#)
}

fn check(name: &str, text: &str, flag: &str) -> Run {
    let log = Log::new(&format!("{name}{flag}.log"), text.as_bytes());
    hft(&["replay", flag, log.path()])
}

#[test]
fn exact_logs_pass_both_modes() {
    for flag in [LENIENT, STRICT] {
        let empty = check("empty-actions", &start(), flag);
        empty.passes("PASS: exact actions: 0 logged, 0 emitted");
        assert!(empty.action_lines().is_empty());

        let one = check("one-action", &(one_gap() + &action(2_500, &resync(1))), flag);
        one.passes("PASS: exact actions: 1 logged, 1 emitted");
        assert_eq!(one.action_lines(), [printed(2_000, 1)]);

        // Logged in the same nanosecond as its trigger: a tie is not reversed.
        let tie = check("tie", &(one_gap() + &action(2_000, &resync(1))), flag);
        tie.passes("PASS: exact actions: 1 logged, 1 emitted");
    }
}

#[test]
fn a_missing_action_is_a_prefix_not_exact() {
    let none = one_gap();
    let first_of_two = start() + &gap(2_000, 1) + &gap(3_000, 2) + &action(3_500, &resync(1));
    for (name, text, logged, emitted, actions) in [
        ("none", none, 0, 1, vec![printed(2_000, 1)]),
        ("half", first_of_two, 1, 2, vec![printed(2_000, 1), printed(3_000, 2)]),
    ] {
        let lenient = check(name, &text, LENIENT);
        lenient.passes(&format!("PASS: prefix only, not exact: {logged} logged, {emitted} emitted (1 missing from the log)"));
        let strict = check(name, &text, STRICT);
        strict.fails(&format!(
            "FAIL: actions differ at index {logged} (from 0), the log has no more: {logged} logged, {emitted} emitted"
        ));
        assert_eq!(lenient.action_lines(), actions);
        assert_eq!(strict.action_lines(), actions);
        // Checking changes nothing on stdout.
        let plain = Log::new(&format!("{name}-plain.log"), text.as_bytes());
        let plain = hft(&["replay", plain.path()]);
        assert_eq!((plain.code, &plain.out, plain.err.contains("PASS")), (0, &lenient.out, false));
        assert_eq!(plain.out, strict.out);
    }
}

#[test]
fn divergent_actions_fail_both_modes() {
    let two = start() + &gap(2_000, 1) + &gap(3_000, 2);
    let changed_ticker = json!({ "action": "resync", "sid": 1, "tickers": ["SECRET"] });
    let changed_action = json!({ "action": "cancel", "ticker": "T", "order_id": "SECRET" });
    for (name, text, index, logged, emitted) in [
        ("extra", one_gap() + &action(2_500, &resync(1)) + &action(2_600, &resync(1)), 1, 2, 1),
        ("extra-only", start() + &action(2_500, &resync(1)), 0, 1, 0),
        ("reordered", two.clone() + &action(3_500, &resync(2)) + &action(3_600, &resync(1)), 0, 2, 2),
        ("ticker", one_gap() + &action(2_500, &changed_ticker), 0, 1, 1),
        ("kind", one_gap() + &action(2_500, &changed_action), 0, 1, 1),
        ("second", two + &action(3_500, &resync(1)) + &action(3_600, &resync(7)), 1, 2, 2),
    ] {
        for flag in [LENIENT, STRICT] {
            let run = check(name, &text, flag);
            run.fails(&format!("FAIL: actions differ at index {index} (from 0): {logged} logged, {emitted} emitted"));
            assert!(!run.err.contains("SECRET") && !run.err.contains("order_id"), "{}", run.err);
        }
    }
}

#[test]
fn an_action_logged_before_its_trigger_fails_both_modes() {
    for flag in [LENIENT, STRICT] {
        let run = check("reversed", &(one_gap() + &action(1_999, &resync(1))), flag);
        run.fails("FAIL: action 0 (from 0) was logged 1 ns before its trigger event: 1 logged, 1 emitted");
    }
}

/// The strategy gives up on the snapshot that also asks for a resync, so the
/// network thread's record of that action comes after the strategy finished.
fn finished_session() -> String {
    let snapshot = json!({ "type": "orderbook_snapshot", "sid": 1, "seq": 1,
        "msg": { "market_ticker": "T", "yes_dollars_fp": [["0.0100", "10.00"]] } });
    line(1_000, 0, "start", json!({ "tickers": ["T"], "test_resync": true, "strategy": "place_cancel" }))
        + &line(1_100, 1, "http_request", json!(""))
        + &line(1_200, 1, "http_response", json!("HTTP/1.1 101 Switching Protocols"))
        + &ws_in(2_000, snapshot)
}

#[test]
fn actions_after_the_strategy_finished_are_read_without_new_decisions() {
    // Messages that would print and emit a second resync if still processed.
    let later = gap(3_000, 1);
    let logged = finished_session() + &later + &action(4_000, &resync(1));
    for flag in [LENIENT, STRICT] {
        let once = check("finished", &logged, flag);
        once.passes("PASS: exact actions: 1 logged, 1 emitted");
        assert_eq!(once.action_lines(), [printed(2_000, 1)]);
        assert!(!once.out.contains("3000 ") && !once.err.contains("gap"), "{}{}", once.out, once.err);

        let twice = check("duplicate", &(logged.clone() + &action(4_100, &resync(1))), flag);
        twice.fails("FAIL: actions differ at index 1 (from 0): 2 logged, 1 emitted");

        let damaged = check("damaged-after", &(logged.clone() + "SECRET\n"), flag);
        damaged.fails("FAIL: cannot check the log: record 9: malformed record");
    }
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(bytes).unwrap();
    enc.finish().unwrap()
}

#[test]
fn strict_rejects_damaged_logs() {
    let good = one_gap() + &action(2_500, &resync(1));
    let whole = gzip(good.as_bytes());
    let no_trailer = whole[..whole.len() - 8].to_vec();
    let mut bad_checksum = whole.clone();
    let at = bad_checksum.len() - 8;
    bad_checksum[at] ^= 1;
    let half_member = [whole.clone(), gzip(b"x")[..5].to_vec()].concat();
    let bad_payload = action(2_600, &json!({ "action": "SECRET" }));
    let cases: [(&str, Vec<u8>, &str); 10] = [
        ("empty.log", vec![], "no leading start record"),
        ("no-start.log", gap(2_000, 1).into_bytes(), "no leading start record"),
        ("trailing.log", (good.clone() + "{\"SECRET\n").into_bytes(), "record 6: malformed record"),
        ("payload.log", (good.clone() + &bad_payload).into_bytes(), "record 6: malformed record"),
        ("cut.log", (good.clone() + "{\"ts\":9").into_bytes(), "record 6: the last line is incomplete"),
        ("no-newline.log", good.trim_end().into(), "record 5: the last line is incomplete"),
        ("empty.log.gz", vec![], "record 1: the compressed log is cut off"),
        ("no-trailer.log.gz", no_trailer.clone(), "record 6: the compressed log is cut off"),
        ("half-member.log.gz", half_member, "record 6: the compressed log is cut off"),
        ("checksum.log.gz", bad_checksum, "record 6: corrupt gzip stream does not have a matching checksum"),
    ];
    for (name, bytes, why) in cases {
        let log = Log::new(name, &bytes);
        let run = hft(&["replay", STRICT, log.path()]);
        run.fails(&format!("FAIL: cannot check the log: {why}"));
        assert!(!run.err.contains("SECRET"), "{}", run.err);
    }

    let log = Log::new("whole.log.gz", &whole);
    hft(&["replay", STRICT, log.path()]).passes("PASS: exact actions: 1 logged, 1 emitted");

    // Interrupted logs stay usable without the strict flag.
    for (name, bytes) in [("lenient-cut.log", (good.clone() + "{\"ts\":9").into_bytes()), ("lenient.log.gz", no_trailer)] {
        let log = Log::new(name, &bytes);
        let plain = hft(&["replay", log.path()]);
        assert_eq!((plain.code, plain.action_lines()), (0, vec![printed(2_000, 1).as_str()]), "{}", plain.err);
        hft(&["replay", LENIENT, log.path()]).passes("PASS: exact actions: 1 logged, 1 emitted");
    }
}

#[test]
fn invalid_selections_fail_before_the_log_is_opened() {
    let missing = "/nonexistent/hft-actions.log";
    for (args, why) in [
        (vec![LENIENT, STRICT], "choose one of --check-actions and --check-actions-strict"),
        (vec![STRICT, LENIENT], "choose one of --check-actions and --check-actions-strict"),
        (vec!["--check-action-strict"], "unknown replay flag --check-action-strict"),
        (vec![LENIENT, "--strict"], "unknown replay flag --strict"),
    ] {
        let mut all = vec!["replay"];
        all.extend(args);
        all.push(missing);
        let run = hft(&all);
        assert!(run.code == 1 && run.err.contains(why) && run.out.is_empty(), "{all:?}: {}", run.err);
        assert!(!run.err.contains("No such file"), "{}", run.err);
    }
}

#[test]
fn the_same_log_gives_the_same_output_and_the_strategy_override_still_works() {
    let log = Log::new("twice.log", (finished_session() + &action(4_000, &resync(1))).as_bytes());
    let first = hft(&["replay", STRICT, log.path()]);
    let second = hft(&["replay", STRICT, log.path()]);
    assert_eq!((first.code, &first.out, &first.err), (second.code, &second.out, &second.err));
    assert_eq!(first.action_lines(), [printed(2_000, 1)]);

    // Recorded without a strategy, replayed with one.
    let log = Log::new("override.log", (one_gap() + &action(2_500, &resync(1))).as_bytes());
    hft(&["replay", "--place-cancel", STRICT, log.path()]).passes("PASS: exact actions: 1 logged, 1 emitted");
}

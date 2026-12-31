//! `hft lab backtest --json` through the real binary. Every input is synthetic.
//!
//! Hand-worked trade, used throughout: buying 10 Up at 0.50 costs $5 plus a
//! 0.05 * 10 * 0.50 * 0.50 = $0.125 fee, $5.125 in all. If Up wins it pays $10
//! (profit +4.875), otherwise $0 (profit -5.125).
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output};

const DEMO_CONFIG: &str = "lab/demo/config.json";
const COINBASE: &str = include_str!("../lab/demo/coinbase.log");
const POLY: &str = include_str!("../lab/demo/polymarket.log");
const NS: u64 = 1_000_000_000;

/// A session folder that is removed when the test ends. Configs go in it too.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, coinbase: &str, polymarket: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-json-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("coinbase.log"), coinbase).unwrap();
        std::fs::write(dir.join("polymarket.log"), polymarket).unwrap();
        Session(dir)
    }

    fn demo(name: &str) -> Self {
        Session::new(name, COINBASE, POLY)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }

    /// The demo's strategy under the file name `file`, with `extra` settings.
    fn config(&self, file: &str, extra: Value) -> String {
        let mut cfg = json!({"name": "same", "strategy": "always_up", "model": "point", "shares": 10});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let path = self.0.join(format!("{file}.json"));
        std::fs::write(&path, cfg.to_string()).unwrap();
        path.to_str().unwrap().into()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn command(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hft"));
    c.arg("lab").args(args).env_remove("LAB_FIRST_WINDOW").env_remove("LAB_LAST_WINDOW");
    c
}

fn run(args: &[&str]) -> Output {
    command(args).output().unwrap()
}

/// (stdout, stderr) of a command that must succeed.
fn ok(args: &[&str]) -> (String, String) {
    text(run(args))
}

fn text(o: Output) -> (String, String) {
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(o.status.success(), "{err}");
    (String::from_utf8(o.stdout).unwrap(), err)
}

/// Stdout must be one object and one newline. Parsing all of it shows that
/// nothing else leaked in.
fn document(stdout: &str) -> Value {
    let body = stdout.strip_suffix('\n').unwrap_or_else(|| panic!("no newline: {stdout:?}"));
    assert!(body.starts_with('{') && !body.contains('\n'), "{stdout:?}");
    serde_json::from_str(body).unwrap()
}

/// `backtest --json` over `session` with the given configs.
fn json_run(session: &Session, configs: &[&str]) -> Value {
    let mut args = vec!["backtest", "--json", session.path()];
    args.extend(configs);
    document(&ok(&args).0)
}

fn audit(session: &Session, config: &str) -> Value {
    serde_json::from_str(&ok(&["audit", session.path(), config]).0).unwrap()
}

fn close(value: &Value, want: f64, what: &str) {
    let got = value.as_f64().unwrap_or_else(|| panic!("{what}: not a number: {value}"));
    assert!((got - want).abs() < 1e-9, "{what}: {got}, not {want}");
}

fn identity(r: &Value) {
    let f = |k: &str| r[k].as_f64().unwrap_or_else(|| panic!("no {k}: {r}"));
    close(&r["end_cash"], f("start_cash") + f("pnl") + f("est_pnl") - f("open_cost") + f("conflict_paid"), "end_cash");
}

fn counts(r: &Value) -> [u64; 7] {
    ["windows", "official", "estimated", "conflicting", "unknown", "unmatched", "unsettled"]
        .map(|k| r[k].as_u64().unwrap_or_else(|| panic!("no {k}: {r}")))
}

fn money(r: &Value, want: [f64; 5]) {
    for (k, v) in ["pnl", "est_pnl", "open_cost", "conflict_paid", "fees"].iter().zip(want) {
        close(&r[*k], v, k);
    }
    identity(r);
}

fn tick(sec: u64, mid: u64) -> String {
    let data = json!({"type":"ticker", "best_bid": (mid - 1).to_string(), "best_ask": (mid + 1).to_string()});
    json!({"ts": sec * NS, "conn": 10, "kind": "ws_in", "data": data.to_string()}).to_string() + "\n"
}

fn resolution(sec: u64, start: u64, up_won: bool) -> String {
    json!({"ts": sec * NS, "conn": 21, "kind": "resolution", "data": {"start": start, "up_won": up_won}})
        .to_string() + "\n"
}

/// The demo's Polymarket feed with its resolution (the last line) removed.
fn unresolved() -> String {
    let (kept, last) = POLY.trim_end().rsplit_once('\n').unwrap();
    assert!(last.contains("resolution"));
    format!("{kept}\n")
}

/// The demo opens at 10000; this closes lower, so the estimate is Down.
fn closed_down() -> String {
    format!("{COINBASE}{}", tick(1500, 9000))
}

/// Four markets, one of each status, each holding 10 Up bought at 0.50.
///   A 1200: opens 10000, official Up: +4.875
///   B 1500: says Up (paid $10), then Down: 5.125 open cost, 10 conflict paid
///   C 1800: opens 10000, closes 9000, no result: estimated, -5.125
///   D 2100: never closes, no result: 5.125 open cost
///   3000:   a result with no market: unmatched
fn one_of_each() -> (String, String) {
    let mut coinbase = String::new();
    let mut poly = resolution(1100, 1200, true);
    for (start, up, down, mid) in
        [(1200, "Au", "Ad", 10000), (1500, "Bu", "Bd", 10000), (1800, "Cu", "Cd", 10000), (2100, "Du", "Dd", 9000)]
    {
        let ts = (start - 1) * NS;
        poly += &(json!({"ts": ts, "conn": 21, "kind": "market",
            "data": {"start": start, "end": start + 300, "up_token": up, "down_token": down}}).to_string() + "\n");
        let book = |token| json!({"event_type": "book", "asset_id": token,
            "bids": [{"price": "0.38", "size": "20"}], "asks": [{"price": "0.50", "size": "20"}]});
        let books = json!([book(up), book(down)]).to_string();
        poly += &(json!({"ts": ts, "conn": 20, "kind": "ws_in", "data": books}).to_string() + "\n");
        coinbase += &tick(start, mid);
        // A second event, so the order placed on the first one can fill.
        coinbase += &tick(start, mid).replacen(&(start * NS).to_string(), &(start * NS + NS / 2).to_string(), 1);
    }
    poly += &resolution(2500, 1500, true);
    poly += &resolution(2501, 1500, false);
    poly += &resolution(2502, 3000, true);
    (coinbase, poly)
}

#[test]
fn the_demo_keeps_full_precision_and_the_text_output_is_unchanged() {
    let (out, err) = ok(&["backtest", "--json", "lab/demo", DEMO_CONFIG]);
    let d = document(&out);
    assert_eq!(d["schema_version"], 1);
    assert_eq!(d["integrity"], "legacy_unverified");
    assert_eq!(d["replay_cutoff_ns"], Value::Null);
    assert!(err.contains("legacy input"), "{err}");
    assert_eq!(d["results"].as_array().unwrap().len(), 1);
    let r = &d["results"][0];
    assert_eq!(r["config_index"], 0);
    assert_eq!(r["name"], "synthetic");
    assert_eq!((&r["first_window"], &r["last_window"]), (&json!(0), &json!(0)));
    assert_eq!(r["maker_queue"], "front");
    assert_eq!(r["fees_label"], "custom");
    assert_eq!(r["fee_mismatch"], 0);
    assert_eq!(r["fills"], 1);
    assert_eq!(r["traded_windows"], 1);
    money(r, [4.875, 0.0, 0.0, 0.0, 0.125]);
    close(&r["start_cash"], 1000.0, "start_cash");
    close(&r["end_cash"], 1004.875, "end_cash");
    assert_eq!(counts(r), [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(r["exclusions"]["order_drops"]["maker_live"], 0);
    for k in ["outdated_updates", "sequence_gaps", "unsequenced_updates"] {
        assert!(r["exclusions"][k].is_u64(), "{k}: {r}");
    }
    assert_eq!((&r["late_orders"], &r["trimmed_shares"], &r["depth_blocked"]), (&json!(0), &json!(0.0), &json!(0.0)));
    assert_eq!(r["config"]["strategy"], "always_up");
    assert_eq!(r["config"], audit(&Session::demo("demo-audit"), DEMO_CONFIG)["config"]);

    let (table, _) = ok(&["backtest", "lab/demo", DEMO_CONFIG]);
    let row = table.lines().find(|l| l.starts_with("synthetic ")).unwrap();
    assert_eq!(row.split_whitespace().nth(1), Some("+4.88"), "{row}");
}

/// Each result without its index, which is all that may differ from a run alone.
fn alone(mut r: Value) -> Value {
    r.as_object_mut().unwrap().remove("config_index");
    r
}

#[test]
fn a_sweep_answers_every_argument_in_order_as_if_run_alone() {
    let (coinbase, poly) = one_of_each();
    let s = Session::new("sweep", &coinbase, &poly);
    let early = s.config("a", json!({"last_window": 1200}));
    let late = s.config("b", json!({"first_window": 1800, "maker_queue": "back"}));
    let d = json_run(&s, &[&late, &early, &late]);
    let results = d["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    for (i, (r, path)) in results.iter().zip([&late, &early, &late]).enumerate() {
        assert_eq!(r["config_index"], i);
        assert_eq!(r["name"], "same");
        assert_eq!(alone(r.clone()), alone(json_run(&s, &[path])["results"][0].clone()), "{i}");
        identity(r);
    }
    let (late, early) = (&results[0], &results[1]);
    assert_eq!((&late["first_window"], &late["last_window"], &late["maker_queue"]), (&json!(1800), &json!(0), &json!("back")));
    assert_eq!((&early["first_window"], &early["last_window"], &early["maker_queue"]), (&json!(0), &json!(1200), &json!("front")));
    // Traded figures follow the range: C and D late, A early.
    assert_eq!((&late["fills"], &early["fills"]), (&json!(2), &json!(1)));
    money(late, [0.0, -5.125, 5.125, 0.0, 0.25]);
    money(early, [4.875, 0.0, 0.0, 0.0, 0.125]);
    // The status counts cover the whole session whatever the range.
    for r in [late, early] {
        assert_eq!(&counts(r)[..6], [2, 1, 1, 1, 1, 1], "{r}");
    }
}

#[test]
fn environment_window_overrides_are_reported_and_applied() {
    let (coinbase, poly) = one_of_each();
    let s = Session::new("env", &coinbase, &poly);
    let a = s.config("a", json!({}));
    let b = s.config("b", json!({"first_window": 1800, "last_window": 2100}));
    let out = command(&["backtest", "--json", s.path(), &a, &b])
        .env("LAB_FIRST_WINDOW", "1500")
        .env("LAB_LAST_WINDOW", "1800")
        .output()
        .unwrap();
    let d = document(&text(out).0);
    let written = s.config("c", json!({"first_window": 1500, "last_window": 1800}));
    let want = alone(json_run(&s, &[&written])["results"][0].clone());
    for r in d["results"].as_array().unwrap() {
        assert_eq!((&r["first_window"], &r["last_window"]), (&json!(1500), &json!(1800)));
        assert_eq!(alone(r.clone()), want);
    }
}

#[test]
fn nothing_scored_and_nothing_traded_are_zeros_and_null_scores() {
    let s = Session::demo("empty");
    // The only market starts before the range: nothing is traded or forecast.
    let outside = s.config("outside", json!({"first_window": 1500}));
    let r = json_run(&s, &[&outside])["results"][0].clone();
    assert_eq!((&r["fills"], &r["forecasts"], &r["traded_windows"]), (&json!(0), &json!(0), &json!(0)));
    assert_eq!((&r["brier_model"], &r["brier_market"]), (&Value::Null, &Value::Null));
    money(&r, [0.0; 5]);
    close(&r["end_cash"], 1000.0, "end_cash");
    // No fills, but both evaluations (1200 s, and 1203 s once the books are
    // back) are scored: the model says 0.5 and the Up mid is 0.44, and Up won.
    let idle = s.config("idle", json!({"strategy": "none"}));
    let r = json_run(&s, &[&idle])["results"][0].clone();
    assert_eq!((&r["fills"], &r["forecasts"]), (&json!(0), &json!(2)));
    close(&r["brier_model"], 0.25, "brier_model");
    close(&r["brier_market"], 0.3136, "brier_market");
    money(&r, [0.0; 5]);
}

#[test]
fn estimated_unknown_and_conflicting_money_stay_apart() {
    let conflict = unresolved() + &resolution(1501, 1200, true) + &resolution(1502, 1200, false);
    for (name, coinbase, poly, want_money, want_counts) in [
        ("estimated", closed_down(), unresolved(), [0.0, -5.125, 0.0, 0.0, 0.125], [1, 0, 1, 0, 0, 0, 0]),
        ("unknown", COINBASE.to_string(), unresolved(), [0.0, 0.0, 5.125, 0.0, 0.125], [0, 0, 0, 0, 1, 0, 1]),
        ("conflict", closed_down(), conflict, [0.0, 0.0, 5.125, 10.0, 0.125], [0, 0, 0, 1, 0, 0, 1]),
    ] {
        let s = Session::new(name, &coinbase, &poly);
        let r = json_run(&s, &[&s.config("c", json!({}))])["results"][0].clone();
        money(&r, want_money);
        assert_eq!(counts(&r), want_counts, "{name}");
        assert_eq!((&r["forecasts"], &r["brier_model"], &r["brier_market"]), (&json!(0), &Value::Null, &Value::Null));
    }
    let (coinbase, poly) = one_of_each();
    let s = Session::new("each", &coinbase, &poly);
    let r = json_run(&s, &[&s.config("c", json!({}))])["results"][0].clone();
    money(&r, [4.875, -5.125, 10.25, 10.0, 0.5]);
    close(&r["end_cash"], 999.5, "end_cash");
    assert_eq!(counts(&r), [2, 1, 1, 1, 1, 1, 2]);
}

/// The same records, numbered and closed as a new recorder writes them.
fn sequenced(log: &str) -> String {
    let mut out = String::new();
    let mut lines: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let last = lines.last().unwrap()["ts"].clone();
    lines.push(json!({"ts": last, "conn": 0, "kind": "feed_end", "data": null}));
    for (i, mut line) in lines.into_iter().enumerate() {
        line["lab_version"] = json!(1);
        line["lab_seq"] = json!(i + 1);
        out += &(line.to_string() + "\n");
    }
    out
}

fn without_last_line(log: &str) -> String {
    format!("{}\n", log.trim_end().rsplit_once('\n').unwrap().0)
}

#[test]
fn integrity_and_cutoff_match_audit_and_damage_yields_no_document() {
    let s = Session::new("sequenced", &sequenced(COINBASE), &sequenced(POLY));
    let c = s.config("c", json!({}));
    let d = json_run(&s, &[&c]);
    assert_eq!((&d["integrity"], &d["replay_cutoff_ns"]), (&json!("sequenced"), &Value::Null));
    assert_eq!(audit(&s, &c)["integrity"], "sequenced");

    // Coinbase loses its end marker: replay stops at its last record, 1200 s.
    let s = Session::new("cut", &without_last_line(&sequenced(COINBASE)), &sequenced(POLY));
    let c = s.config("c", json!({}));
    let refused = run(&["backtest", "--json", s.path(), &c]);
    assert!(!refused.status.success() && refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("missing feed_end"));
    let (out, err) = ok(&["backtest", "--json", "--allow-incomplete", s.path(), &c, &c]);
    let d = document(&out);
    assert_eq!(d["integrity"], "incomplete");
    assert_eq!(d["replay_cutoff_ns"].as_u64(), Some(1_200 * NS));
    assert_eq!(err.matches("INCOMPLETE:").count(), 1, "one replay for both configs: {err}");
    let m: Value = serde_json::from_str(&ok(&["audit", "--allow-incomplete", s.path(), &c]).0).unwrap();
    assert_eq!((&m["integrity"], &m["replay_cutoff_ns"]), (&d["integrity"], &d["replay_cutoff_ns"]));

    // Damage, even after the cut, leaves nothing on stdout.
    let broken = format!("{POLY}not json\n");
    let cut = format!("{COINBASE}{{");
    for (name, coinbase, poly, allow) in [
        ("bad-line", COINBASE, broken.as_str(), false),
        ("bad-after-cut", cut.as_str(), broken.as_str(), true),
    ] {
        let s = Session::new(name, coinbase, poly);
        let c = s.config("c", json!({}));
        let mut args = vec!["backtest", "--json", s.path(), &c];
        if allow {
            args.push("--allow-incomplete");
        }
        let o = run(&args);
        assert!(!o.status.success() && o.stdout.is_empty(), "{name}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("line 9"), "{name}");
    }
}

#[test]
fn stdout_holds_the_document_alone() {
    // A market that records a different fee, a config that asks to be verbose,
    // and a maker that assumes first place: every message there is.
    let poly = POLY.replacen(r#""down_token":"D""#, r#""down_token":"D","fees_enabled":false"#, 1);
    assert_ne!(poly, POLY);
    let s = Session::new("noisy", COINBASE, &poly);
    let loud = s.config("loud", json!({"verbose": true}));
    let maker = s.config("maker", json!({"strategy": "fair_value_maker"}));
    let (out, err) = ok(&["backtest", "--json", s.path(), &loud, &maker]);
    let d = document(&out);
    assert_eq!(d["results"][0]["config"]["verbose"], false);
    assert_eq!(d["results"][0]["fee_mismatch"], 1);
    for message in ["legacy input", "warning: the recorded fee differs", "maker_queue=front assume"] {
        assert_eq!(err.matches(message).count(), if message == "legacy input" { 2 } else { 1 }, "{message}: {err}");
    }
    // The same config is chatty in text mode, so this is what was suppressed.
    assert!(ok(&["backtest", s.path(), &loud]).0.contains(" FILL "));
}

#[test]
fn bad_command_lines_are_refused_with_usage() {
    for args in [
        &["backtest", "--json", "-v", "lab/demo", DEMO_CONFIG][..],
        &["backtest", "-v", "--json", "lab/demo", DEMO_CONFIG],
        &["backtest", "--json", "--json", "lab/demo", DEMO_CONFIG],
        &["backtest", "--json", "--allow-incomplete", "--allow-incomplete", "lab/demo", DEMO_CONFIG],
        &["backtest", "--jsn", "lab/demo", DEMO_CONFIG],
        &["backtest", "--json", "lab/demo"],
        &["audit", "--json", "lab/demo", DEMO_CONFIG],
        &["export", "--json", "lab/demo", DEMO_CONFIG],
    ] {
        let o = run(args);
        assert!(!o.status.success() && o.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("usage"), "{args:?}");
    }
}

#[test]
fn a_broken_sink_fails_the_run() {
    // A pipe nobody will ever read: every write to it fails.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let o = command(&["backtest", "--json", "lab/demo", DEMO_CONFIG]).stdout(writer).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(err.contains("BrokenPipe") && !err.contains("panicked"), "{err}");
}

/// A maker bid for 10 Up resting from 1200.1, then the connection drops.
fn dropped_bid() -> (String, String) {
    let line = |ms: u64, conn: u64, kind: &str, data: Value| {
        json!({"ts": ms * 1_000_000, "conn": conn, "kind": kind, "data": data}).to_string() + "\n"
    };
    let book = |token: &str, bid: &str, ask: &str| json!({"event_type": "book", "asset_id": token,
        "bids": [{"price": bid, "size": "50"}], "asks": [{"price": ask, "size": "100"}]});
    let books = json!([book("U", "0.39", "0.50"), book("D", "0.56", "0.60")]).to_string();
    let poly = line(1_199_000, 21, "market", json!({"start": 1200, "end": 1500, "up_token": "U",
            "down_token": "D", "fees_enabled": false}))
        + &line(1_199_500, 20, "ws_in", json!(books))
        + &line(1_200_500, 20, "ws_close", json!("synthetic"))
        + &resolution(1600, 1200, true);
    (COINBASE.to_string(), poly)
}

#[test]
fn repeated_mixed_sweeps_are_identical_and_agree_with_audit() {
    let (coinbase, poly) = dropped_bid();
    let s = Session::new("mixed", &coinbase, &poly);
    let maker = s.config("maker", json!({"strategy": "fair_value_maker"}));
    let free = s.config("free", json!({"fee_rate": 0.0, "maker_fee_rate": 0.0}));
    let idle = s.config("idle", json!({"strategy": "none"}));
    let args = ["backtest", "--json", s.path(), &maker, &free, &idle];
    let (once, err) = ok(&args);
    assert_eq!(once, ok(&args).0);
    // Each file is opened once however many configs there are.
    assert_eq!(err.matches("legacy input").count(), 2, "{err}");
    let results = document(&once)["results"].as_array().unwrap().clone();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["exclusions"]["order_drops"]["maker_live"], 1);
    assert_eq!(results[0]["exclusions"]["order_drops"]["maker_live_hundredths"], 1000);
    assert_eq!((&results[0]["fee_mismatch"], &results[1]["fee_mismatch"]), (&json!(1), &json!(0)));
    for (r, path) in results.iter().zip([&maker, &free, &idle]) {
        let m = audit(&s, path);
        for (ours, theirs) in [
            ("config", "config"), ("maker_queue", "maker_queue"), ("exclusions", "exclusions"),
            ("fee_mismatch", "fee_mismatch"), ("pnl", "pnl"), ("est_pnl", "est_pnl"),
            ("open_cost", "open_cost"), ("conflict_paid", "conflict_paid"), ("forecasts", "forecasts_scored"),
            ("windows", "windows_with_results"), ("official", "official_results"),
            ("estimated", "estimated_results"), ("conflicting", "conflicting_results"),
            ("unknown", "unknown_results"), ("unmatched", "unmatched_resolutions"),
            ("unsettled", "unsettled"), ("late_orders", "late_orders"),
            ("trimmed_shares", "trimmed_shares"), ("depth_blocked", "depth_blocked"),
        ] {
            assert_eq!(r[ours], m[theirs], "{ours}");
        }
        assert_eq!(r["fees_label"], m["assumptions"]["fees"]);
    }
}

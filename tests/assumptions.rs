//! Every result names its fee and contract assumptions, through the real
//! binary. Every input is synthetic.
//!
//! Hand-worked trade, used throughout (the demo session): buying 10 Up at 0.50
//! costs $5 plus rate * 10 * 0.50 * 0.50 in fees, and Up wins, paying $10.
//! At 0.05 the fee is $0.125 and the profit +4.875; at 0.10, $0.25 and +4.75.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output};

const COINBASE: &str = include_str!("../lab/demo/coinbase.log");
const POLY: &str = include_str!("../lab/demo/polymarket.log");
const ENTRY: &str = "polymarket-btc-updown-2026-12-30";

/// A session folder, with a config beside the logs, removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, polymarket: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-assumptions-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("coinbase.log"), COINBASE).unwrap();
        std::fs::write(dir.join("polymarket.log"), polymarket).unwrap();
        Session(dir)
    }

    /// The demo's strategy, naming no fee, plus `extra` settings.
    fn config(&self, name: &str, extra: Value) -> PathBuf {
        let mut cfg = json!({"name": name, "strategy": "always_up", "model": "point", "shares": 10});
        cfg.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let path = self.0.join(format!("{name}.json"));
        std::fs::write(&path, cfg.to_string()).unwrap();
        path
    }

    fn command(&self, mode: &str, configs: &[PathBuf]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", mode])
            .arg(&self.0)
            .args(configs)
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap()
    }

    /// (stdout, stderr) of a run that must succeed.
    fn run(&self, mode: &str, extra: Value) -> (String, String) {
        let out = self.command(mode, &[self.config("run", extra)]);
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{err}");
        (String::from_utf8(out.stdout).unwrap(), err)
    }

    fn row(&self, extra: Value) -> String {
        self.run("backtest", extra).0.lines().find(|l| l.starts_with("run ")).unwrap().to_string()
    }

    fn audit(&self, extra: Value) -> Value {
        serde_json::from_str(&self.run("audit", extra).0).unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A `name=value` entry after the columns.
fn named<'a>(row: &'a str, name: &str) -> &'a str {
    row.split_whitespace()
        .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no {name} in {row}"))
}

/// pnl, fills, fees: what was charged.
fn charged(row: &str) -> Vec<&str> {
    row.split_whitespace().skip(1).take(3).collect()
}

/// The demo's Polymarket feed with its market record(s) replaced: one record
/// for each set of extra fields, in order.
fn with_markets(records: &[Value]) -> String {
    let (first, rest) = POLY.split_once('\n').unwrap();
    let market: Value = serde_json::from_str(first).unwrap();
    assert_eq!(market["kind"], "market");
    let mut out = String::new();
    for extra in records {
        let mut m = market.clone();
        m["data"].as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        out += &(m.to_string() + "\n");
    }
    out + rest
}

fn fee(rate: f64) -> Value {
    json!({"fees_enabled": true,
           "fee_schedule": {"rate": rate, "exponent": 1, "takerOnly": true, "rebateRate": 0.2}})
}

#[test]
fn an_unknown_schedule_is_refused_at_load_listing_the_known_ones() {
    let s = Session::new("unknown", POLY);
    for mode in ["backtest", "audit", "export"] {
        let out = s.command(mode, &[s.config("run", json!({"fee_schedule": "kalshi"}))]);
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(!out.status.success(), "{mode}");
        assert!(err.contains("run.json") && err.contains("unknown fee_schedule") && err.contains("kalshi") && err.contains(ENTRY), "{err}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn a_default_run_names_its_schedule_everywhere() {
    let s = Session::new("default", POLY);
    for extra in [json!({}), json!({"fee_schedule": ENTRY})] {
        let row = s.row(extra);
        assert_eq!(charged(&row), ["+4.88", "1", "0.12"], "{row}");
        assert_eq!(named(&row, "fees"), ENTRY);
        assert_eq!(named(&row, "fee_mismatch"), "0");
    }
    let m = s.audit(json!({}));
    let a = &m["assumptions"];
    assert_eq!(a["fee_schedule"]["id"], ENTRY);
    assert_eq!(a["fee_schedule"]["venue"], "Polymarket");
    assert_eq!(a["fee_schedule"]["taker_rate"], 0.05);
    assert_eq!(a["fee_schedule"]["maker_rate"], 0.0);
    assert_eq!(a["fee_schedule"]["checked"], "2026-12-30");
    assert_eq!(a["fee_schedule"]["source"], "docs.polymarket.com/trading/fees");
    assert!(a["fee_schedule"]["contract"].is_string());
    assert_eq!(a["fees"], ENTRY);
    assert_eq!(a["rates"], json!({"taker": 0.05, "maker": 0.0}));
    assert_eq!(a["overridden"], false);
    assert_eq!(a["contract"], "btc-updown-5m");
    assert_eq!(a["settlement_model"], "point");
    assert_eq!(a["payout_per_share"], 1.0);
    // The resolved config still shows the numbers charged, as it always did.
    assert_eq!(m["config"]["fee_rate"], 0.05);
    assert_eq!(m["config"]["maker_fee_rate"], 0.0);
}

#[test]
fn any_override_is_labelled_custom() {
    let s = Session::new("custom", POLY);
    for (extra, taker, maker, result) in [
        (json!({"fee_rate": 0.10}), 0.10, 0.0, ["+4.75", "1", "0.25"]),
        (json!({"maker_fee_rate": 0.02}), 0.05, 0.02, ["+4.88", "1", "0.12"]),
        (json!({"fee_rate": 0.05, "maker_fee_rate": 0.0}), 0.05, 0.0, ["+4.88", "1", "0.12"]),
    ] {
        let row = s.row(extra.clone());
        assert_eq!(named(&row, "fees"), "custom", "{extra}");
        assert_eq!(charged(&row), result, "{extra}");
        let a = &s.audit(extra)["assumptions"];
        assert_eq!(a["fees"], "custom");
        assert_eq!(a["overridden"], true);
        assert_eq!(a["rates"], json!({"taker": taker, "maker": maker}));
        assert_eq!(a["fee_schedule"]["id"], ENTRY);
    }
}

#[test]
fn only_five_minute_btc_markets_are_accepted() {
    for (name, extra, label) in [
        ("long", json!({"slug": "btc-updown-15m-1200", "end": 2100}), "btc-updown-15m-1200"),
        ("bare-long", json!({"end": 2100}), "1200"),
        ("eth", json!({"slug": "eth-updown-5m-1200"}), "eth-updown-5m-1200"),
        // The right length does not excuse the wrong name.
        ("slug-15m", json!({"slug": "btc-updown-15m-1200"}), "btc-updown-15m-1200"),
    ] {
        let s = Session::new(name, &with_markets(&[extra]));
        for mode in ["backtest", "audit", "export"] {
            let out = s.command(mode, &[s.config("run", json!({}))]);
            let err = String::from_utf8(out.stderr).unwrap();
            assert!(!out.status.success(), "{name} {mode}");
            assert!(err.contains("market") && err.contains(label) && err.contains("five-minute"), "{name}: {err}");
        }
    }
    for (name, extra) in [("good-slug", json!({"slug": "btc-updown-5m-1200"})), ("no-slug", json!({}))] {
        let s = Session::new(name, &with_markets(&[extra]));
        assert_eq!(charged(&s.row(json!({}))), ["+4.88", "1", "0.12"]);
    }
}

fn fee_warnings(stderr: &str) -> usize {
    stderr.lines().filter(|l| l.starts_with("warning:") && l.contains("fee")).count()
}

/// (confirmed, mismatched, without evidence), after checking that the row and
/// the audit agree, and that each warns once, on stderr, only for a mismatch.
fn evidence(s: &Session, extra: Value) -> (u64, u64, u64) {
    let (out, err) = s.run("backtest", extra.clone());
    let row = out.lines().find(|l| l.starts_with("run ")).unwrap();
    let (audit_out, audit_err) = s.run("audit", extra);
    // Parsing the whole of stdout shows no warning leaked into the manifest.
    let m: Value = serde_json::from_str(&audit_out).unwrap();
    let count = |k: &str| m["fee_evidence"][k].as_u64().unwrap_or_else(|| panic!("no {k}: {m}"));
    let found = (count("confirmed"), count("mismatched"), count("without_evidence"));
    assert_eq!(named(row, "fee_mismatch"), found.1.to_string(), "{row}");
    assert_eq!(m["fee_mismatch"], found.1);
    for stderr in [&err, &audit_err] {
        assert_eq!(fee_warnings(stderr), usize::from(found.1 > 0), "{stderr}");
    }
    found
}

#[test]
fn the_recorded_fee_is_compared_and_never_charged() {
    let schedule = |s: Value| json!({"fees_enabled": true, "fee_schedule": s});
    for (i, (recorded, want)) in [
        (fee(0.05), (1, 0, 0)),
        // Different, disabled, another formula, unreadable.
        (fee(0.07), (0, 1, 0)),
        (json!({"fees_enabled": false}), (0, 1, 0)),
        (schedule(json!({"rate": 0.05, "exponent": 2, "takerOnly": true})), (0, 1, 0)),
        (schedule(json!("0.05")), (0, 1, 0)),
        (schedule(json!({"rate": "0.05", "exponent": 1, "takerOnly": true})), (0, 1, 0)),
        (schedule(json!({"rate": 0.05, "takerOnly": true})), (0, 1, 0)),
        (schedule(json!({"rate": 0.05, "exponent": 1})), (0, 1, 0)),
        (json!({"fees_enabled": "yes"}), (0, 1, 0)),
        // Makers would pay too; the run charges them nothing.
        (schedule(json!({"rate": 0.05, "exponent": 1, "takerOnly": false})), (0, 1, 0)),
        // Nothing to compare with.
        (json!({}), (0, 0, 1)),
        (json!({"fees_enabled": true}), (0, 0, 1)),
    ].into_iter().enumerate() {
        let s = Session::new(&format!("evidence-{i}"), &with_markets(std::slice::from_ref(&recorded)));
        assert_eq!(evidence(&s, json!({})), want, "{recorded}");
        assert_eq!(charged(&s.row(json!({}))), ["+4.88", "1", "0.12"], "{recorded}");
    }
}

#[test]
fn the_recorded_fee_is_compared_with_the_rates_the_run_uses() {
    let s = Session::new("run-rates", &with_markets(&[fee(0.10)]));
    assert_eq!(evidence(&s, json!({})), (0, 1, 0));
    assert_eq!(evidence(&s, json!({"fee_rate": 0.10})), (1, 0, 0));
    assert_eq!(evidence(&s, json!({"fee_rate": 0.10, "maker_fee_rate": 0.02})), (0, 1, 0));
    // Fees switched off is a zero rate.
    let s = Session::new("run-free", &with_markets(&[json!({"fees_enabled": false})]));
    assert_eq!(evidence(&s, json!({"fee_rate": 0.0})), (1, 0, 0));
}

#[test]
fn a_market_recorded_again_counts_once_and_one_disagreement_is_enough() {
    let none = json!({});
    for (i, records) in [
        vec![fee(0.05), fee(0.05), fee(0.07)],
        vec![fee(0.07), fee(0.05)],
        vec![fee(0.07), fee(0.07), none.clone()],
    ].iter().enumerate() {
        let s = Session::new(&format!("again-{i}"), &with_markets(records));
        assert_eq!(evidence(&s, json!({})), (0, 1, 0), "{records:?}");
        // Splitting the run with the window levers leaves the market out.
        assert_eq!(evidence(&s, json!({"first_window": 1500})), (0, 0, 0), "{records:?}");
        assert_eq!(evidence(&s, json!({"last_window": 900})), (0, 0, 0), "{records:?}");
    }
    let s = Session::new("again-same", &with_markets(&[none, fee(0.05), fee(0.05)]));
    assert_eq!(evidence(&s, json!({})), (1, 0, 0));
}

#[test]
fn several_configs_warn_once_and_identical_runs_print_the_same() {
    let s = Session::new("same", &with_markets(&[fee(0.07)]));
    let configs = [s.config("a", json!({})), s.config("b", json!({"fee_rate": 0.10}))];
    let once = s.command("backtest", &configs);
    let twice = s.command("backtest", &configs);
    assert!(once.status.success());
    assert_eq!((&once.stdout, &once.stderr), (&twice.stdout, &twice.stderr));
    let err = String::from_utf8(once.stderr).unwrap();
    assert_eq!(err.lines().filter(|l| l.starts_with("warning:")).count(), 1, "{err}");
    // Each run's own audit is the same every time too.
    assert_eq!(s.audit(json!({})), s.audit(json!({})));
}

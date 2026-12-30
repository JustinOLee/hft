//! Official, estimated, conflicting and unknown results, through the real
//! binary. Every input is synthetic.
//!
//! Hand-worked trade, used throughout (lab/demo/config.json: "always_up",
//! "point" rule, 10 shares, fee 0.05): buying 10 Up at 0.50 costs
//! 10 * 0.50 + 0.05 * 10 * 0.50 * 0.50 = $5.125. If Up wins it pays $10
//! (profit +4.875), otherwise $0 (profit -5.125).
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const CONFIG: &str = "lab/demo/config.json";
const COINBASE: &str = include_str!("../lab/demo/coinbase.log");
const POLY: &str = include_str!("../lab/demo/polymarket.log");
const NS: u64 = 1_000_000_000;

/// A session folder that is removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, coinbase: &str, polymarket: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-outcomes-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("coinbase.log"), coinbase).unwrap();
        std::fs::write(dir.join("polymarket.log"), polymarket).unwrap();
        Session(dir)
    }

    fn run(&self, mode: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", mode])
            .arg(&self.0)
            .arg(CONFIG)
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    /// The config's row of the results table.
    fn row(&self) -> String {
        self.run("backtest").lines().find(|l| l.starts_with("synthetic ")).unwrap().to_string()
    }

    fn audit(&self) -> Value {
        serde_json::from_str(&self.run("audit")).unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The nine fixed columns: config, pnl, fills, fees, windows, traded,
/// brier, market, forecasts.
fn columns(row: &str) -> Vec<&str> {
    row.split_whitespace().take(9).collect()
}

/// A `name=value` entry after the columns.
fn named<'a>(row: &'a str, name: &str) -> &'a str {
    row.split_whitespace()
        .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no {name} in {row}"))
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

/// The demo's one tick opens the market at 10000. This one closes it lower,
/// so the estimate is that Down won.
fn closed_down() -> String {
    format!("{COINBASE}{}", tick(1500, 9000))
}

/// AC2. Status follows the proxy: close 9000 < open 10000, so Down won, and
/// the 10 Up shares are worth nothing: est_pnl = -5.125. Nothing is official,
/// so pnl is 0, no market is "traded" officially and no forecast is scored.
/// One fill and its $0.125 fee still happened.
#[test]
fn without_a_resolution_the_estimate_stays_out_of_official_figures() {
    let s = Session::new("estimated", &closed_down(), &unresolved());
    let row = s.row();
    assert_eq!(columns(&row), ["synthetic", "+0.00", "1", "0.12", "1", "0", "-", "-", "0"], "{row}");
    assert_eq!(named(&row, "estimated"), "1");
    assert_eq!(named(&row, "official"), "0");
    assert_eq!(named(&row, "est_pnl"), "-5.12");
    assert_eq!(named(&row, "open_cost"), "0.00");
}

/// AC3 (also AC2 on the demo exactly as shipped: it has no tick at the end of
/// the market, so there is nothing to estimate from).
#[test]
fn shares_with_no_result_are_a_cost_not_a_loss() {
    let s = Session::new("unknown", COINBASE, &unresolved());
    let row = s.row();
    assert_eq!(columns(&row), ["synthetic", "+0.00", "1", "0.12", "0", "0", "-", "-", "0"], "{row}");
    assert_eq!(named(&row, "unknown"), "1");
    assert_eq!(named(&row, "est_pnl"), "+0.00");
    assert_eq!(named(&row, "open_cost"), "5.12");
    assert!(s.run("backtest").contains("1 window(s) with shares not settled"));
}

/// AC4.
#[test]
fn repeated_results_count_once_and_disagreeing_ones_settle_nothing() {
    let table = |s: &Session| s.run("backtest").split_once('\n').unwrap().1.to_string();
    let once = Session::new("once", &closed_down(), POLY);
    let twice = Session::new("twice", &closed_down(), &format!("{POLY}{}", resolution(1502, 1200, true)));
    assert_eq!(table(&once), table(&twice));

    for first in [true, false] {
        let events = unresolved() + &resolution(1501, 1200, first) + &resolution(1502, 1200, !first);
        let s = Session::new(&format!("conflict-{first}"), &closed_down(), &events);
        let row = s.row();
        // The estimate exists, but a disputed market must not fall back to it.
        assert_eq!(columns(&row), ["synthetic", "+0.00", "1", "0.12", "0", "0", "-", "-", "0"], "{row}");
        assert_eq!(named(&row, "conflicting"), "1");
        assert_eq!(named(&row, "est_pnl"), "+0.00");
        assert_eq!(named(&row, "open_cost"), "5.12");
    }
}

/// Four markets, one of each status, each holding 10 Up bought at 0.50.
///
///   A 1200: opens 10000, result (before its market event) says Up: +4.875
///   B 1500: two results disagree: 5.125 of open cost
///   C 1800: opens 10000, closes 9000, no result: estimated, -5.125
///   D 2100: opens 9000, never closes, no result: 5.125 of open cost
///   3000:   a result with no market event: unmatched
///
/// So pnl +4.875, est_pnl -5.125, open_cost 10.25. Only A is scored, once:
/// the model says 0.5 (at the open) and the market 0.44, and Up won, so the
/// Brier scores are 0.25 and 0.56^2 = 0.3136.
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

/// AC5 and AC6.
#[test]
fn one_market_of_each_status() {
    let (coinbase, poly) = one_of_each();
    let s = Session::new("each", &coinbase, &poly);
    let row = s.row();
    assert_eq!(columns(&row), ["synthetic", "+4.88", "4", "0.50", "2", "1", "0.2500", "0.3136", "1"], "{row}");
    for status in ["official", "estimated", "conflicting", "unknown", "unmatched"] {
        assert_eq!(named(&row, status), "1", "{status}: {row}");
    }
    assert_eq!(named(&row, "est_pnl"), "-5.12");
    assert_eq!(named(&row, "open_cost"), "10.25");
    assert_eq!(s.run("backtest"), s.run("backtest"));
}

/// AC7.
#[test]
fn audit_reports_every_status() {
    let (coinbase, poly) = one_of_each();
    let m = Session::new("audit", &coinbase, &poly).audit();
    for (field, value) in [
        ("official_results", 1), ("estimated_results", 1), ("conflicting_results", 1),
        ("unknown_results", 1), ("unmatched_resolutions", 1), ("windows_with_results", 2),
        ("unsettled", 2), ("forecasts_scored", 1),
    ] {
        assert_eq!(m[field], value, "{field}");
    }
    for (field, value) in [("pnl", 4.875), ("est_pnl", -5.125), ("open_cost", 10.25)] {
        assert!((m[field].as_f64().unwrap() - value).abs() < 1e-9, "{field}: {}", m[field]);
    }
}

//! Early settlement and orders still on the way, through the real binary.
//! Every input is synthetic.
//!
//! Each market opens at 10000 under the "point" rule, so a strategy sees
//! P(Up) = 0.5. Taker fee 0.05, maker fee 0.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const NS: u64 = 1_000_000_000;

/// A session and its config, in a folder removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, config: Value, coinbase: Vec<(u64, String)>, polymarket: Vec<(u64, String)>) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-ledger-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut base = json!({"name":"ledger", "model":"point", "shares":10, "fee_rate":0.05});
        base.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), base.to_string()).unwrap();
        for (file, mut lines) in [("coinbase.log", coinbase), ("polymarket.log", polymarket)] {
            lines.sort_by_key(|l| l.0);
            let text: String = lines.into_iter().map(|l| l.1 + "\n").collect();
            std::fs::write(dir.join(file), text).unwrap();
        }
        Session(dir)
    }

    fn run(&self, mode: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", mode])
            .arg(&self.0)
            .arg(self.0.join("config.json"))
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    /// The results table, without the line naming the folder.
    fn table(&self) -> String {
        let out = self.run("backtest");
        assert_eq!(out, self.run("backtest"), "replays differ"); // AC10
        out.split_once('\n').unwrap().1.to_string()
    }

    fn row(&self) -> String {
        self.table().lines().find(|l| l.starts_with("ledger ")).unwrap().to_string()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// config, pnl, fills, fees
fn money(row: &str) -> Vec<&str> {
    row.split_whitespace().take(4).collect()
}

fn named<'a>(row: &'a str, name: &str) -> &'a str {
    row.split_whitespace()
        .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no {name} in {row}"))
}

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> (u64, String) {
    (ms, json!({"ts": ms * (NS / 1000), "conn": conn, "kind": kind, "data": data}).to_string())
}

fn tick(sec: u64) -> (u64, String) {
    let data = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
    line(sec * 1000, 10, "ws_in", json!(data.to_string()))
}

/// A five-minute market whose two books each bid 0.38 and offer at `ask`.
fn market(start: u64, ask: &str) -> Vec<(u64, String)> {
    let (up, down) = (format!("U{start}"), format!("D{start}"));
    let book = |token: &str| json!({"event_type":"book", "asset_id":token,
        "bids":[{"price":"0.38","size":"100"}], "asks":[{"price":ask,"size":"100"}]});
    let ms = (start - 1) * 1000;
    vec![
        line(ms, 21, "market", json!({"start":start, "end":start + 300, "up_token":up, "down_token":down})),
        line(ms, 20, "ws_in", json!(json!([book(&up), book(&down)]).to_string())),
    ]
}

fn resolution(sec: u64, start: u64, up_won: bool) -> (u64, String) {
    line(sec * 1000, 21, "resolution", json!({"start":start, "up_won":up_won}))
}

/// Someone sells 100 Up at 0.38, hitting whatever Up bid we have resting.
fn seller(ms: u64) -> (u64, String) {
    let data = json!({"event_type":"last_trade_price", "asset_id":"U1200", "side":"SELL", "price":"0.38", "size":"100"});
    line(ms, 20, "ws_in", json!(data.to_string()))
}

/// Two markets, A (1200, ask 0.99) then B (1800, ask 0.50), and a budget of
/// $9.91 with "always_up" (limit 0.99). One share can cost at most
/// 0.99 + 0.05 * 0.99 * 0.01 = 0.990495, so 10 shares of A reserve and, at
/// that ask, cost $9.90495. That leaves $0.00505: not one hundredth of a share.
/// A's payout of $10 is what makes B affordable: 10 * 0.50 + 0.125 = $5.125.
fn two_markets(name: &str, results: &[(u64, bool)]) -> Session {
    let mut poly = [market(1200, "0.99"), market(1800, "0.50")].concat();
    poly.extend(results.iter().map(|&(sec, up)| resolution(sec, 1200, up)));
    poly.push(resolution(2200, 1800, true));
    let coinbase = vec![tick(1200), tick(1201), tick(1800), tick(1801)];
    Session::new(name, json!({"strategy":"always_up", "budget":9.91}), coinbase, poly)
}

/// AC1. A wins +0.09505, B wins +4.875: +4.97. Fees 0.00495 + 0.125.
#[test]
fn a_payout_funds_the_next_market() {
    let row = two_markets("reuse", &[(1700, true)]).row();
    assert_eq!(money(&row), ["ledger", "+4.97", "2", "0.13"], "{row}");
}

/// AC2. The same, but A's result arrives after B has closed.
#[test]
fn a_late_payout_cannot_fund_an_earlier_decision() {
    let row = two_markets("late", &[(2150, true)]).row();
    assert_eq!(money(&row), ["ledger", "+0.10", "1", "0.00"], "{row}");
}

/// AC3.
#[test]
fn repeated_results_pay_once() {
    let once = two_markets("once", &[(1700, true)]);
    let twice = two_markets("twice", &[(1700, true), (1701, true)]);
    assert_eq!(once.table(), twice.table());
}

/// AC4. A is paid $10, then disputed. B was bought with that money and stands.
/// pnl = B = +4.875, open_cost = A's 9.90495, conflict_paid = 10, so
/// final cash = 9.91 + 4.875 - 9.90495 + 10 = 14.88005, which is also
/// 9.91 - 9.90495 + 10 - 5.125 + 10.
#[test]
fn a_dispute_after_payout_is_reported_not_reversed() {
    let s = two_markets("dispute", &[(1700, true), (1701, false), (1702, true)]);
    let row = s.row();
    assert_eq!(money(&row), ["ledger", "+4.88", "2", "0.13"], "{row}");
    for (name, value) in [("official", "1"), ("conflicting", "1"), ("open_cost", "9.90"), ("conflict_paid", "10.00")] {
        assert_eq!(named(&row, name), value, "{row}");
    }
    assert!(s.table().contains("1 window(s) with shares not settled"));
    let audit: Value = serde_json::from_str(&s.run("audit")).unwrap();
    for (name, value) in [("pnl", 4.875), ("open_cost", 9.90495), ("conflict_paid", 10.0), ("trimmed_shares", 0.0)] {
        assert!((audit[name].as_f64().unwrap() - value).abs() < 1e-9, "{name}: {}", audit[name]);
    }
}

/// AC5, taker. Orders take 3.5 s to arrive and the strategy is asked every
/// second. It must see the order on its way and not send another: one fill of
/// 10 at 0.50, so +4.875.
#[test]
fn a_slow_taker_order_is_not_sent_twice() {
    let poly = [market(1200, "0.50"), vec![resolution(1600, 1200, true)]].concat();
    let coinbase = (1200..1210).map(tick).collect();
    let config = json!({"strategy":"always_up", "latency_ms":3500, "max_shares":10});
    let row = Session::new("slow-taker", config, coinbase, poly).row();
    assert_eq!(money(&row), ["ledger", "+4.88", "1", "0.12"], "{row}");
}

/// AC5, maker: bids of 0.39 for 10 Up and 10 Down, 3.5 s latency.
///
/// The order decided at 1200 is live from 1203.5 until its cancel (sent at
/// 1201) arrives at 1204.5. Sellers come at 1204.2, 1205.2 and 1206.2. Only
/// the first may fill: 10 Up at 0.39, Up wins, +6.10.
///
/// Trimmed: Up asks again at 1201..1204 (40 shares, all refused), then holds
/// 10 and stops asking. Down is refused at 1201..1204 (40), is accepted at
/// 1205 once the first order is gone, and refused at 1206 (10). Total 90.
#[test]
fn slow_maker_orders_never_add_up_past_the_limit() {
    let mut poly = [market(1200, "0.50"), vec![resolution(1600, 1200, true)]].concat();
    poly.extend([seller(1_204_200), seller(1_205_200), seller(1_206_200)]);
    let coinbase = (1200..=1206).map(tick).collect();
    let config = json!({"strategy":"fair_value_maker", "latency_ms":3500, "max_shares":10});
    let row = Session::new("slow-maker", config, coinbase, poly).row();
    assert_eq!(money(&row), ["ledger", "+6.10", "1", "0.00"], "{row}");
    assert_eq!(named(&row, "trimmed_shares"), "90.00", "{row}");
}

/// AC6. Quotes of 6 with a limit of 10. At 1201 the replacement goes out while
/// the old bid can still fill, so it is trimmed to 4 (on each outcome, so 4
/// trimmed in all). A seller hits the old bid at 1201.05, before the cancel
/// arrives at 1201.1, and another hits the new one at 1201.5: 6 + 4 = 10 Up
/// at 0.39, so +6.10.
#[test]
fn a_replaced_maker_order_counts_until_its_cancel_arrives() {
    let mut poly = [market(1200, "0.50"), vec![resolution(1600, 1200, true)]].concat();
    poly.extend([seller(1_201_050), seller(1_201_500)]);
    let coinbase = vec![tick(1200), tick(1201)];
    let config = json!({"strategy":"fair_value_maker", "shares":6, "max_shares":10});
    let row = Session::new("replace", config, coinbase, poly).row();
    assert_eq!(money(&row), ["ledger", "+6.10", "2", "0.00"], "{row}");
    assert_eq!(named(&row, "trimmed_shares"), "4.00", "{row}");
}

//! Resting orders: first or last in line (P-05c), through the real binary.
//! Every input is synthetic.
//!
//! One market, 1200..1500, opening at 10000 under the "point" rule, so
//! P(Up) = 0.5. The only spot tick is at 1200.0, so the maker decides once. It
//! bids 1c above the best bid, live at 1200.1.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output};

/// A session and its config, in a folder removed when the test ends.
struct Session(PathBuf);

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> String {
    json!({"ts": ms * 1_000_000, "conn": conn, "kind": kind, "data": data}).to_string()
}

fn message(ms: u64, data: Value) -> String {
    line(ms, 20, "ws_in", json!(data.to_string()))
}

/// Someone sells `size` Up at `price`.
fn sell(ms: u64, price: &str, size: &str) -> String {
    message(ms, json!({"event_type":"last_trade_price", "asset_id":"U", "side":"SELL", "price":price, "size":size}))
}

impl Session {
    /// Up bids `best` for 50 shares when we decide; `later` follows.
    fn new(name: &str, config: Value, best: &str, later: Vec<String>) -> Session {
        let dir = std::env::temp_dir().join(format!("hft-queue-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut base = json!({"name":"queue", "strategy":"fair_value_maker", "model":"point", "shares":10});
        base.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), base.to_string()).unwrap();
        let book = |token: &str, bid: &str| json!({"event_type":"book", "asset_id":token,
            "bids":[{"price":bid,"size":"50"}], "asks":[{"price":"0.50","size":"100"}]});
        let tick = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
        std::fs::write(dir.join("coinbase.log"), line(1_200_000, 10, "ws_in", json!(tick.to_string())) + "\n").unwrap();
        let mut poly = vec![
            line(1_199_000, 21, "market", json!({"start":1200, "end":1500, "up_token":"U", "down_token":"D"})),
            message(1_199_000, json!([book("U", best), book("D", "0.38")])),
        ];
        poly.extend(later);
        poly.push(line(1_600_000, 21, "resolution", json!({"start":1200, "up_won":true})));
        std::fs::write(dir.join("polymarket.log"), poly.join("\n") + "\n").unwrap();
        Session(dir)
    }

    fn output(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hft"))
            .arg("lab")
            .args(args)
            .arg(&self.0)
            .arg(self.0.join("config.json"))
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let out = self.output(args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// (time in ms, shares and price) of each maker fill.
    fn fills(&self) -> Vec<(u64, String)> {
        let out = self.text(&["backtest", "-v"]);
        assert_eq!(out, self.text(&["backtest", "-v"]), "replays differ");
        out.lines()
            .filter_map(|l| l.split_once(" MAKER  Up "))
            .map(|(ts, what)| (ts.parse::<u64>().unwrap() / 1_000_000, what.to_string()))
            .collect()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn filled(ms: u64) -> Vec<(u64, String)> {
    vec![(ms, "10 @ 0.400".to_string())]
}

/// 50 bid at 40c when our bid for 10 arrives there; 30 are sold, then 30 more.
fn joining(name: &str, config: Value) -> Session {
    let arrive = message(1_200_050, json!({"event_type":"price_change", "price_changes":[
        {"asset_id":"U", "side":"BUY", "price":"0.40", "size":"50"}]}));
    Session::new(name, config, "0.39", vec![arrive, sell(1_200_300, "0.40", "30"), sell(1_200_500, "0.40", "30")])
}

/// Our bid at 40c is 1c above 50 bid at 39c; 30 are sold, then 30 more.
fn improving(name: &str, config: Value) -> Session {
    Session::new(name, config, "0.39", vec![sell(1_200_300, "0.40", "30"), sell(1_200_500, "0.40", "30")])
}

#[test]
fn joining_a_bid_front_fills_at_the_first_sale() {
    assert_eq!(joining("join-front", json!({})).fills(), filled(1_200_300));
}

/// AC1: 30 of the 50 ahead go first, then the other 20, then our 10.
#[test]
fn joining_a_bid_back_waits_for_those_ahead() {
    assert_eq!(joining("join-back", json!({"maker_queue":"back"})).fills(), filled(1_200_500));
}

#[test]
fn a_better_price_front_fills_at_the_first_sale() {
    assert_eq!(improving("better-front", json!({})).fills(), filled(1_200_300));
}

/// AC2: the 50 at the best bid are assumed to match our price.
#[test]
fn a_better_price_back_still_waits_for_the_best_bid() {
    assert_eq!(improving("better-back", json!({"maker_queue":"back"})).fills(), filled(1_200_500));
}

/// PR-10: 0.29 reaches us (past the 50 ahead, when last in line), by a sale or
/// a crossing offer; later sales fill the other 9.71 and no more.
#[test]
fn a_fractional_partial_fill_leaves_no_remainder() {
    let offer = |ms, size: &str| message(ms, json!({"event_type":"price_change", "price_changes":[
        {"asset_id":"U", "side":"SELL", "price":"0.40", "size":size}]}));
    for (queue, size) in [("front", "0.29"), ("back", "50.29")] {
        for (how, first) in [("sale", sell(1_200_300, "0.40", size)), ("offer", offer(1_200_300, size))] {
            let later = vec![first, sell(1_200_500, "0.40", "10"), sell(1_200_700, "0.40", "10")];
            let s = Session::new(&format!("fraction-{queue}-{how}"), json!({"maker_queue":queue}), "0.39", later);
            assert_eq!(s.fills(), [(1_200_300, "0.29 @ 0.400".to_string()), (1_200_500, "9.71 @ 0.400".to_string())],
                       "{queue} {how}");
            // 10 shares at 40c, Up won.
            let out = s.text(&["backtest"]);
            let row: Vec<_> = out.lines().find(|l| l.starts_with("queue ")).unwrap().split_whitespace().collect();
            assert_eq!(row[1..3], ["+6.00", "2"], "{queue} {how}: {out}");
        }
    }
}

/// The result row and audit say which case was used; only "front" adds a note.
#[test]
fn every_result_is_labelled() {
    for (name, config, case) in [
        ("label-default", json!({}), "front"),
        ("label-back", json!({"maker_queue":"back"}), "back"),
        ("label-taker", json!({"strategy":"always_up"}), "front"),
    ] {
        let maker = config["strategy"].is_null();
        let s = improving(name, config);
        let out = s.text(&["backtest"]);
        let row = out.lines().find(|l| l.starts_with("queue ")).unwrap();
        assert!(row.ends_with(&format!(" maker_queue={case}")), "{row}");
        let notes: Vec<_> = out.lines().filter(|l| l.contains("first place in line")).collect();
        assert_eq!(notes.len(), usize::from(maker && case == "front"), "{out}");
        assert!(notes.iter().all(|n| n.contains("maker_queue")), "{out}");
        // Away from the table: a blank line and the footer come between.
        assert!(!out.contains(&format!("{row}\nmaker")), "{out}");
        let audit: Value = serde_json::from_str(&s.text(&["audit"])).unwrap();
        assert_eq!(audit["maker_queue"], case);
        assert_eq!(audit["config"]["maker_queue"], case);
    }
}

#[test]
fn an_unknown_queue_is_refused_when_loading() {
    let out = improving("bad", json!({"maker_queue":"middle"})).output(&["backtest"]);
    assert!(!out.status.success() && out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("config.json") && err.contains("maker_queue must be"), "{err}");
}

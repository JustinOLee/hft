//! What a data gap takes off the simulated book (P-05d), through the real
//! binary. Every input is synthetic.
//!
//! One market, 1200..1500, opening at 10000 under the "point" rule, so
//! P(Up) = 0.5. Up bids 0.39 (50 shares) and Down bids 0.56, both offered
//! higher, so the maker quotes only Up: 10 shares at 0.40, decided at 1200.0
//! and live from 1200.1.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

/// A session and its config, in a folder removed when the test ends.
struct Session(PathBuf);

const MS: u64 = 1_000_000;
/// The decision's post reaches the book.
const LIVE: u64 = 1_200_100 * MS;

fn line(ns: u64, conn: u64, kind: &str, data: Value) -> (u64, String) {
    (ns, json!({"ts": ns, "conn": conn, "kind": kind, "data": data}).to_string())
}

fn message(ms: u64, data: Value) -> (u64, String) {
    line(ms * MS, 20, "ws_in", json!(data.to_string()))
}

fn tick(ms: u64) -> (u64, String) {
    let data = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
    line(ms * MS, 10, "ws_in", json!(data.to_string()))
}

fn book(token: &str, bid: &str, ask: &str) -> Value {
    json!({"event_type":"book", "asset_id":token,
        "bids":[{"price":bid,"size":"50"}], "asks":[{"price":ask,"size":"100"}]})
}

fn books(ms: u64) -> (u64, String) {
    message(ms, json!([book("U", "0.39", "0.50"), book("D", "0.56", "0.60")]))
}

/// Someone sells `size` Up at 0.40.
fn sale(ms: u64, size: &str) -> (u64, String) {
    message(ms, json!({"event_type":"last_trade_price", "asset_id":"U", "side":"SELL", "price":"0.40", "size":size}))
}

/// A new total size offered on one book.
fn offer(ms: u64, token: &str, price: &str, size: &str) -> (u64, String) {
    message(ms, json!({"event_type":"price_change", "price_changes":[
        {"asset_id":token, "side":"SELL", "price":price, "size":size}]}))
}

fn close(ns: u64) -> (u64, String) {
    line(ns, 20, "ws_close", json!("synthetic"))
}

fn pong_at(ns: u64) -> (u64, String) {
    line(ns, 20, "ws_in", json!("PONG"))
}

/// The counters of one run. The row and the audit must agree on them.
#[derive(Debug, PartialEq)]
struct Out {
    /// taker_pending, maker_pending, maker_live, maker_live_hundredths
    drops: [u64; 4],
    dropped: u64,
    late: u64,
    /// pnl, fills and fees, as the row prints them.
    money: [String; 3],
    cash: [f64; 2],
    row: String,
}

impl Session {
    /// The market, its books, `later`, and an "Up won" result at 1600.
    /// `coinbase` and `later` may be in any order; each record goes to its
    /// feed's file.
    fn new(name: &str, config: Value, coinbase: Vec<(u64, String)>, later: Vec<(u64, String)>) -> Session {
        let dir = std::env::temp_dir().join(format!("hft-gap-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut base = json!({"name":"gap", "strategy":"fair_value_maker", "model":"point", "shares":10,
                              "max_shares":10});
        base.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), base.to_string()).unwrap();
        let mut poly = vec![
            line(1_199_000 * MS, 21, "market", json!({"start":1200, "end":1500, "up_token":"U", "down_token":"D"})),
            books(1_199_000),
            line(1_600_000 * MS, 21, "resolution", json!({"start":1200, "up_won":true})),
        ];
        poly.extend(later);
        let conn = |l: &(u64, String)| serde_json::from_str::<Value>(&l.1).unwrap()["conn"].as_u64().unwrap();
        let (spot, poly): (Vec<_>, Vec<_>) = poly.into_iter().partition(|l| conn(l) == 10);
        let (kraken, poly): (Vec<_>, Vec<_>) = poly.into_iter().partition(|l| conn(l) == 11);
        let coinbase = [coinbase, spot].concat();
        for (file, mut lines) in [("coinbase.log", coinbase), ("kraken.log", kraken), ("polymarket.log", poly)] {
            if lines.is_empty() { continue; }
            // Stable, so records of one instant keep the order given.
            lines.sort_by_key(|l| l.0);
            let text: String = lines.into_iter().map(|l| l.1 + "\n").collect();
            std::fs::write(dir.join(file), text).unwrap();
        }
        Session(dir)
    }

    fn run(&self) -> Out {
        run(self.0.to_str().unwrap(), self.0.join("config.json").to_str().unwrap(), "gap")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn lab(mode: &str, dir: &str, config: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_hft"))
        .args(["lab", mode, dir, config])
        .env_remove("LAB_FIRST_WINDOW")
        .env_remove("LAB_LAST_WINDOW")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// Backtest twice and audit: the same counters every time, and they reconcile.
fn run(dir: &str, config: &str, name: &str) -> Out {
    let text = lab("backtest", dir, config);
    assert_eq!(text, lab("backtest", dir, config), "replays differ");
    let audit: Value = serde_json::from_str(&lab("audit", dir, config)).unwrap();
    let row = text.lines().find(|l| l.split_whitespace().next() == Some(name)).unwrap().to_string();
    let named = |key: &str| {
        row.split([' ', '(', ')', ','])
            .find_map(|f| f.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key} in {row}"))
            .to_string()
    };
    let exclusions = &audit["exclusions"];
    let order_drops = &exclusions["order_drops"];
    assert_eq!(order_drops.as_object().map(|o| o.len()), Some(4), "{exclusions}");
    let drops = ["taker_pending", "maker_pending", "maker_live", "maker_live_hundredths"]
        .map(|k| order_drops[k].as_u64().unwrap_or_else(|| panic!("no {k} in {exclusions}")));
    let dropped = exclusions["dropped_orders"].as_u64().unwrap();
    assert_eq!(drops[0] + drops[1] + drops[2], dropped, "{exclusions}");
    assert_eq!(named("dropped_orders"), dropped.to_string());
    assert_eq!(named("dropped_live_bids"), drops[2].to_string());
    assert_eq!(named("dropped_live_shares"), format!("{}.{:02}", drops[3] / 100, drops[3] % 100));
    // New keys sit just before the queue label, which stays last.
    let tail: Vec<_> = row.split_whitespace().rev().take(3).map(|f| f.split('=').next().unwrap()).collect();
    assert_eq!(tail, ["maker_queue", "dropped_live_shares", "dropped_live_bids"], "{row}");
    let fields: Vec<_> = row.split_whitespace().collect();
    Out { drops, dropped, late: audit["late_orders"].as_u64().unwrap(),
          money: [fields[1], fields[2], fields[3]].map(String::from),
          cash: ["pnl", "open_cost"].map(|k| audit[k].as_f64().unwrap()), row }
}

fn one_tick() -> Vec<(u64, String)> {
    vec![tick(1_200_000)]
}

/// The tick at 1201.0 decides again. With 10 of 10 shares held or on order the
/// replacement is trimmed away, leaving only a cancel due at 1201.1.
fn two_ticks() -> Vec<(u64, String)> {
    vec![tick(1_200_000), tick(1_201_000)]
}

/// AC1: 10 - 0.29 = 9.71 shares, 971 hundredths. Last in line, the 50 shares
/// ahead of us are sold first.
#[test]
fn a_partly_filled_live_bid_leaves_its_remainder_exposed() {
    for (queue, size) in [("front", "0.29"), ("back", "50.29")] {
        let out = Session::new(&format!("ac1-{queue}"), json!({"maker_queue":queue}), one_tick(),
                               vec![sale(1_200_300, size), close(1_200_500 * MS)]).run();
        assert_eq!((out.drops, out.dropped), ([0, 0, 1, 971], 1), "{queue} {out:?}");
        // Only 0.29 filled: 0.29 * (1 - 0.40) = 0.174.
        assert_eq!(out.money, ["+0.17", "1", "0.00"], "{queue} {out:?}");
        assert!(out.row.contains(" dropped_live_bids=1 dropped_live_shares=9.71 maker_queue="), "{out:?}");
    }
}

/// A post that loses the tie with its own arrival was never live.
#[test]
fn a_post_lost_on_arrival_is_not_live_exposure() {
    for (name, at, expected) in
        [("before", LIVE - 1, [0, 1, 0, 0]), ("tie", LIVE, [0, 1, 0, 0]), ("after", LIVE + 1, [0, 0, 1, 1000])]
    {
        let out = Session::new(&format!("post-{name}"), json!({}), one_tick(), vec![close(at)]).run();
        assert_eq!(out.drops, expected, "{name} {out:?}");
        // Recorded behind a PONG of the same instant.
        let later = vec![pong_at(at), close(at)];
        let out = Session::new(&format!("post-{name}-pong"), json!({}), one_tick(), later).run();
        assert_eq!(out.drops, expected, "{name} behind a pong {out:?}");
    }
}

/// AC3: the cancel arrives at 1201.1.
#[test]
fn a_bid_pending_cancel_is_exposed_until_the_cancel_arrives() {
    const CANCEL: u64 = 1_201_100 * MS;
    for (name, at, expected) in
        [("before", CANCEL - 1, [0, 0, 1, 971]), ("at", CANCEL, [0, 0, 1, 971]), ("after", CANCEL + 1, [0; 4])]
    {
        for tied in [false, true] {
            let mut later = vec![sale(1_200_300, "0.29"), close(at), close(at + 1_000 * MS)];
            if tied {
                later.insert(1, pong_at(at));
            }
            let out = Session::new(&format!("ac3-{name}-{tied}"), json!({}), two_ticks(), later).run();
            assert_eq!(out.drops, expected, "{name} {tied} {out:?}");
        }
    }
    let later = vec![sale(1_200_300, "10"), close(CANCEL - 1)];
    let out = Session::new("ac3-filled", json!({}), two_ticks(), later).run();
    assert_eq!((out.drops, out.money[0].as_str()), ([0; 4], "+6.00"), "{out:?}");
}

/// AC4: each way of losing a live bid with 9.71 left, on its own.
#[test]
fn each_loss_counts_the_bid_once() {
    let feed = |conn, kind: &str| line(1_200_500 * MS, conn, kind, json!("synthetic"));
    for (name, losses) in [
        // Spot from 1200.0 is fresh up to 1205.0.
        ("stale", vec![pong_at(1_206_000 * MS), pong_at(1_207_000 * MS), close(1_208_000 * MS)]),
        // Bid meets ask at 0.39: a locked book, so nothing may trade on it.
        ("locked", vec![offer(1_200_500, "U", "0.39", "5"), close(1_200_700 * MS)]),
        // The other outcome's book takes this window's orders with it.
        ("other-outcome", vec![offer(1_200_500, "D", "0.50", "5"), close(1_200_700 * MS)]),
        ("repeated", vec![close(1_200_500 * MS), close(1_200_500 * MS), close(1_200_600 * MS)]),
        ("reset", vec![close(1_200_500 * MS), books(1_200_600), close(1_200_700 * MS), books(1_200_800)]),
        ("spot-close", vec![feed(10, "ws_close")]),
        ("spot-error", vec![feed(10, "feed_error")]),
        ("unknown-error", vec![feed(0, "feed_error")]),
        ("reconnect", vec![feed(20, "ws_open")]),
    ] {
        let later = [vec![sale(1_200_300, "0.29")], losses].concat();
        let out = Session::new(&format!("ac4-{name}"), json!({}), one_tick(), later).run();
        assert_eq!((out.drops, out.money[1].as_str()), ([0, 0, 1, 971], "1"), "{name} {out:?}");
    }
}

/// Totals add up over removals. The bid of 10 loses 9.71; after recovery a
/// second bid for the 9.71 not held is lost too.
#[test]
fn a_requote_after_recovery_is_counted_again() {
    let later = vec![sale(1_200_300, "0.29"), close(1_200_500 * MS), books(1_200_600), close(1_201_500 * MS)];
    let out = Session::new("requote", json!({}), two_ticks(), later).run();
    assert_eq!((out.drops, out.dropped), ([0, 0, 2, 1942], 2), "{out:?}");
    assert!(out.row.contains(" dropped_live_bids=2 dropped_live_shares=19.42 "), "{out:?}");
}

/// AC4: losses elsewhere leave the bid in place, so the later sale fills it.
#[test]
fn an_unrelated_feed_or_market_leaves_the_bid_alone() {
    let later = vec![
        line(1_200_200 * MS, 11, "ws_close", json!("synthetic")),
        line(1_200_300 * MS, 21, "feed_error", json!("synthetic")),
        line(1_200_400 * MS, 21, "market", json!({"start":1500, "end":1800, "up_token":"X", "down_token":"Y"})),
        message(1_200_500, book("X", "0.40", "0.40")),
        sale(1_200_600, "10"),
    ];
    let out = Session::new("unrelated", json!({}), one_tick(), later).run();
    assert_eq!((out.drops, out.money[0].as_str()), ([0; 4], "+6.00"), "{out:?}");
    assert!(out.row.contains("crossed_books=1"), "{out:?}");
}

/// A valid offer at our price trades with us: 5 fill, and the 5 left are what
/// the later disconnect exposes. It is not an invalid book.
#[test]
fn a_crossing_offer_fills_before_a_gap_takes_the_rest() {
    let later = vec![offer(1_200_300, "U", "0.40", "5"), close(1_200_500 * MS)];
    let out = Session::new("offer", json!({}), one_tick(), later).run();
    assert_eq!((out.drops, out.money[1].as_str()), ([0, 0, 1, 500], "1"), "{out:?}");
    assert!(out.row.contains("crossed_books=0"), "{out:?}");
}

/// AC5: an order that ends any other way is not a drop.
#[test]
fn other_endings_invent_no_exposure() {
    // The market ends with the bid resting and spot still fresh.
    let config = json!({"max_spot_age_ms":1_000_000});
    let later = vec![pong_at(1_500_000 * MS), close(1_550_000 * MS)];
    let out = Session::new("quiet-close", config, one_tick(), later).run();
    assert_eq!((out.drops, out.late), ([0; 4], 0), "{out:?}");

    let out = Session::new("canceled", json!({}), two_ticks(), vec![close(1_202_000 * MS)]).run();
    assert_eq!((out.drops, out.late), ([0; 4], 0), "{out:?}");

    // 0.40 is offered before the post arrives: post-only rejects it.
    let later = vec![offer(1_200_050, "U", "0.40", "5"), close(1_200_500 * MS)];
    let out = Session::new("rejected", json!({}), one_tick(), later).run();
    assert_eq!((out.drops, out.late, out.money[1].as_str()), ([0; 4], 0, "0"), "{out:?}");

    // The data ends before the taker arrives: the result is moved up to 1200.0.
    let config = json!({"strategy":"always_up", "latency_ms":1_000_000});
    let s = Session::new("eof", config, one_tick(), vec![]);
    let poly = std::fs::read_to_string(s.0.join("polymarket.log")).unwrap();
    std::fs::write(s.0.join("polymarket.log"), poly.replace("1600000000000", "1200000000000")).unwrap();
    let out = s.run();
    assert_eq!((out.drops, out.late), ([0; 4], 1), "{out:?}");
}

/// This records existing behaviour, not a desired rule. A spot feed lost at
/// exactly the market's end: recorded first, the close wins; recorded behind
/// another event of that instant, the order counts as dropped.
#[test]
fn a_spot_boundary_at_the_close_depends_on_recorded_order() {
    const END: u64 = 1_500_000 * MS;
    let loss = || line(END, 10, "ws_close", json!("synthetic"));
    let timer = || line(END, 10, "timer", Value::Null);
    let maker = json!({"max_spot_age_ms":1_000_000});
    // Still on the way when the market ends.
    let taker = json!({"max_spot_age_ms":1_000_000, "strategy":"always_up", "latency_ms":400_000});
    for (name, config, first, behind) in [
        ("maker", maker, ([0; 4], 0), ([0, 0, 1, 1000], 0)),
        ("taker", taker, ([0; 4], 1), ([1, 0, 0, 0], 0)),
    ] {
        let run = |order: &str, tied: [(u64, String); 2]| {
            let coinbase = [one_tick(), tied.to_vec()].concat();
            Session::new(&format!("end-{name}-{order}"), config.clone(), coinbase, vec![]).run()
        };
        let (a, b) = (run("first", [loss(), timer()]), run("behind", [timer(), loss()]));
        assert_eq!((a.drops, a.late), first, "{name} {a:?}");
        assert_eq!((b.drops, b.late), behind, "{name} {b:?}");
        assert_eq!((a.money, a.cash), (b.money, b.cash), "{name}");
    }
}

/// AC6: the legacy demo loses one taker on its way, and no resting bid.
#[test]
fn the_demo_drops_a_pending_taker_and_no_live_bid() {
    let out = run("lab/demo", "lab/demo/config.json", "synthetic");
    assert_eq!((out.drops, out.dropped, out.late), ([1, 0, 0, 0], 1, 0), "{out:?}");
    assert_eq!(out.money, ["+4.88", "1", "0.12"], "{out:?}");
    assert!(out.row.ends_with(" dropped_live_bids=0 dropped_live_shares=0.00 maker_queue=front"), "{out:?}");
}

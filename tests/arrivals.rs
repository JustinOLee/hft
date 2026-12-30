//! Simulated orders arrive at their own time (P-05b), through the real binary.
//! Every input is synthetic.
//!
//! One market, 1000..1300, opening at 10000 under the "point" rule. Up and Down
//! each offer 100 shares. The only spot tick is at 1000.5, when "always_up"
//! sends an order for 10 Up. Taker fee 0.05, so at 50c it costs
//! 10 * 0.50 + 0.05 * 10 * 0.5 * 0.5 = 5.125, and pays 10 if Up wins: +4.875.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const NS: u64 = 1_000_000_000;

/// A session and its config, in a folder removed when the test ends.
struct Session(PathBuf);

/// What a run produced: the time and text of each fill, and the result row.
#[derive(Debug, PartialEq)]
struct Run {
    fills: Vec<String>,
    row: String,
}

impl Session {
    fn new(name: &str, config: Value, coinbase: Vec<(u64, String)>, polymarket: Vec<(u64, String)>) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-arrivals-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut base = json!({"name":"arrivals", "strategy":"always_up", "model":"point",
                              "shares":10, "fee_rate":0.05});
        base.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), base.to_string()).unwrap();
        for (file, mut lines) in [("coinbase.log", coinbase), ("polymarket.log", polymarket)] {
            lines.sort_by_key(|l| l.0);
            let text: String = lines.into_iter().map(|l| l.1 + "\n").collect();
            std::fs::write(dir.join(file), text).unwrap();
        }
        Session(dir)
    }

    fn output(&self, args: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_hft"))
            .arg("lab")
            .args(args)
            .arg(&self.0)
            .arg(self.0.join("config.json"))
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    fn run(&self) -> Run {
        let out = self.output(&["backtest", "-v"]);
        assert_eq!(out, self.output(&["backtest", "-v"]), "replays differ"); // AC11
        Run {
            fills: out.lines().filter(|l| l.contains(" FILL ") || l.contains(" MAKER ")).map(String::from).collect(),
            row: out.lines().find(|l| l.starts_with("arrivals ")).unwrap().to_string(),
        }
    }

    fn audit(&self) -> Value {
        serde_json::from_str(&self.output(&["audit"])).unwrap()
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
    row.split([' ', '(', ')', ','])
        .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no {name} in {row}"))
}

/// The start of the line for a fill of 10 Up at `avg` that arrived at `ms`.
fn fill_at(ms: u64, avg: &str) -> String {
    format!("{} FILL   Up 10 @ {avg}", ms * (NS / 1000))
}

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> (u64, String) {
    (ms, json!({"ts": ms * (NS / 1000), "conn": conn, "kind": kind, "data": data}).to_string())
}

fn tick(ms: u64) -> (u64, String) {
    let data = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
    line(ms, 10, "ws_in", json!(data.to_string()))
}

fn book(token: &str, ask: &str) -> Value {
    json!({"event_type":"book", "asset_id":token,
        "bids":[{"price":"0.38","size":"100"}], "asks":[{"price":ask,"size":"100"}]})
}

/// The market and both books (offered at `ask`), then `later` records.
fn market(ask: &str, later: Vec<(u64, String)>) -> Vec<(u64, String)> {
    let books = json!([book("U", ask), book("D", ask)]);
    let mut lines = vec![
        line(999_000, 21, "market", json!({"start":1000, "end":1300, "up_token":"U", "down_token":"D"})),
        line(999_500, 20, "ws_in", json!(books.to_string())),
    ];
    lines.extend(later);
    lines
}

fn pong(ms: u64) -> (u64, String) {
    line(ms, 20, "ws_in", json!("PONG"))
}

fn disconnect(ms: u64) -> (u64, String) {
    line(ms, 20, "ws_close", json!("synthetic"))
}

fn up_wins() -> (u64, String) {
    line(1_600_000, 21, "resolution", json!({"start":1000, "up_won":true}))
}

fn assert_filled(run: &Run, ms: u64) {
    assert_eq!(run.fills.len(), 1, "{run:?}");
    assert!(run.fills[0].starts_with(&fill_at(ms, "0.500")), "{run:?}");
    assert_eq!(money(&run.row), ["arrivals", "+4.88", "1", "0.12"], "{run:?}");
}

fn assert_no_fill(run: &Run, dropped: &str, late: &str) {
    assert!(run.fills.is_empty(), "{run:?}");
    assert_eq!(money(&run.row), ["arrivals", "+0.00", "0", "0.00"], "{run:?}");
    assert_eq!((named(&run.row, "dropped_orders"), named(&run.row, "late_orders")), (dropped, late), "{run:?}");
}

/// AC1. Due at 1000.6; the feed drops at 1003.
#[test]
fn an_order_arrives_before_a_later_disconnect() {
    let poly = market("0.50", vec![disconnect(1_003_000), up_wins()]);
    let run = Session::new("ac1", json!({}), vec![tick(1_000_500)], poly).run();
    assert_filled(&run, 1_000_600);
    assert_eq!(named(&run.row, "dropped_orders"), "0", "{run:?}");
}

/// AC2: at the same instant the disconnect wins.
#[test]
fn a_disconnect_at_the_arrival_time_drops_the_order() {
    let poly = market("0.50", vec![disconnect(1_000_600), up_wins()]);
    let run = Session::new("ac2", json!({}), vec![tick(1_000_500)], poly).run();
    assert_no_fill(&run, "1", "0");
}

/// AC3: the next event is after the market's end (1300).
#[test]
fn the_market_end_is_compared_with_the_arrival_time() {
    let run = |name, latency_ms: u64| {
        // Spot stays fresh however long the order takes.
        let config = json!({"latency_ms":latency_ms, "max_spot_age_ms":1_000_000});
        let poly = market("0.50", vec![up_wins()]);
        Session::new(name, config, vec![tick(1_000_500)], poly).run()
    };
    assert_filled(&run("ac3-before", 299_499), 1_299_999);
    assert_no_fill(&run("ac3-at", 299_500), "0", "1");
    assert_no_fill(&run("ac3-after", 299_501), "0", "1");
}

/// AC4: spot from 1000.5 is fresh up to and including 1005.5.
#[test]
fn spot_age_is_measured_at_the_arrival_time() {
    let poly = market("0.50", vec![pong(1_010_000), up_wins()]);
    let run = Session::new("ac4-fresh", json!({"latency_ms":5000}), vec![tick(1_000_500)], poly).run();
    assert_filled(&run, 1_005_500);
    // Due at 1005.501, stale; the next event is a fresh tick.
    let ticks = vec![tick(1_000_500), tick(1_008_000)];
    let poly = market("0.50", vec![up_wins()]);
    let run = Session::new("ac4-stale", json!({"latency_ms":5001}), ticks, poly).run();
    // The fresh tick's own order, due 1013.001, is stale by then too.
    assert_no_fill(&run, "2", "0");
}

/// AC5: due at 1003.5, and the feed drops at 1009. However the gap is cut up,
/// the order fills once, at 1003.5.
#[test]
fn extra_harmless_events_change_nothing_but_evaluation_counts() {
    let outcome = |name: &str, extra: Vec<(u64, String)>| {
        let poly = market("0.50", [vec![disconnect(1_009_000), up_wins()], extra].concat());
        let run = Session::new(name, json!({"latency_ms":3000}), vec![tick(1_000_500)], poly).run();
        assert_filled(&run, 1_003_500);
        let counters = ["ignored_deltas", "dropped_orders", "late_orders", "crossed_books", "trimmed_shares",
                        "depth_blocked"]
            .map(|c| named(&run.row, c).to_string());
        (run.fills, money(&run.row).join(" "), counters)
    };
    let timer = |ms| line(ms, 21, "timer", Value::Null);
    let quiet = outcome("ac5-quiet", vec![]);
    for (i, extra) in [
        vec![pong(1_002_000)],
        vec![pong(1_003_500)],
        vec![timer(1_004_000)],
        vec![pong(1_007_000)], // spot is stale by now
        (1..60).map(|n| pong(1_000_500 + n * 130)).chain([timer(1_003_499), timer(1_005_501)]).collect(),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(outcome(&format!("ac5-{i}"), extra), quiet, "split {i}");
    }
}

/// AC8: the data ends before the order arrives.
#[test]
fn an_order_still_on_the_way_at_the_end_is_late_not_filled() {
    let s = Session::new("ac8", json!({}), vec![tick(1_000_500)], market("0.50", vec![]));
    assert_no_fill(&s.run(), "0", "1");
    let audit = s.audit();
    assert_eq!(audit["late_orders"], 1);
    assert_eq!((audit["pnl"].as_f64(), audit["open_cost"].as_f64()), (Some(0.0), Some(0.0)));
}

/// AC9: both offers are 40c, so "fair_value_taker" (fair 0.5, edge 0.05) sends
/// an order for each, with a 45c limit. Down's offer moves to 70c before they
/// arrive. Up alone fills: 10 - 4 - 0.05 * 10 * 0.4 * 0.6 = +5.88.
#[test]
fn only_the_fillable_leg_fills() {
    let change = json!({"event_type":"price_change", "price_changes":[
        {"asset_id":"D", "side":"SELL", "price":"0.40", "size":"0"},
        {"asset_id":"D", "side":"SELL", "price":"0.70", "size":"100"}]});
    let moved = line(1_000_550, 20, "ws_in", json!(change.to_string()));
    let config = json!({"strategy":"fair_value_taker", "edge":0.05, "max_shares":10});
    let s = Session::new("ac9", config.clone(), vec![tick(1_000_500)], market("0.40", vec![moved.clone(), up_wins()]));
    let run = s.run();
    assert_eq!(run.fills.len(), 1, "{run:?}");
    assert!(run.fills[0].starts_with(&fill_at(1_000_600, "0.400")), "{run:?}");
    assert_eq!(money(&run.row), ["arrivals", "+5.88", "1", "0.12"], "{run:?}");
    // With no result, the one position's cost is all that is open: $4.12.
    let s = Session::new("ac9-open", config, vec![tick(1_000_500)], market("0.40", vec![moved, pong(1_001_000)]));
    let audit = s.audit();
    assert!((audit["open_cost"].as_f64().unwrap() - 4.12).abs() < 1e-9, "{audit}");
    assert_eq!(audit["unknown_results"], 1);
}

// Ties (PR #10 review): a connection lost at the instant an order arrives
// beats it, whatever else was recorded first at that instant.

fn timer(ms: u64) -> (u64, String) {
    line(ms, 21, "timer", Value::Null)
}

fn new_books(ms: u64, ask: &str) -> (u64, String) {
    line(ms, 20, "ws_in", json!(json!([book("U", ask), book("D", ask)]).to_string()))
}

/// Someone sells 10 Up.
fn sale(ms: u64, price: &str) -> (u64, String) {
    let trade = json!({"event_type":"last_trade_price", "asset_id":"U", "side":"SELL", "price":price, "size":"10"});
    line(ms, 20, "ws_in", json!(trade.to_string()))
}

/// The reported case: an order sent at 1200.0 filled for +4.88 at 1200.1 when
/// a PONG was recorded at 1200.1 before the close.
#[test]
fn nothing_recorded_first_lets_an_order_beat_a_disconnect_at_its_arrival() {
    let at = 1_200_100;
    let run = |name: &str, tied: Vec<(u64, String)>| {
        // The tick at 1000 sets the opening price. Its own order is lost at 1000.05.
        let poly = [vec![disconnect(1_000_050), new_books(1_100_000, "0.50")], tied, vec![up_wins()]].concat();
        let s = Session::new(name, json!({}), vec![tick(1_000_000), tick(1_200_000)], market("0.50", poly));
        let (run, audit) = (s.run(), s.audit());
        assert_eq!(format!("{:+.2}", audit["pnl"].as_f64().unwrap()), money(&run.row)[1], "{audit}");
        assert_eq!(audit["exclusions"]["dropped_orders"].to_string(), named(&run.row, "dropped_orders"), "{audit}");
        run
    };
    let error = |conn| line(at, conn, "feed_error", json!("synthetic"));
    for (i, tied) in [
        vec![disconnect(at)],
        vec![pong(at), disconnect(at)],
        vec![pong(at), pong(at), timer(at), disconnect(at)],
        vec![timer(at), disconnect(at), pong(at)],
        vec![pong(at), error(20)],
        vec![pong(at), error(0)],
        vec![new_books(at, "0.40"), sale(at, "0.40"), disconnect(at)],
        vec![pong(at), disconnect(at), line(at, 20, "ws_open", json!(101)), new_books(at, "0.40")],
    ]
    .into_iter()
    .enumerate()
    {
        assert_no_fill(&run(&format!("tie-{i}"), tied), "2", "0");
    }
    assert_filled(&run("tie-none", vec![pong(at)]), at);
    // Only a real boundary counts, not an unknown kind with a similar name.
    let unknown = line(at, 20, "boundary_ahead", Value::Null);
    assert_filled(&run("tie-unknown", vec![pong(at), unknown]), at);
    // A disconnect one millisecond later is too late to stop it.
    assert_filled(&run("tie-later", vec![pong(at), disconnect(at + 1)]), at);
}

/// Files are read in name order: coinbase, kraken, polymarket. Two configs
/// share one replay, and each loses its order only with a feed it uses. Both
/// have a price from 1000.1, and send their order at 1001 when the books return.
#[test]
fn ties_across_feeds_drop_only_orders_that_need_the_lost_feed() {
    let at = 1_001_100;
    let close = |conn| line(at, conn, "ws_close", json!("synthetic"));
    let run = |name: &str, coinbase: Vec<(u64, String)>, kraken: Vec<(u64, String)>, poly: Vec<(u64, String)>| {
        let before = vec![disconnect(999_900), new_books(1_001_000, "0.50")];
        let s = Session::new(name, json!({}), [vec![tick(1_000_100)], coinbase].concat(),
                             market("0.50", [before, poly, vec![up_wins()]].concat()));
        let data = json!({"channel":"ticker", "data":[{"bid":9999, "ask":10001}]});
        let first = line(1_000_100, 11, "ws_in", json!(data.to_string()));
        let text: String = [vec![first], kraken].concat().into_iter().map(|l| l.1 + "\n").collect();
        std::fs::write(s.0.join("kraken.log"), text).unwrap();
        let config = |spot: &str| {
            let path = s.0.join(format!("{spot}.json"));
            let config = json!({"name":spot, "strategy":"always_up", "model":"point", "shares":10,
                                "fee_rate":0.05, "spot_source":spot});
            std::fs::write(&path, config.to_string()).unwrap();
            path
        };
        let output = Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", "backtest"])
            .arg(&s.0)
            .args([config("coinbase"), config("kraken")])
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let out = String::from_utf8(output.stdout).unwrap();
        ["coinbase ", "kraken "].map(|c| {
            let row = out.lines().find(|l| l.starts_with(c)).unwrap();
            format!("{} dropped {}", money(row)[1], named(row, "dropped_orders"))
        })
    };
    let (filled, dropped) = ("+4.88 dropped 0", "+0.00 dropped 1");
    assert_eq!(run("feeds-poly", vec![tick(at)], vec![], vec![disconnect(at)]), [dropped, dropped]);
    assert_eq!(run("feeds-kraken", vec![tick(at)], vec![close(11)], vec![]), [filled, dropped]);
    assert_eq!(run("feeds-coinbase", vec![tick(at), close(10)], vec![], vec![]), [dropped, filled]);
    // An unrelated feed's boundary coming first does not hide the one that matters.
    assert_eq!(run("feeds-both", vec![close(10)], vec![close(11)], vec![]), [dropped, dropped]);
    assert_eq!(run("feeds-all", vec![close(10)], vec![close(11)], vec![disconnect(at)]), [dropped, dropped]);
    // Polymarket's REST feed failing says nothing about the books.
    let rest = line(at, 21, "feed_error", json!("synthetic"));
    assert_eq!(run("feeds-rest", vec![tick(at)], vec![], vec![pong(at), rest]), [filled, filled]);
}

/// Only the arrival gives way. A snapshot recorded before the disconnect does
/// not outlive it, and one recorded after it does.
#[test]
fn recorded_order_at_a_tie_decides_which_book_survives() {
    let at = 1_000_600;
    let session = |name: &str, tied: Vec<(u64, String)>| {
        let poly = market("0.50", [tied, vec![pong(1_003_000), up_wins()]].concat());
        Session::new(name, json!({"max_shares":10}), vec![tick(1_000_500), tick(1_002_000)], poly)
    };
    // The seconds at which the strategy was asked.
    let asked = |s: &Session| -> Vec<String> {
        s.output(&["export"]).lines().skip(1).map(|l| l.split(',').next().unwrap().to_string()).collect()
    };
    let s = session("order-lost", vec![pong(at), new_books(at, "0.40"), disconnect(at)]);
    assert_no_fill(&s.run(), "1", "0");
    assert_eq!(asked(&s), ["1000500000000"]);

    let s = session("order-kept", vec![pong(at), disconnect(at), new_books(at, "0.40")]);
    let run = s.run();
    assert_eq!(run.fills.len(), 1, "{run:?}");
    assert!(run.fills[0].starts_with(&fill_at(1_002_100, "0.400")), "{run:?}");
    assert_eq!(named(&run.row, "dropped_orders"), "1", "{run:?}");
    assert_eq!(asked(&s), ["1000500000000", "1002000000000", "1003000000000"]);

    // With no boundary, the order still meets the book from before the tie.
    assert_filled(&session("order-normal", vec![pong(at), new_books(at, "0.40")]).run(), at);
}

/// A bid already in the book meets a sale recorded before the disconnect. One
/// that arrives, or is canceled, at that instant does not.
#[test]
fn a_live_bid_still_trades_before_a_disconnect_at_the_same_instant() {
    let run = |name: &str, at: u64, ticks: Vec<(u64, String)>| {
        let config = json!({"strategy":"fair_value_maker", "edge":0.05, "maker_fee_rate":0});
        let poly = market("0.50", vec![pong(at), sale(at, "0.38"), disconnect(at), up_wins()]);
        Session::new(name, config, ticks, poly).run().fills.len()
    };
    assert_eq!(run("bid-live", 1_000_700, vec![tick(1_000_500)]), 1);
    assert_eq!(run("bid-arriving", 1_000_600, vec![tick(1_000_500)]), 0);
    // The decision at 1001.0 cancels the first bid from 1001.1.
    assert_eq!(run("bid-canceled", 1_001_100, vec![tick(1_000_500), tick(1_001_000)]), 0);
}

/// With no latency an order arrives before the next event, even when that is
/// a disconnect at the same instant (P-05b, required behaviour).
#[test]
fn with_no_latency_an_order_arrives_before_the_next_event() {
    let at = 1_000_500;
    for (i, tied) in [vec![disconnect(at)], vec![pong(at), disconnect(at)]].into_iter().enumerate() {
        let poly = market("0.50", [tied, vec![up_wins()]].concat());
        let s = Session::new(&format!("zero-{i}"), json!({"latency_ms":0}), vec![tick(at)], poly);
        assert_filled(&s.run(), at);
    }
}

/// The last instant of the data follows the same rule. A disconnect that is
/// never replayed, because another feed was cut off first, does not count.
#[test]
fn ties_at_the_end_and_at_a_cut_off() {
    let at = 1_000_600;
    let session = |name: &str| {
        let poly = market("0.50", vec![pong(at), disconnect(at)]);
        Session::new(name, json!({}), vec![tick(1_000_500), tick(at)], poly)
    };
    assert_no_fill(&session("end").run(), "1", "0");
    let cut = |name: &str, file: &str| {
        let s = session(name);
        let whole = std::fs::read_to_string(s.0.join(file)).unwrap();
        std::fs::write(s.0.join(file), whole + "{").unwrap();
        let audit: Value = serde_json::from_str(&s.output(&["audit", "--allow-incomplete"])).unwrap();
        assert_eq!(audit["replay_cutoff_ns"], at * (NS / 1000));
        (audit["open_cost"].as_f64().unwrap() > 0.0, audit["exclusions"]["dropped_orders"].as_u64().unwrap())
    };
    assert_eq!(cut("cut-at-close", "polymarket.log"), (false, 1));
    assert_eq!(cut("cut-before-close", "coinbase.log"), (true, 0));
}

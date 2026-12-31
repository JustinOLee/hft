//! `hft lab explain` through the real binary. Every input is synthetic.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output};

const DEMO: [&str; 2] = ["lab/demo", "lab/demo/config.json"];
const COINBASE: &str = include_str!("../lab/demo/coinbase.log");
const POLY: &str = include_str!("../lab/demo/polymarket.log");

fn run(command: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hft"))
        .args(["lab", command])
        .args(args)
        .env_remove("LAB_FIRST_WINDOW")
        .env_remove("LAB_LAST_WINDOW")
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> String {
    let o = run("explain", args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

/// stderr of a run that must fail and print nothing.
fn fails(args: &[&str]) -> String {
    let o = run("explain", args);
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(!o.status.success() && o.stdout.is_empty(), "{args:?}: {err}");
    err
}

/// A session folder with its config, removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, coinbase: &str, polymarket: &str, config: Value) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-explain-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("coinbase.log"), coinbase).unwrap();
        std::fs::write(dir.join("polymarket.log"), polymarket).unwrap();
        let mut cfg = json!({"name": "t", "strategy": "always_up", "model": "point", "shares": 10,
                             "fee_rate": 0.0, "maker_fee_rate": 0.0});
        cfg.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), cfg.to_string()).unwrap();
        Session(dir)
    }

    fn dir(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn config(&self) -> String {
        format!("{}/config.json", self.dir())
    }

    fn explain(&self, market: u64, more: &[&str]) -> String {
        let (config, market) = (self.config(), market.to_string());
        let mut args = vec![self.dir(), &config, "--market", &market];
        args.extend(more);
        ok(&args)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> String {
    json!({"ts": ms * 1_000_000, "conn": conn, "kind": kind, "data": data}).to_string() + "\n"
}

/// A BTC price, always 10000.
fn tick(ms: u64) -> String {
    let data = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"}).to_string();
    line(ms, 10, "ws_in", json!(data))
}

fn market(ms: u64, start: u64, end: u64, up: &str, down: &str) -> String {
    line(ms, 21, "market", json!({"start": start, "end": end, "up_token": up, "down_token": down}))
}

fn message(ms: u64, data: Value) -> String {
    line(ms, 20, "ws_in", json!(data.to_string()))
}

/// A book with one bid and one offer.
fn book(token: &str, bid: (&str, &str), ask: (&str, &str)) -> Value {
    json!({"event_type": "book", "asset_id": token,
           "bids": [{"price": bid.0, "size": bid.1}], "asks": [{"price": ask.0, "size": ask.1}]})
}

/// Market 1200 with both books: bids of 4 at 38c, offers of `offered` at 40c.
fn open_market(offered: &str) -> String {
    market(1_199_000, 1200, 1500, "U", "D")
        + &message(1_199_500, json!([book("U", ("0.38", "4"), ("0.40", offered)),
                                     book("D", ("0.38", "4"), ("0.40", offered))]))
}

fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "no {wanted:?} in:\n{text}");
}

// Check 1, worked by hand. The first tick (1200.0 s) makes always_up buy 10
// Up, due 100 ms later, when the connection drops. Books are back at 1203.0, so
// the evaluations at 1201 and 1202 find none. The second order buys 10 of the 20
// offered at 50c. Fee 0.05 * 10 * 0.5 * 0.5 = $0.125. Up wins, paying $10:
// profit 10 - 5 - 0.125 = $4.875.
const DEMO_TEXT: &str = r#"Market 1200: 1970-01-01 00:20:00 to 1970-01-01 00:25:00 UTC
Config synthetic: strategy always_up, an order takes 100 ms to arrive, maker_queue front.
Only this market is traded, starting with the full budget of $1000.00, so orders can differ from a run over the whole recording, where cash is shared between markets.

A bid waits in the book for a seller. A taker buys at once from what sellers offer and gives up on the rest.
"Ahead" is how many shares other buyers get before our bid does. All times are UTC.

Settled: Up won (official result). Each Up share pays $1, each Down share nothing.

Left out
  decision times skipped, order book not available: 2
  orders removed because the data could not be trusted: 1
Over the whole recording, not only this market:
  book changes ignored: there was no trusted book to apply them to: 1

Orders
Order 1  taker: buy 10.00 Up at up to 0.99
  00:20:00.000  decided (the model's chance of Up: 50.0%)
  00:20:00.100  removed: data was lost (a disconnect, a skipped update or an old BTC price), so what happened next is unknown; 10.00 unfilled
Order 2  taker: buy 10.00 Up at up to 0.99
  00:20:03.000  decided (the model's chance of Up: 50.0%)
  00:20:03.100  filled 10.00 at 0.50 from shares on offer, fee $0.1250
  00:20:03.100  done: filled completely

Totals for this market
  fills 1, fees $0.1250
  profit on an official result $4.8750
  profit on a guessed result $0.0000
  paid for shares still not settled $0.0000
  paid out on a result later disputed $0.0000
  cash $1000.0000 at the start, $1004.8750 at the end
"#;

#[test]
fn the_demo_reads_as_checked_by_hand() {
    let args = [DEMO[0], DEMO[1], "--market", "1200"];
    assert_eq!(ok(&args), DEMO_TEXT);
    let one = ok(&[DEMO[0], DEMO[1], "--market", "1200", "--order", "2"]);
    has(&one, "Order 2  taker");
    assert!(!one.contains("Order 1 "), "{one}");
}

// Check 2: the ways an order can end that a run can reach. `OutOfCash` cannot
// happen while cash is reserved; explain.rs tests its sentence on its own.

#[test]
fn a_taker_that_finds_too_little_gives_up_the_rest() {
    let s = Session::new("cancelled", &(tick(1_200_000) + &tick(1_200_200)), &open_market("4"), json!({}));
    let out = s.explain(1200, &["--order", "1"]);
    has(&out, "filled 4.00 at 0.40 from shares on offer");
    has(&out, "done: a taker does not wait, so the other 6.00 was given up");
}

/// A bid for 10 Up at 39c: better than every bid, so behind the 4 at the best.
fn maker(queue: &str) -> Value {
    json!({"strategy": "fair_value_maker", "maker_queue": queue, "eval_ms": 10000})
}

fn trade(ms: u64, price: &str, size: &str) -> String {
    message(ms, json!({"event_type": "last_trade_price", "asset_id": "U", "side": "SELL",
                       "price": price, "size": size}))
}

#[test]
fn a_bid_shows_its_place_in_line_and_predict_stops_there() {
    // 4 are ahead at 39c. A sale of 5 serves them, then 1 of ours.
    let s = Session::new("queue", &(tick(1_200_000) + &tick(1_200_200)),
                         &(open_market("4") + &trade(1_201_000, "0.39", "5")), maker("back"));
    let out = s.explain(1200, &["--order", "1"]);
    has(&out, "bid: 10.00 Up at 0.39");
    has(&out, "00:20:00.100  reached the book with 4.00 ahead");
    has(&out, "a trade: 4.00 of it went to buyers ahead of us; 0.00 still ahead");
    has(&out, "filled 1.00 at 0.39 from a trade");
    has(&out, "the recording stopped here; 9.00 unfilled");
    let guess = s.explain(1200, &["--order", "1", "--predict"]);
    has(&guess, "reached the book with 4.00 ahead");
    has(&guess, "Will it fill?");
    for secret in ["filled 1.00", "a trade:", "stopped", "Settled", "Totals", "Left out"] {
        assert!(!guess.contains(secret), "{secret} in:\n{guess}");
    }
    // Without a number, the first order to reach the book.
    assert_eq!(s.explain(1200, &["--predict"]), guess);
}

#[test]
fn a_market_that_closes_ends_a_waiting_bid_and_a_late_order() {
    let ticks = tick(1_200_000) + &tick(1_200_200) + &tick(1_500_000);
    let s = Session::new("closed", &ticks, &open_market("4"),
                         json!({"strategy": "fair_value_maker", "eval_ms": 10000, "max_spot_age_ms": 1000000}));
    has(&s.explain(1200, &[]), "the market closed while the bid was still waiting; 10.00 unfilled");
    let s = Session::new("late", &ticks, &open_market("4"),
                         json!({"latency_ms": 400000, "eval_ms": 10000, "max_spot_age_ms": 1000000}));
    let out = s.explain(1200, &[]);
    has(&out, "00:25:00.000  the market closed before the order arrived; 10.00 unfilled");
    has(&out, "taker orders that never arrived in time: 1");
}

#[test]
fn a_crossed_book_removes_the_order() {
    let poly = open_market("4") + &message(1_200_050, book("U", ("0.45", "4"), ("0.40", "4")));
    let s = Session::new("crossed", &(tick(1_200_000) + &tick(1_200_200)), &poly, json!({}));
    let out = s.explain(1200, &[]);
    has(&out, "00:20:00.050  removed: the book looked crossed");
    has(&out, "times a book looked crossed (a bid at or above an offer) and was thrown away: 1");
}

#[test]
fn an_order_still_on_the_way_at_the_end_says_the_recording_stopped() {
    let s = Session::new("end", &tick(1_200_000), &open_market("4"), json!({}));
    has(&s.explain(1200, &[]), "the recording stopped here; 10.00 unfilled");
}

#[test]
fn a_bid_refused_on_arrival_says_why() {
    // By the time the bid arrives someone is offering at its price.
    let poly = open_market("4") + &message(1_200_050, book("U", ("0.38", "4"), ("0.39", "4")));
    let s = Session::new("rejected", &(tick(1_200_000) + &tick(1_200_200)), &poly, maker("front"));
    let out = s.explain(1200, &["--order", "1"]);
    has(&out, "refused on arrival: a seller was already offering at or below our price");
    has(&out, "ended: refused, so it bought nothing");
}

#[test]
fn a_run_of_refusals_shares_a_line() {
    // $0.0001 pays for no share, so every second's order is refused.
    let ticks: String = (0..5).map(|i| tick(1_200_000 + i * 1000)).collect();
    let s = Session::new("refused", &ticks, &open_market("4"), json!({"budget": 0.0001}));
    let out = s.explain(1200, &[]);
    has(&out, "Orders 1 to 5 (5 orders), decided 00:20:00.000 to 00:20:04.000\n  each refused, never sent: no cash");
    assert!(!out.contains("Order 3 "), "{out}");
    has(&s.explain(1200, &["--order", "3"]), "Order 3  taker");
    has(&s.explain(1200, &["--predict"]), "never reached the book");
}

#[test]
fn a_market_with_no_orders_says_so() {
    let s = Session::new("quiet", &tick(1_200_000), &open_market("4"), json!({"strategy": "none"}));
    has(&s.explain(1200, &[]), "No orders: the strategy never asked for one");
    has(&s.explain(1200, &["--predict"]), "No orders");
}

/// The number printed after `label`, as dollars or a plain count.
fn printed(text: &str, label: &str) -> f64 {
    let rest = text.split(label).nth(1).unwrap_or_else(|| panic!("no {label:?} in:\n{text}"));
    let word = rest.split_whitespace().next().unwrap();
    word.trim_end_matches(',').replace('$', "").parse().unwrap()
}

// Check 3. Four markets, one of each status, and a budget so small that cash
// carried over from earlier markets would change what later ones buy.
#[test]
fn totals_equal_the_json_of_a_run_over_that_market() {
    let mut coinbase = String::new();
    let mut poly = String::new();
    for (start, up, down) in [(1200, "Au", "Ad"), (1500, "Bu", "Bd"), (1800, "Cu", "Cd"), (2100, "Du", "Dd")] {
        let ms = (start - 1) * 1000;
        poly += &market(ms, start, start + 300, up, down);
        poly += &message(ms, json!([book(up, ("0.38", "20"), ("0.50", "20")), book(down, ("0.38", "20"), ("0.50", "20"))]));
        coinbase += &tick(start * 1000);
        coinbase += &tick(start * 1000 + 500);
    }
    let result = |ms, start: u64, up_won: bool| line(ms, 21, "resolution", json!({"start": start, "up_won": up_won}));
    poly += &result(2_500_000, 1200, true);
    poly += &result(2_501_000, 1500, true);
    poly += &result(2_502_000, 1500, false);
    let s = Session::new("totals", &coinbase, &poly, json!({"fee_rate": 0.05, "budget": 6}));
    for start in [1200u64, 1500, 1800, 2100] {
        let out = s.explain(start, &[]);
        let json = Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", "backtest", "--json", s.dir(), &s.config()])
            .env("LAB_FIRST_WINDOW", start.to_string())
            .env("LAB_LAST_WINDOW", start.to_string())
            .output().unwrap();
        let r = &serde_json::from_slice::<Value>(&json.stdout).unwrap()["results"][0];
        for (label, key) in [
            ("  fills", "fills"), (", fees", "fees"), ("profit on an official result", "pnl"),
            ("profit on a guessed result", "est_pnl"), ("paid for shares still not settled", "open_cost"),
            ("paid out on a result later disputed", "conflict_paid"), ("  cash", "start_cash"),
            ("at the start,", "end_cash"),
        ] {
            let want = r[key].as_f64().unwrap();
            assert!((printed(&out, label) - want).abs() <= 0.00005, "{start} {key}: {want}\n{out}");
        }
        assert_eq!(printed(&out, "  fills"), 1.0, "each market has the full budget:\n{out}");
    }
}

// Check 4.
#[test]
fn bad_requests_and_damaged_recordings_are_refused() {
    let [dir, config] = DEMO;
    let err = fails(&[dir, config, "--market", "900"]);
    has(&err, "no market starts at 900; markets in this recording: 1200 (1970-01-01 00:20:00)");
    for market in ["0", "18446744073709551615"] {
        has(&fails(&[dir, config, "--market", market]), "markets in this recording: 1200");
    }
    has(&fails(&[dir, config, "--market", "1200", "--order", "9"]), "no order 9 in market 1200; its orders are 1 to 2");
    has(&fails(&[dir, config, "--market", "soon"]), "--market needs a whole number");
    for args in [&[dir, config][..], &[dir, "--market", "1200"], &[dir, config, "--market"],
                 &[dir, config, "--market", "1200", "--json"],
                 &[dir, config, "--market", "1200", "--market", "1200"]] {
        has(&fails(args), "usage");
    }

    let broken = format!("{POLY}not json\n");
    let s = Session::new("broken", COINBASE, &broken, json!({}));
    has(&fails(&[s.dir(), &s.config(), "--market", "1200"]), "line 9");
    // Cut off mid-record: refused unless asked for, and then it says so.
    let cut = format!("{COINBASE}{{");
    let s = Session::new("cut", &cut, POLY, json!({}));
    fails(&[s.dir(), &s.config(), "--market", "1200"]);
    has(&s.explain(1200, &["--allow-incomplete"]), "INCOMPLETE: the recording is cut off");
}

#[test]
fn a_config_that_leaves_the_market_out_is_told() {
    let s = Session::new("outside", &tick(1_200_000), &open_market("4"), json!({"first_window": 1500}));
    let out = s.explain(1200, &[]);
    has(&out, "first_window/last_window leaves this market out");
    has(&out, "Order 1  taker");
}

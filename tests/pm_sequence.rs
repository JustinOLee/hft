//! P-01b: Polymarket's update numbers decide what may change a book, through
//! the real binary. Every input is synthetic.
//!
//! One market, 1200..1500, opening at 10000 under the "point" rule, so
//! P(Up) = 0.5. The book is read from the CSV export, which has a row for
//! every message once both books are trusted.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Output};

const MS: u64 = 1_000_000;

struct Session(PathBuf);

/// Best bid, best ask and best ask size of Up, then best bid and ask of Down.
type Top = [String; 5];

/// The counters: outdated, gaps, unsequenced, ignored deltas, crossed books.
type Counts = [u64; 5];

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> (u64, String) {
    (ms, json!({"ts": ms * MS, "conn": conn, "kind": kind, "data": data}).to_string())
}

fn message(ms: u64, data: Value) -> (u64, String) {
    line(ms, 20, "ws_in", json!(data.to_string()))
}

/// Add an update number to a snapshot or change.
fn at(epoch: &str, seq: u64, mut v: Value) -> Value {
    (v["epoch"], v["seq"]) = (json!(epoch), json!(seq));
    v
}

/// Up is 0.39 / 0.50 and Down 0.45 / 0.60, 100 shares each.
fn snapshot(token: &str) -> Value {
    let (bid, ask) = if token == "U" { ("0.39", "0.50") } else { ("0.45", "0.60") };
    json!({"event_type":"book", "asset_id":token,
        "bids":[{"price":bid,"size":"100"}], "asks":[{"price":ask,"size":"100"}]})
}

fn change(token: &str, side: &str, price: &str, size: &str) -> Value {
    json!({"asset_id":token, "side":side, "price":price, "size":size})
}

fn changes(ms: u64, list: Vec<Value>) -> (u64, String) {
    message(ms, json!({"event_type":"price_change", "price_changes":list}))
}

/// Both books, numbered 10 in epoch "a".
fn start() -> (u64, String) {
    message(1_199_000, json!([at("a", 10, snapshot("U")), at("a", 10, snapshot("D"))]))
}

fn top(up_bid: &str, up_ask: &str, up_ask_size: &str, down_bid: &str, down_ask: &str) -> Option<Top> {
    Some([up_bid, up_ask, up_ask_size, down_bid, down_ask].map(String::from))
}

impl Session {
    fn new(name: &str, config: Value, poly: Vec<(u64, String)>) -> Session {
        let dir = std::env::temp_dir().join(format!("hft-pmseq-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut base = json!({"name":"seq", "strategy":"none", "model":"point", "eval_ms":1,
                              "max_spot_age_ms":1_000_000, "shares":10, "max_shares":10});
        base.as_object_mut().unwrap().extend(config.as_object().unwrap().clone());
        std::fs::write(dir.join("config.json"), base.to_string()).unwrap();
        let tick = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
        std::fs::write(dir.join("coinbase.log"), line(1_200_000, 10, "ws_in", json!(tick.to_string())).1 + "\n").unwrap();
        let mut lines = vec![
            line(1_198_000, 21, "market", json!({"start":1200, "end":1500, "up_token":"U", "down_token":"D"})),
        ];
        lines.extend(poly);
        lines.push(line(1_600_000, 21, "resolution", json!({"start":1200, "up_won":true})));
        let text: String = lines.into_iter().map(|l| l.1 + "\n").collect();
        std::fs::write(dir.join("polymarket.log"), text).unwrap();
        Session(dir)
    }

    fn lab(&self, mode: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", mode, self.0.to_str().unwrap(), self.0.join("config.json").to_str().unwrap()])
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap()
    }

    fn text(&self, mode: &str) -> String {
        let out = self.lab(mode);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// The books after each message, by its time in ms. No entry: not both trusted.
    fn books(&self) -> BTreeMap<u64, Top> {
        self.text("export").lines().skip(1).map(|row| {
            let f: Vec<_> = row.split(',').collect();
            (f[0].parse::<u64>().unwrap() / MS, [f[7], f[8], f[10], f[11], f[12]].map(String::from))
        }).collect()
    }

    fn audit(&self) -> Value {
        serde_json::from_str(&self.text("audit")).unwrap()
    }

    /// The counters, which the row and the audit must agree on.
    fn counts(&self) -> Counts {
        let audit = self.audit();
        let text = self.text("backtest");
        let row = text.lines().find(|l| l.starts_with("seq ")).unwrap();
        assert!(row.split_whitespace().last().unwrap().starts_with("maker_queue="), "{row}");
        ["outdated_updates", "sequence_gaps", "unsequenced_updates", "ignored_deltas", "crossed_books"].map(|key| {
            let n = audit["exclusions"][key].as_u64().unwrap_or_else(|| panic!("no {key} in the audit"));
            assert!(row.contains(&format!(" {key}={n} ")), "{key}={n}: {row}");
            n
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// AC1. Applying 9 or 10 would show 0.41 / 0.47.
#[test]
fn only_a_newer_change_is_applied() {
    let s = Session::new("ac1", json!({}), vec![
        start(),
        changes(1_200_100, vec![at("a", 9, change("U", "SELL", "0.47", "5"))]),
        changes(1_200_200, vec![at("a", 10, change("U", "BUY", "0.41", "5"))]),
        changes(1_200_300, vec![at("a", 11, change("U", "SELL", "0.48", "7"))]),
    ]);
    let books = s.books();
    assert_eq!(books.get(&1_200_200).cloned(), top("0.39", "0.5", "100", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_300).cloned(), top("0.39", "0.48", "7", "0.45", "0.6"));
    assert_eq!(s.counts(), [2, 0, 0, 0, 0]);
}

/// AC2, for a gap in either outcome's book.
#[test]
fn a_skipped_number_resets_the_book_until_a_snapshot() {
    for token in ["U", "D"] {
        let sale = |ms| message(ms, json!({"event_type":"last_trade_price", "asset_id":"U", "side":"SELL",
                                           "price":"0.40", "size":"5"}));
        let poly = vec![
            start(),
            sale(1_200_200), // fills 5 of our 10
            changes(1_200_300, vec![at("a", 12, change(token, "BUY", "0.38", "5"))]),
            changes(1_200_400, vec![at("a", 13, change(token, "BUY", "0.37", "5"))]),
            message(1_200_500, at("a", 13, snapshot(token))),
            changes(1_200_600, vec![at("a", 14, change(token, "SELL", "0.48", "7"))]),
            sale(1_200_700), // our bid is gone
        ];
        let s = Session::new(&format!("ac2-{token}"), json!({}), poly.clone());
        let books = s.books();
        assert!([1_200_300, 1_200_400].iter().all(|t| !books.contains_key(t)), "{token} {books:?}");
        assert_eq!(books.get(&1_200_500), books.get(&1_200_200), "{token}");
        let expected = if token == "U" { top("0.39", "0.48", "7", "0.45", "0.6") }
                       else { top("0.39", "0.5", "100", "0.45", "0.48") };
        assert_eq!(books.get(&1_200_600).cloned(), expected, "{token}");
        assert_eq!(s.counts(), [0, 1, 0, 1, 0], "{token}");

        // The maker bids 10 Up at 0.40, live from 1200.1, and is asked only once.
        let s = Session::new(&format!("ac2-maker-{token}"),
                             json!({"strategy":"fair_value_maker", "eval_ms":1_000}), poly);
        let audit = s.audit();
        assert_eq!(audit["exclusions"]["order_drops"], json!({"taker_pending":0, "maker_pending":0,
                   "maker_live":1, "maker_live_hundredths":500}), "{token}");
        // Five shares at 0.40 that pay $1, and nothing from the later sale.
        assert!((audit["pnl"].as_f64().unwrap() - 3.0).abs() < 1e-9, "{token} {audit}");
    }
}

/// AC3, and snapshots within one epoch.
#[test]
fn a_new_epoch_needs_a_snapshot() {
    let s = Session::new("ac3-change", json!({}), vec![
        start(),
        // Even though 11 would be next in the old epoch.
        changes(1_200_100, vec![at("b", 11, change("U", "SELL", "0.48", "7"))]),
        message(1_200_200, at("b", 11, snapshot("U"))),
        changes(1_200_300, vec![at("b", 12, change("U", "SELL", "0.48", "7"))]),
    ]);
    let books = s.books();
    assert!(!books.contains_key(&1_200_100), "{books:?}");
    assert_eq!(books.get(&1_200_300).cloned(), top("0.39", "0.48", "7", "0.45", "0.6"));
    assert_eq!(s.counts(), [0, 1, 0, 0, 0]);

    let s = Session::new("ac3-snapshot", json!({}), vec![
        start(),
        changes(1_200_100, vec![at("a", 11, change("U", "SELL", "0.48", "7"))]),
        message(1_200_200, at("a", 10, snapshot("U"))), // older: 0.48 stays
        message(1_200_300, at("b", 3, snapshot("U"))),  // a new count starts lower
        changes(1_200_400, vec![at("b", 4, change("U", "SELL", "0.47", "9"))]),
        message(1_200_500, at("b", 4, snapshot("U"))), // the same number: accepted
    ]);
    let books = s.books();
    assert_eq!(books.get(&1_200_200).cloned(), top("0.39", "0.48", "7", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_300).cloned(), top("0.39", "0.5", "100", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_400).cloned(), top("0.39", "0.47", "9", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_500), books.get(&1_200_300));
    assert_eq!(s.counts(), [1, 0, 0, 0, 0]);
}

/// AC4 and AC5: both outcomes count 11 and 12 in one message.
#[test]
fn entries_of_one_message_are_judged_one_by_one() {
    let s = Session::new("ac4", json!({}), vec![
        start(),
        changes(1_200_100, vec![
            at("a", 11, change("U", "SELL", "0.48", "7")),
            at("a", 11, change("D", "BUY", "0.52", "7")),
            at("a", 11, change("U", "SELL", "0.48", "0")), // outdated: 0.48 stays
            at("a", 12, change("U", "BUY", "0.42", "8")),
            at("a", 12, change("D", "SELL", "0.58", "8")),
        ]),
        // A gap halfway: 13 is applied, 15 resets, 16 finds no book.
        changes(1_200_200, vec![
            at("a", 13, change("U", "SELL", "0.47", "7")),
            at("a", 13, change("D", "BUY", "0.53", "7")),
            at("a", 15, change("U", "SELL", "0.46", "7")),
            at("a", 16, change("U", "SELL", "0.45", "7")),
        ]),
        // A snapshot and the change after it, in one message.
        message(1_200_300, json!([at("a", 16, snapshot("U")), {"event_type":"price_change", "price_changes":[
            at("a", 17, change("U", "BUY", "0.40", "3"))]}])),
    ]);
    let books = s.books();
    assert_eq!(books.get(&1_200_100).cloned(), top("0.42", "0.48", "7", "0.52", "0.58"));
    assert!(!books.contains_key(&1_200_200), "{books:?}");
    assert_eq!(books.get(&1_200_300).cloned(), top("0.4", "0.5", "100", "0.53", "0.58"));
    assert_eq!(s.counts(), [1, 1, 0, 1, 0]);
}

/// AC6: without numbers everything is applied, as before, and counted.
#[test]
fn updates_without_numbers_are_applied_and_counted() {
    let s = Session::new("ac6-none", json!({}), vec![
        message(1_199_000, json!([snapshot("U"), snapshot("D")])),
        changes(1_200_100, vec![change("U", "SELL", "0.48", "7"), change("D", "BUY", "0.52", "7")]),
        message(1_200_200, snapshot("U")),
        changes(1_200_300, vec![change("U", "BUY", "0.42", "7")]),
    ]);
    let books = s.books();
    assert_eq!(books.get(&1_200_100).cloned(), top("0.39", "0.48", "7", "0.52", "0.6"));
    assert_eq!(books.get(&1_200_300).cloned(), top("0.42", "0.5", "100", "0.52", "0.6"));
    assert_eq!(s.counts(), [0, 0, 3, 0, 0]);

    // A snapshot without a number, replacing a numbered book: 50 is the new
    // starting point. An unnumbered change does not move it.
    let s = Session::new("ac6-snapshot", json!({}), vec![
        start(),
        message(1_200_100, snapshot("U")),
        changes(1_200_200, vec![at("c", 50, change("U", "SELL", "0.48", "7"))]),
        changes(1_200_300, vec![at("c", 50, change("U", "SELL", "0.47", "7"))]),
        changes(1_200_400, vec![change("U", "BUY", "0.40", "7")]),
        changes(1_200_500, vec![at("c", 51, change("U", "BUY", "0.41", "7"))]),
        changes(1_200_600, vec![at("c", 53, change("U", "BUY", "0.42", "7"))]),
    ]);
    let books = s.books();
    assert_eq!(books.get(&1_200_300).cloned(), top("0.39", "0.48", "7", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_400).cloned(), top("0.4", "0.48", "7", "0.45", "0.6"));
    assert_eq!(books.get(&1_200_500).cloned(), top("0.41", "0.48", "7", "0.45", "0.6"));
    assert!(!books.contains_key(&1_200_600), "{books:?}");
    assert_eq!(s.counts(), [1, 1, 2, 0, 0]);
}

/// AC7, and the same after a crossed book: a reset forgets the number.
#[test]
fn an_untrusted_book_accepts_any_snapshot() {
    for (name, loss, crossed) in [
        ("close", line(1_200_100, 20, "ws_close", json!("synthetic")), 0),
        ("crossed", changes(1_200_100, vec![at("a", 11, change("U", "BUY", "0.55", "7"))]), 1),
    ] {
        let s = Session::new(&format!("ac7-{name}"), json!({}), vec![
            start(),
            loss,
            message(1_200_200, json!([at("a", 4, snapshot("U")), at("a", 4, snapshot("D"))])),
            changes(1_200_300, vec![at("a", 5, change("U", "SELL", "0.48", "7"))]),
        ]);
        let books = s.books();
        assert!(!books.contains_key(&1_200_100), "{name} {books:?}");
        assert_eq!(books.get(&1_200_300).cloned(), top("0.39", "0.48", "7", "0.45", "0.6"), "{name}");
        // The crossed book is Up's; Down's older snapshot is outdated.
        assert_eq!(s.counts(), [crossed, 0, 0, 0, crossed], "{name}");
    }
}

/// Shares we bought are not for sale again after a gap, nor because an
/// outdated change removed the level for a moment.
#[test]
fn used_depth_survives_gaps_and_outdated_changes() {
    let taker = json!({"strategy":"fair_value_taker", "max_shares":100, "eval_ms":100});
    let offer = |seq, size| at("a", seq, change("U", "SELL", "0.40", size));
    let quiet = |ms| line(ms, 20, "ws_in", json!("PONG"));
    for (name, later) in [
        ("gap", vec![
            changes(1_200_300, vec![at("a", 13, change("U", "BUY", "0.01", "5"))]),
            message(1_200_400, json!({"event_type":"book", "asset_id":"U", "bids":[],
                                      "asks":[{"price":"0.40", "size":"10"}], "epoch":"a", "seq":13})),
        ]),
        ("outdated", vec![changes(1_200_300, vec![offer(9, "0")]), changes(1_200_400, vec![offer(12, "10")])]),
    ] {
        // Ten shares at 0.40, bought at 1200.1.
        let mut poly = vec![start(), changes(1_199_500, vec![offer(11, "10")]), quiet(1_200_200)];
        poly.extend(later);
        poly.extend([quiet(1_200_500), quiet(1_200_700)]);
        let audit = Session::new(&format!("depth-{name}"), taker.clone(), poly).audit();
        // 10 shares cost 4 plus a fee of 0.05 * 10 * 0.4 * 0.6, and pay 10.
        assert!((audit["pnl"].as_f64().unwrap() - 5.88).abs() < 1e-9, "{name} {audit}");
    }
}

/// Old messages delivered again anywhere change nothing.
#[test]
fn repeated_messages_change_no_book() {
    let mut state = 7u64;
    let mut below = |n: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % n
    };
    let (mut clean, mut noisy, mut sent) = (vec![start()], vec![start()], Vec::<Vec<Value>>::new());
    let mut repeats = 0;
    for i in 0..400u64 {
        let ms = 1_200_100 + 10 * i;
        // The bids stay below the asks.
        let entry = |token: &str, side: u64, step: u64, size: u64| {
            let (side, cents) = if side == 0 { ("BUY", 30 + step) } else { ("SELL", 46 + step) };
            at("a", 11 + i, change(token, side, &format!("0.{cents}"), &size.to_string()))
        };
        let list = vec![entry("U", below(2), below(15), below(4)), entry("D", below(2), below(15), below(4))];
        clean.push(changes(ms, list.clone()));
        noisy.push(changes(ms, list.clone()));
        sent.push(list);
        if below(3) == 0 {
            noisy.push(changes(ms + 5, sent[below(sent.len() as u64) as usize].clone()));
            repeats += 2;
        }
    }
    let (clean, noisy) = (Session::new("clean", json!({}), clean), Session::new("noisy", json!({}), noisy));
    let after = noisy.books();
    for (ms, book) in clean.books() {
        assert_eq!(after.get(&ms), Some(&book), "{ms}");
    }
    assert!(repeats > 200);
    assert_eq!((clean.counts(), noisy.counts()), ([0; 5], [repeats, 0, 0, 0, 0]));
}

#[test]
fn malformed_numbers_abort_and_digit_strings_do_not() {
    let numbered = |epoch: Option<Value>, seq: Option<Value>, mut v: Value| {
        for (key, x) in [("epoch", epoch), ("seq", seq)] {
            if let Some(x) = x { v[key] = x; }
        }
        v
    };
    let a = || Some(json!("a"));
    for (i, (epoch, seq)) in [
        (a(), None), (None, Some(json!(11))), (a(), Some(Value::Null)), (a(), Some(json!(-1))),
        (a(), Some(json!(11.5))), (a(), Some(json!(""))), (a(), Some(json!("+11"))), (a(), Some(json!("x"))),
        (a(), Some(json!("18446744073709551616"))), (Some(json!("")), Some(json!(11))), (Some(json!(1)), Some(json!(11))),
    ].into_iter().enumerate() {
        for (kind, bad) in [
            ("change", changes(1_200_100, vec![numbered(epoch.clone(), seq.clone(), change("U", "BUY", "0.40", "5"))])),
            ("book", message(1_200_100, json!([numbered(epoch.clone(), seq.clone(), snapshot("U"))]))),
        ] {
            let out = Session::new(&format!("bad-{kind}-{i}"), json!({}), vec![start(), bad]).lab("backtest");
            let error = String::from_utf8_lossy(&out.stderr).into_owned();
            assert!(!out.status.success() && error.contains("malformed=1 conn=20 ts_ns=1200100000000"),
                    "{kind} {epoch:?} {seq:?}: {error}");
        }
    }
    let good = changes(1_200_100, vec![numbered(a(), Some(json!("11")), change("U", "BUY", "0.40", "5"))]);
    let s = Session::new("digits", json!({}), vec![start(), good]);
    assert_eq!(s.books().get(&1_200_100).cloned(), top("0.4", "0.5", "100", "0.45", "0.6"));
    assert_eq!(s.counts(), [0; 5]);
}

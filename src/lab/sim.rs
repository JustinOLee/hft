//! The lab's state machine: recorded events in, paper trades and a report out.
//!
//! Same rules as the trading state machine (sm.rs): it never reads the
//! clock, the network or random numbers. "Now" is the current event's
//! timestamp. So the same session + the same config gives the same result,
//! every time, and two configs can be compared fairly on identical data.
//!
//! For each event:
//!   1. invalidate disconnected sources, then fill any orders whose pretend delay (latency_ms) is over, using the
//!      book as it is right now, before this event changes it
//!   2. apply the event: spot price, order book, new market, or resolution
//!   3. once per `eval_ms`, ask the strategy what it wants
//!
//! Money: a market is paid out when its first official result is processed.
//! Every unfilled order counts toward `max_shares` and reserves cash, so
//! orders still on the way cannot overshoot a limit or spend the same dollar.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::Value;

use crate::event::{Event, Kind};
use crate::lab::config::Config;
use crate::lab::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_WS_CONN};
use crate::lab::model;
use crate::lab::paper::Paper;
use crate::lab::pmbook::{to_ticks, PmBook};
use crate::lab::strategy::{self, Intent, Outcome, Quote, Strategy, View};
use crate::lab::vol::Vol;
use crate::Error;

const NS: u64 = 1_000_000_000;

/// Only trust a window's start price if we saw a spot tick within this many
/// seconds of the start. (If recording began mid-window, we didn't.)
const OPEN_TOLERANCE_S: u64 = 2;

/// The market settles on one-minute averages (see model.rs).
const AVG_S: u64 = 60;

/// Only trust a one-minute average if we have prices for most of its seconds.
const MIN_AVG_SAMPLES: usize = 45;

#[derive(Default)]
struct Window {
    start: u64,
    end: u64,
    up_token: String,
    down_token: String,
    up: PmBook,
    down: PmBook,
    /// Coinbase mid at the first tick at/after start and end ("point" rule).
    open_spot: Option<f64>,
    close_spot: Option<f64>,
    /// Coinbase average over the minute before start, and over the last
    /// minute ("avg60" rule, what the market really uses).
    ref_avg: Option<f64>,
    end_avg: Option<f64>,
    /// The official result, from Polymarket: the first one received.
    up_won: Option<bool>,
    /// A later official result disagreed with the first.
    conflicting: bool,
    /// Cash paid out on the first official result, and what those shares cost.
    paid: f64,
    paid_cost: f64,
    /// (model P(up), market mid of Up), sampled at each evaluation, to score
    /// both forecasts once we know the answer.
    forecasts: Vec<(f64, Option<f64>)>,
}

/// How much we know about how a market ended (the bool is "Up won").
/// Money from these is never added together: see `Report`.
#[derive(Clone, Copy)]
enum Status {
    /// Every official result received says the same.
    Official(bool),
    /// Official results disagree. We never pick one, or fall back to a guess.
    Conflicting,
    /// No official result, but our own prices suggest one.
    Estimated(bool),
    Unknown,
}

impl Window {
    /// The proxy is computed from Coinbase, a different price source than the
    /// market's (Chainlink), so it's occasionally wrong when the move is tiny.
    fn status(&self, avg: bool) -> Status {
        match self.up_won {
            _ if self.conflicting => Status::Conflicting,
            Some(w) => Status::Official(w),
            None => self.proxy(avg).map_or(Status::Unknown, Status::Estimated),
        }
    }

    fn proxy(&self, avg: bool) -> Option<bool> {
        if avg {
            Some(self.end_avg? >= self.ref_avg?)
        } else {
            Some(self.close_spot? >= self.open_spot?)
        }
    }

    /// The price the window is measured against, under the chosen rule.
    fn reference(&self, avg: bool) -> Option<f64> {
        if avg {
            self.ref_avg
        } else {
            self.open_spot
        }
    }

    fn ready(&self) -> bool {
        self.up.initialized && self.down.initialized
    }

    fn book(&self, o: Outcome) -> &PmBook {
        match o {
            Outcome::Up => &self.up,
            Outcome::Down => &self.down,
        }
    }
}

struct Pending {
    due: u64,
    window: u64,
    intent: Intent,
}

/// A maker order resting in the (simulated) book.
///
/// It reaches the exchange `latency_ms` after the decision, and a cancel
/// also takes `latency_ms` to arrive. In between it can be filled, even if
/// we've already decided it's a bad price: that's how quotes get "picked off".
struct Resting {
    live_from: u64,
    dead_from: u64,
    window: u64,
    outcome: Outcome,
    price: f64,
    remaining: f64,
    /// Checked for post-only when it first goes live.
    checked: bool,
}

#[derive(serde::Serialize, Default, Debug)]
pub struct Exclusions {
    pub missing_spot: u64,
    pub stale_spot: u64,
    pub missing_book: u64,
    pub missing_reference: u64,
    pub ignored_deltas: u64,
    pub dropped_orders: u64,
    /// Times a snapshot or change batch left an outcome book crossed.
    pub crossed_books: u64,
}

pub struct Sim {
    exclusions: Exclusions,
    cfg: Config,
    strat: Box<dyn Strategy>,
    now: u64,
    spot: Option<f64>,
    /// How fresh `spot` is: the event time of the OLDEST input it is built
    /// from. Freshness is tracked per exchange, so a live Kraken feed can't
    /// make a dead Coinbase price look fresh (that bug hid an outage once).
    spot_ts: u64,
    /// Latest mid on each exchange, when it arrived, and which make up `spot`.
    coinbase_mid: Option<f64>,
    coinbase_ts: u64,
    kraken_mid: Option<f64>,
    kraken_ts: u64,
    spot_source: SpotSource,
    /// The latest mid in each of the last few hundred seconds: (second, mid).
    seconds: VecDeque<(u64, f64)>,
    /// True for the "avg60" settlement rule, false for "point".
    avg_rule: bool,
    vol: Vol,
    windows: BTreeMap<u64, Window>,
    /// token id -> (window start, which outcome)
    tokens: BTreeMap<String, (u64, Outcome)>,
    paper: Paper,
    pending: Vec<Pending>,
    resting: Vec<Resting>,
    /// Shares strategies asked for beyond `max_shares`, and did not get.
    trimmed_shares: f64,
    next_eval: u64,
    /// If set, every evaluation is also written here as a CSV row.
    export: Option<Box<dyn std::io::Write>>,
}

/// Column names for `hft lab export`.
pub const EXPORT_HEADER: &str =
    "ts_ns,window,secs_left,spot,reference,sigma,p_up,up_bid,up_ask,up_bid_size,up_ask_size,down_bid,down_ask";

impl Sim {
    pub fn new(cfg: Config) -> Result<Sim, Error> {
        cfg.validate()?;
        let avg_rule = match cfg.model.as_str() {
            "avg60" => true,
            "point" => false,
            other => return Err(format!("unknown model {other:?} (use \"avg60\" or \"point\")").into()),
        };
        let spot_source = match cfg.spot_source.as_str() {
            "coinbase" => SpotSource::Coinbase,
            "kraken" => SpotSource::Kraken,
            "mean" => SpotSource::Mean,
            other => return Err(format!("unknown spot_source {other:?} (coinbase, kraken, mean)").into()),
        };
        Ok(Sim {
            exclusions: Exclusions::default(),
            strat: strategy::build(&cfg)?,
            vol: Vol::new(cfg.vol_prior, cfg.vol_halflife_s),
            paper: Paper::new(cfg.budget, cfg.fee_rate),
            cfg,
            now: 0,
            spot: None,
            spot_ts: 0,
            coinbase_mid: None,
            coinbase_ts: 0,
            kraken_mid: None,
            kraken_ts: 0,
            spot_source,
            seconds: VecDeque::new(),
            avg_rule,
            windows: BTreeMap::new(),
            tokens: BTreeMap::new(),
            pending: Vec::new(),
            resting: Vec::new(),
            trimmed_shares: 0.0,
            next_eval: 0,
            export: None,
        })
    }

    /// Write one CSV row per evaluation to `out` (header first).
    pub fn export_to(&mut self, mut out: Box<dyn std::io::Write>) -> Result<(), Error> {
        writeln!(out, "{EXPORT_HEADER}")?;
        self.export = Some(out);
        Ok(())
    }

    pub fn update(&mut self, ev: &Event) -> Result<(), Error> {
        let msg = parse_message(ev)?;
        self.update_parsed(ev, msg.as_ref())
    }

    /// Same as `update`, for callers that already parsed the message inside
    /// the event (see `parse_message`). A sweep parses each message once and
    /// hands it to many simulators.
    pub(super) fn update_parsed(&mut self, ev: &Event, msg: Option<&Value>) -> Result<(), Error> {
        self.now = ev.ts;
        // A connection boundary wins ties with simulated arrivals. An
        // interrupted order cannot resume with the next session's depth.
        if matches!(ev.kind, Kind::TcpClose(_) | Kind::WsClose | Kind::TcpConnect | Kind::TcpOpen)
            || matches!(&ev.kind, Kind::Other(k, _) if k == "feed_error" || k == "ws_open")
        {
            self.invalidate(ev.conn);
        }
        if !self.fresh_spot() {
            self.discard_orders();
        }
        self.fill_due_orders();
        let now = self.now;
        let windows = &self.windows;
        let open = |start: &u64| windows.get(start).is_none_or(|w| now < w.end * NS);
        self.resting.retain(|r| r.dead_from > now && r.remaining > 0.0 && open(&r.window));
        // A taker still in flight when its market closes can never fill.
        self.pending.retain(|p| open(&p.window));
        match (&ev.kind, msg) {
            (Kind::WsIn(_), Some(v)) if ev.conn == COINBASE_CONN => self.on_coinbase(v),
            (Kind::WsIn(_), Some(v)) if ev.conn == POLY_WS_CONN => self.on_polymarket(v),
            (Kind::WsIn(_), Some(v)) if ev.conn == KRAKEN_CONN => self.on_kraken(v),
            (Kind::Other(name, data), _) if name == "market" => self.on_market(data),
            (Kind::Other(name, data), _) if name == "resolution" => {
                if let (Some(s), Some(w)) = (data["start"].as_u64(), data["up_won"].as_bool()) {
                    // May arrive before its market; `finish` sorts it out.
                    let window = self.windows.entry(s).or_default();
                    window.conflicting |= window.up_won.is_some_and(|first| first != w);
                    // Pay on the first result only. A later disagreement takes
                    // nothing back; `finish` reports it as `conflict_paid`.
                    if window.up_won.is_none() {
                        window.up_won = Some(w);
                        (window.paid, window.paid_cost) = self.paper.settle(s, w);
                    }
                }
            }
            _ => {}
        }
        if self.now >= self.next_eval {
            self.evaluate()?;
            let step = self.cfg.eval_ms * 1_000_000;
            self.next_eval = self.now.checked_add(step - self.now % step)
                .ok_or("evaluation deadline overflows nanoseconds")?;
        }
        Ok(())
    }

    fn discard_orders(&mut self) {
        self.exclusions.dropped_orders += (self.pending.len() + self.resting.len()) as u64;
        self.pending.clear();
        self.resting.clear();
    }

    fn invalidate(&mut self, conn: u64) {
        // Older feed_error records have conn=0 and cannot identify a source.
        if conn == 0 || conn == POLY_WS_CONN {
            for w in self.windows.values_mut() {
                w.up = PmBook::default();
                w.down = PmBook::default();
            }
            self.discard_orders();
        }
        if conn == 0 || conn == COINBASE_CONN {
            self.coinbase_mid = None;
            if self.spot_source != SpotSource::Kraken { self.spot = None; }
        }
        if conn == 0 || conn == KRAKEN_CONN {
            self.kraken_mid = None;
            if self.spot_source != SpotSource::Coinbase { self.spot = None; }
        }
    }

    /// Call only after a whole snapshot or change batch: a move across several
    /// price levels can look crossed halfway through.
    ///
    /// Only the crossed book is reset (deltas are ignored until a snapshot).
    /// Orders on both outcomes of its window are dropped, because every fill
    /// needs both books, and an order must not wait out the gap.
    fn exclude_if_crossed(&mut self, token: Option<&str>) {
        let Some(&(window, _)) = token.and_then(|t| self.tokens.get(t)) else { return };
        let Some(book) = self.book_mut(token) else { return };
        if !book.is_crossed() {
            return;
        }
        *book = PmBook::default();
        self.exclusions.crossed_books += 1;
        let before = self.pending.len() + self.resting.len();
        self.pending.retain(|p| p.window != window);
        // A spent order (remaining 0) is removed but was not "dropped".
        let spent = self.resting.iter().filter(|r| r.window == window && r.remaining <= 0.0).count();
        self.resting.retain(|r| r.window != window);
        self.exclusions.dropped_orders += (before - self.pending.len() - self.resting.len() - spent) as u64;
    }

    fn fresh_spot(&self) -> bool {
        self.spot.is_some() && self.now.checked_sub(self.spot_ts)
            .is_some_and(|age| age <= self.cfg.max_spot_age_ms * 1_000_000)
    }

    fn on_coinbase(&mut self, v: &Value) {
        if v["type"] != "ticker" {
            return;
        }
        let num = |k: &str| v[k].as_str().and_then(|s| s.parse::<f64>().ok());
        let (Some(bid), Some(ask)) = (num("best_bid"), num("best_ask")) else { return };
        self.coinbase_mid = Some((bid + ask) / 2.0);
        self.coinbase_ts = self.now;
        if self.spot_source != SpotSource::Kraken {
            self.on_spot_change();
        }
    }

    /// Kraken v2 ticker: {"channel":"ticker","data":[{"bid":..,"ask":..}]}
    /// (numbers, not strings, unlike Coinbase).
    fn on_kraken(&mut self, v: &Value) {
        if v["channel"] != "ticker" {
            return;
        }
        let d = &v["data"][0];
        let (Some(bid), Some(ask)) = (d["bid"].as_f64(), d["ask"].as_f64()) else { return };
        self.kraken_mid = Some((bid + ask) / 2.0);
        self.kraken_ts = self.now;
        if self.spot_source != SpotSource::Coinbase {
            self.on_spot_change();
        }
    }

    fn on_spot_change(&mut self) {
        let (mid, ts) = match (self.spot_source, self.coinbase_mid, self.kraken_mid) {
            (SpotSource::Coinbase, Some(c), _) => (c, self.coinbase_ts),
            (SpotSource::Kraken, _, Some(k)) => (k, self.kraken_ts),
            // A mean is only as fresh as its stalest half.
            (SpotSource::Mean, Some(c), Some(k)) => ((c + k) / 2.0, self.coinbase_ts.min(self.kraken_ts)),
            _ => return, // the chosen source(s) haven't spoken yet
        };
        self.spot = Some(mid);
        self.spot_ts = ts;
        // A stale constituent must not enter the reference or volatility history.
        if !self.fresh_spot() { return; }
        let sec = self.now / NS;
        self.vol.sample(sec, mid);
        match self.seconds.back_mut() {
            Some((s, m)) if *s == sec => *m = mid,
            _ => self.seconds.push_back((sec, mid)),
        }
        while self.seconds.front().is_some_and(|&(s, _)| s + 600 < sec) {
            self.seconds.pop_front();
        }
        for w in self.windows.values_mut() {
            if w.open_spot.is_none() && sec >= w.start && sec < w.start + OPEN_TOLERANCE_S {
                w.open_spot = Some(mid);
            }
            if w.close_spot.is_none() && w.end > 0 && sec >= w.end {
                w.close_spot = Some(mid);
            }
            // The tick that starts a new second closes the previous one, so
            // the minute [from, to) is complete once sec >= to.
            if w.ref_avg.is_none() && w.end > 0 && sec >= w.start && sec < w.start + OPEN_TOLERANCE_S {
                w.ref_avg = average(&self.seconds, w.start - AVG_S, w.start, MIN_AVG_SAMPLES);
            }
            if w.end_avg.is_none() && w.end > 0 && sec >= w.end {
                w.end_avg = average(&self.seconds, w.end - AVG_S, w.end, MIN_AVG_SAMPLES);
            }
        }
    }

    fn on_polymarket(&mut self, v: &Value) {
        // Orders that just reached the exchange get their post-only check
        // against the book as it was, before this message changes it.
        if !self.resting.is_empty() {
            self.check_book_crosses();
        }
        // A message is one object or a list of them.
        let msgs = match v {
            Value::Array(a) => a.iter().collect(),
            other => vec![other],
        };
        for m in msgs {
            match m["event_type"].as_str() {
                Some("book") => {
                    if let Some(book) = self.book_mut(m["asset_id"].as_str()) {
                        book.apply_snapshot(m);
                    }
                    self.exclude_if_crossed(m["asset_id"].as_str());
                }
                Some("price_change") => {
                    let changes = m["price_changes"].as_array().expect("validated batch");
                    for c in changes {
                        if let Some(book) = self.book_mut(c["asset_id"].as_str()) {
                            if book.initialized {
                                book.apply_change(c);
                            } else {
                                self.exclusions.ignored_deltas += 1;
                            }
                        }
                    }
                    // Check after the batch. A book reset by an earlier entry is
                    // empty, so it is counted once.
                    for c in changes {
                        self.exclude_if_crossed(c["asset_id"].as_str());
                    }
                }
                Some("last_trade_price") => self.on_trade(m),
                _ => {} // tick_size_change
            }
        }
        if !self.resting.is_empty() {
            self.check_book_crosses();
        }
    }

    /// A trade printed. Would it have hit one of our resting bids?
    /// Polymarket matches a buyer of Up with a seller of Up, OR with a buyer
    /// of Down (together they pay $1 for a new Up+Down pair). So our Up bid
    /// at P would have been hit by:
    ///   - a taker SELLING Up at P or below (we're 1c above the old best
    ///     bid, so we'd have been first in line), or
    ///   - a taker BUYING Down at 1 - P or above.
    fn on_trade(&mut self, m: &Value) {
        let Some(&(window, traded)) = m["asset_id"].as_str().and_then(|a| self.tokens.get(a)) else { return };
        if !self.windows[&window].ready() { return; }
        let num = |k: &str| m[k].as_str().and_then(|s| s.parse::<f64>().ok());
        let (Some(price), Some(mut size)) = (num("price"), num("size")) else { return };
        let side = m["side"].as_str().unwrap_or("");
        let mut fills = Vec::new();
        for (i, r) in self.resting.iter().enumerate() {
            if r.window != window || !r.checked || self.now < r.live_from || r.remaining <= 0.0 || size <= 0.0 {
                continue;
            }
            let hits = if r.outcome == traded {
                side == "SELL" && price <= r.price + 1e-9
            } else {
                side == "BUY" && price >= 1.0 - r.price - 1e-9
            };
            if hits {
                let n = size.min(r.remaining);
                size -= n;
                fills.push((i, n));
            }
        }
        self.apply_maker_fills(fills);
    }

    /// Someone offered our outcome at or below our bid. In the recording
    /// that offer just rests in the book; with our bid there, it would have
    /// traded with us. Also: an order that's just arrived and would cross
    /// is rejected (post-only).
    fn check_book_crosses(&mut self) {
        let mut fills = Vec::new();
        for (i, r) in self.resting.iter_mut().enumerate() {
            if self.now < r.live_from || r.remaining <= 0.0 {
                continue;
            }
            let Some(w) = self.windows.get(&r.window) else { continue };
            if !w.ready() { continue; }
            let book = w.book(r.outcome);
            let crossing: f64 = book.asks.range(..=to_ticks(r.price)).map(|(_, s)| s).sum();
            if !r.checked {
                r.checked = true;
                if crossing > 0.0 {
                    r.remaining = 0.0; // post-only: would have traded at once
                }
                continue;
            }
            if crossing > 0.0 {
                fills.push((i, crossing.min(r.remaining)));
            }
        }
        // After a cross the order is done: the resting ask stays in the
        // recorded book, so counting it again would fill us twice.
        let done: Vec<usize> = fills.iter().map(|(i, _)| *i).collect();
        self.apply_maker_fills(fills);
        for i in done {
            self.resting[i].remaining = 0.0;
        }
    }

    fn apply_maker_fills(&mut self, fills: Vec<(usize, f64)>) {
        for (i, n) in fills {
            let r = &mut self.resting[i];
            r.remaining -= n;
            let (window, outcome, price) = (r.window, r.outcome, r.price);
            if let Some(f) = self.paper.fill_maker(self.now, window, outcome, price, n, self.cfg.maker_fee_rate) {
                if self.cfg.verbose {
                    println!("{} MAKER  {:?} {} @ {:.3}", self.now, f.outcome, f.shares, f.avg_price);
                }
            }
        }
    }

    fn book_mut(&mut self, token: Option<&str>) -> Option<&mut PmBook> {
        let &(start, outcome) = self.tokens.get(token?)?;
        let w = self.windows.get_mut(&start)?;
        Some(match outcome {
            Outcome::Up => &mut w.up,
            Outcome::Down => &mut w.down,
        })
    }

    fn on_market(&mut self, d: &Value) {
        let (Some(start), Some(end)) = (d["start"].as_u64(), d["end"].as_u64()) else { return };
        let up = d["up_token"].as_str().unwrap_or("").to_string();
        let down = d["down_token"].as_str().unwrap_or("").to_string();
        self.tokens.insert(up.clone(), (start, Outcome::Up));
        self.tokens.insert(down.clone(), (start, Outcome::Down));
        let w = self.windows.entry(start).or_default();
        (w.start, w.end, w.up_token, w.down_token) = (start, end, up, down);
    }

    /// The configured window in progress, including periods without inputs.
    fn active_window(&self) -> Option<&Window> {
        let sec = self.now / NS;
        let (first, last) = (self.cfg.first_window, self.cfg.last_window);
        self.windows.values().find(|w| {
            w.start <= sec
                && sec < w.end
                && w.start >= first
                && (last == 0 || w.start <= last)
        })
    }

    fn evaluate(&mut self) -> Result<(), Error> {
        let Some(w) = self.active_window() else { return Ok(()) };
        let Some(spot) = self.spot else {
            self.exclusions.missing_spot += 1;
            return Ok(());
        };
        if !self.fresh_spot() {
            self.exclusions.stale_spot += 1;
            return Ok(());
        }
        if !w.ready() {
            self.exclusions.missing_book += 1;
            return Ok(());
        }
        let Some(open) = w.reference(self.avg_rule) else {
            self.exclusions.missing_reference += 1;
            return Ok(());
        };
        let seconds_left = (w.end * NS).saturating_sub(self.now) as f64 / NS as f64;
        let sigma = self.vol.sigma();
        let p_up = if self.avg_rule {
            // Inside the last minute, part of the final average is known.
            let partial = average(&self.seconds, w.end - AVG_S, self.now / NS + 1, 1);
            model::prob_up_avg(spot, open, sigma, seconds_left, AVG_S as f64, partial)
        } else {
            model::prob_up(spot, open, sigma, seconds_left)
        };
        let quote = |b: &PmBook| Quote { bid: b.best_bid(), ask: b.best_ask(), ask_size: b.best_ask_size() };
        let view = View {
            window_start: w.start,
            seconds_left,
            spot,
            open,
            sigma,
            p_up,
            up: quote(&w.up),
            down: quote(&w.down),
            held_up: self.paper.held(w.start, Outcome::Up),
            held_down: self.paper.held(w.start, Outcome::Down),
            coming_up: self.coming(w.start, Outcome::Up),
            coming_down: self.coming(w.start, Outcome::Down),
            cash: self.paper.cash - self.reserved(),
        };
        let market = w.up.mid();
        let start = w.start;
        // Build the CSV row now, while `w` (borrowed from self.windows) is
        // in hand; write it below, once we're done with `w`.
        let row = self.export.is_some().then(|| {
            let f = |x: Option<f64>| x.map_or(String::new(), |v| format!("{v}"));
            let best_size = |m: &std::collections::BTreeMap<i64, f64>, last: bool| {
                let v = if last { m.values().next_back() } else { m.values().next() };
                v.map_or(String::new(), |s| format!("{s}"))
            };
            format!(
                "{},{},{:.3},{},{},{:e},{:.5},{},{},{},{},{},{}",
                self.now, start, seconds_left, spot, open, sigma, p_up,
                f(view.up.bid), f(view.up.ask), best_size(&w.up.bids, true), best_size(&w.up.asks, false),
                f(view.down.bid), f(view.down.ask)
            )
        });
        if let (Some(out), Some(row)) = (self.export.as_mut(), row) {
            writeln!(out, "{row}")?;
        }
        self.windows.get_mut(&start).expect("exists").forecasts.push((p_up, market));

        let due = self.now.checked_add(self.cfg.latency_ms * 1_000_000)
            .ok_or("order deadline overflows nanoseconds")?;
        // A decision replaces all of our resting orders in this window: the
        // old ones are canceled, which takes effect after the latency.
        for r in self.resting.iter_mut().filter(|r| r.window == start) {
            r.dead_from = r.dead_from.min(due);
        }
        // With no latency the cancel has already arrived.
        self.resting.retain(|r| r.dead_from > self.now);
        for intent in self.strat.decide(&view) {
            if self.cfg.verbose {
                println!(
                    "{} DECIDE {:?} {} @<= {:.3}  (p_up {:.3}, up {:?}/{:?}, {:.0}s left, spot-open {:+.1})",
                    self.now, intent.outcome, intent.shares, intent.limit, p_up, view.up.bid, view.up.ask,
                    seconds_left, spot - open
                );
            }
            let Some(shares) = self.allowed(start, &intent) else { continue };
            if intent.maker {
                self.resting.push(Resting {
                    live_from: due,
                    dead_from: u64::MAX,
                    window: start,
                    outcome: intent.outcome,
                    price: intent.limit,
                    remaining: shares,
                    checked: false,
                });
            } else {
                self.pending.push(Pending { due, window: start, intent: Intent { shares, ..intent } });
            }
        }
        Ok(())
    }

    /// Shares ordered and not yet filled. Added up from the live orders each
    /// time, so there is no running total to drift.
    fn coming(&self, window: u64, outcome: Outcome) -> f64 {
        let taking = self.pending.iter()
            .filter(|p| p.window == window && p.intent.outcome == outcome)
            .fold(0.0, |sum, p| sum + p.intent.shares);
        self.resting.iter()
            .filter(|r| r.window == window && r.outcome == outcome)
            .fold(taking, |sum, r| sum + r.remaining)
    }

    /// Cash that unfilled orders could still cost, at their worst prices.
    fn reserved(&self) -> f64 {
        let taking = self.pending.iter()
            .fold(0.0, |sum, p| sum + p.intent.shares * self.worst_cost(p.intent.limit, false));
        self.resting.iter().fold(taking, |sum, r| sum + r.remaining * self.worst_cost(r.price, true))
    }

    /// The most one share can cost, fee included, at any price this order
    /// accepts. price + fee * price * (1 - price) rises with price (for fee
    /// rates up to 1), so that is at the limit.
    fn worst_cost(&self, limit: f64, maker: bool) -> f64 {
        let (price, rate) = if maker {
            (limit, self.cfg.maker_fee_rate)
        } else {
            (limit + 1e-9, self.cfg.fee_rate) // `Paper::buy`'s price tolerance
        };
        let price = price.clamp(0.0, 1.0);
        price + rate * price * (1.0 - price)
    }

    /// How many of the shares a strategy asked for may be ordered: within
    /// `max_shares` (the excess is counted) and within unreserved cash.
    fn allowed(&mut self, window: u64, i: &Intent) -> Option<f64> {
        let valid_limit = i.limit.is_finite() && (!i.maker || (0.0..=1.0).contains(&i.limit));
        if !valid_limit || !i.shares.is_finite() || i.shares <= 0.0 {
            return None;
        }
        let mut shares = i.shares;
        let room = self.cfg.max_shares - self.paper.held(window, i.outcome) - self.coming(window, i.outcome);
        if shares > room + 1e-9 {
            shares = whole_cents(room);
            self.trimmed_shares += i.shares - shares;
        }
        let cost = self.worst_cost(i.limit, i.maker);
        // The margin covers float rounding, so a fill can't overdraw.
        let free = (self.paper.cash - self.reserved() - 1e-9).max(0.0);
        if shares * cost > free {
            shares = whole_cents(free / cost);
        }
        (shares > 0.0).then_some(shares)
    }

    fn fill_due_orders(&mut self) {
        // Pending orders are in the order they were made, and all share the
        // same delay, so the due ones are always at the front.
        let n = self.pending.iter().take_while(|p| p.due <= self.now).count();
        for p in self.pending.drain(..n).collect::<Vec<_>>() {
            let Some(w) = self.windows.get(&p.window) else { continue };
            if !w.ready() || self.now >= w.end * NS {
                continue; // too late: the window closed while the order was "in flight"
            }
            let i = &p.intent;
            if let Some(f) = self.paper.buy(self.now, p.window, i.outcome, w.book(i.outcome), i.shares, i.limit) {
                if self.cfg.verbose {
                    println!("{} FILL   {:?} {} @ {:.3} fee {:.3}", self.now, f.outcome, f.shares, f.avg_price, f.fee);
                }
            }
        }
    }

    /// End of data: settle what is still open and score the forecasts.
    pub fn finish(mut self) -> Result<Report, Error> {
        if let Some(out) = self.export.as_mut() {
            out.flush()?;
        }
        let mut r = Report { exclusions: self.exclusions, name: self.cfg.name.clone(), start_cash: self.cfg.budget, ..Report::default() };
        let (mut model_sq, mut market_sq) = (0.0, 0.0);
        let filled: BTreeSet<u64> = self.paper.fills.iter().map(|f| f.window).collect();
        // Disputed markets already paid: no shares left, but in `open_cost`.
        let mut disputed_paid = BTreeSet::new();
        for (&start, w) in &self.windows {
            // Only a `market` event sets `end`; without one this entry is just
            // a result for a market we never saw.
            if w.end == 0 {
                r.unmatched += 1;
                continue;
            }
            let up_won = match w.status(self.avg_rule) {
                Status::Official(up_won) => up_won,
                Status::Estimated(up_won) => {
                    r.estimated += 1;
                    r.windows += 1;
                    let (paid, cost) = self.paper.settle(start, up_won);
                    r.est_pnl += paid - cost;
                    continue;
                }
                // Unsettled shares stay in `open_cost`. If the first result
                // was already paid, so does what those shares cost.
                Status::Conflicting => {
                    r.conflicting += 1;
                    r.open_cost += w.paid_cost;
                    r.conflict_paid += w.paid;
                    if w.paid_cost > 0.0 {
                        disputed_paid.insert(start);
                    }
                    continue;
                }
                Status::Unknown => {
                    r.unknown += 1;
                    continue;
                }
            };
            // Official from here on: the only results that are scored.
            r.official += 1;
            r.windows += 1;
            if let Some(proxy) = w.proxy(self.avg_rule) {
                r.proxy_checked += 1;
                r.proxy_agreed += (proxy == up_won) as u32;
            }
            // Includes shares bought after the result had already arrived.
            let (paid, cost) = self.paper.settle(start, up_won);
            r.pnl += (w.paid - w.paid_cost) + (paid - cost);
            r.traded_windows += filled.contains(&start) as u32;
            let y = if up_won { 1.0 } else { 0.0 };
            for &(model, market) in &w.forecasts {
                if let Some(m) = market {
                    model_sq += (model - y) * (model - y);
                    market_sq += (m - y) * (m - y);
                    r.forecasts += 1;
                }
            }
        }
        disputed_paid.extend(self.paper.open_windows());
        r.unsettled = disputed_paid.len() as u32;
        r.open_cost += self.paper.open_cost();
        r.trimmed_shares = self.trimmed_shares;
        if r.forecasts > 0 {
            r.brier_model = model_sq / r.forecasts as f64;
            r.brier_market = market_sq / r.forecasts as f64;
        }
        r.fills = self.paper.fills.len() as u32;
        r.fees = self.paper.fees;
        r.end_cash = self.paper.cash;
        Ok(r)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SpotSource {
    Coinbase,
    Kraken,
    Mean,
}

/// The JSON inside a websocket message, if the sim cares about this event.
pub fn parse_message(ev: &Event) -> Result<Option<Value>, Error> {
    super::validate::message(ev).map_err(|reason| {
        format!("malformed=1 conn={} ts_ns={} aborted: {reason}", ev.conn, ev.ts).into()
    })
}

/// Round down to the hundredth of a share that `Paper` trades in, forgiving
/// float error.
fn whole_cents(shares: f64) -> f64 {
    ((shares * 100.0 + 1e-7).floor() / 100.0).max(0.0)
}

/// Average of the per-second prices in [from, to), if there are at least
/// `min` of them.
fn average(seconds: &VecDeque<(u64, f64)>, from: u64, to: u64, min: usize) -> Option<f64> {
    let (sum, n) = seconds.iter().filter(|(s, _)| *s >= from && *s < to).fold((0.0, 0), |(a, n), (_, m)| (a + m, n + 1));
    (n >= min && n > 0).then(|| sum / n as f64)
}

/// What a backtest found.
#[derive(Default, Debug)]
pub struct Report {
    pub exclusions: Exclusions,
    pub name: String,
    #[allow(dead_code)] // tests check the cash identity with it
    pub start_cash: f64,
    /// Cash at the end, after official and estimated payouts. Always
    /// `start_cash + pnl + est_pnl - open_cost + conflict_paid`.
    pub end_cash: f64,
    /// Payout minus cost (fees included) over markets with an official result.
    pub pnl: f64,
    /// The same over estimated markets: a guess, never part of `pnl`.
    pub est_pnl: f64,
    /// Paid for shares in conflicting or unknown markets. Not a profit or loss.
    pub open_cost: f64,
    /// Cash paid out on a first result that a later one disputed.
    pub conflict_paid: f64,
    /// Shares strategies asked for beyond `max_shares`.
    pub trimmed_shares: f64,
    /// `fills` and `fees` cover every trade, whatever its market's status.
    pub fills: u32,
    pub fees: f64,
    /// Official markets we traded in.
    pub traded_windows: u32,
    /// Markets with an official or estimated result.
    pub windows: u32,
    pub official: u32,
    pub estimated: u32,
    pub conflicting: u32,
    pub unknown: u32,
    /// Results for markets with no `market` event. Ignored.
    pub unmatched: u32,
    /// How often "Coinbase close >= open" matched the official result.
    pub proxy_checked: u32,
    pub proxy_agreed: u32,
    /// Markets with money in `open_cost`.
    pub unsettled: u32,
    /// Official markets only, as are `forecasts`.
    /// Brier score: the average of (forecast - outcome)^2. 0 is perfect,
    /// 0.25 is "always say 50%". Lower is better. Comparing the model with
    /// the market's own price shows whether the model knows anything the
    /// market doesn't.
    pub forecasts: u32,
    pub brier_model: f64,
    pub brier_market: f64,
}

impl Report {
    pub fn header() -> String {
        format!(
            "{:<22} {:>9} {:>6} {:>7} {:>8} {:>7} {:>7} {:>7} {:>9}",
            "config", "pnl $", "fills", "fees $", "windows", "traded", "brier", "market", "forecasts"
        )
    }

    pub fn row(&self) -> String {
        // With nothing scored, 0.0000 would read as a perfect forecast.
        let brier = |x: f64| if self.forecasts == 0 { "-".to_string() } else { format!("{x:.4}") };
        format!(
            "{:<22} {:>+9.2} {:>6} {:>7.2} {:>8} {:>7} {:>7} {:>7} {:>9}",
            self.name,
            self.pnl,
            self.fills,
            self.fees,
            self.windows,
            self.traded_windows,
            brier(self.brier_model),
            brier(self.brier_market),
            self.forecasts
        ) + &format!("  excluded(missing_spot={},stale_spot={},missing_book={}) ignored_deltas={} dropped_orders={} missing_reference={} crossed_books={}",
            self.exclusions.missing_spot, self.exclusions.stale_spot, self.exclusions.missing_book,
            self.exclusions.ignored_deltas, self.exclusions.dropped_orders, self.exclusions.missing_reference,
            self.exclusions.crossed_books)
            + &format!(" official={} estimated={} conflicting={} unknown={} unmatched={} est_pnl={:+.2} open_cost={:.2}",
                self.official, self.estimated, self.conflicting, self.unknown, self.unmatched,
                self.est_pnl, self.open_cost)
            + &format!(" trimmed_shares={:.2} conflict_paid={:.2}", self.trimmed_shares, self.conflict_paid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(sec: f64, conn: u64, kind: Kind) -> Event {
        Event { ts: (sec * NS as f64) as u64, conn, kind }
    }

    fn ticker(sec: f64, mid: f64) -> Event {
        let t = json!({ "type": "ticker", "best_bid": format!("{:.2}", mid - 0.005), "best_ask": format!("{:.2}", mid + 0.005) });
        ev(sec, COINBASE_CONN, Kind::WsIn(t.to_string()))
    }

    /// A tiny made-up session: BTC jumps $100 early in the window while
    /// Polymarket still offers Up at 40c, then the window settles Up.
    fn session() -> Vec<Event> {
        let book = json!([
            { "event_type": "book", "asset_id": "U", "bids": [{"price": "0.38", "size": "100"}], "asks": [{"price": "0.40", "size": "100"}] },
            { "event_type": "book", "asset_id": "D", "bids": [{"price": "0.58", "size": "100"}], "asks": [{"price": "0.62", "size": "100"}] },
        ]);
        let mut evs = vec![
            ev(999.0, 21, Kind::Other("market".into(), json!({ "start": 1000, "end": 1300, "up_token": "U", "down_token": "D" }))),
            ev(999.5, POLY_WS_CONN, Kind::WsIn(book.to_string())),
        ];
        // A quiet minute before the window: the reference average is 70,000.
        evs.extend((940..1000).map(|s| ticker(s as f64 + 0.1, 70_000.0)));
        evs.extend([
            ticker(1000.5, 70_000.0),
            ticker(1100.0, 70_100.0),
            ticker(1101.0, 70_100.0),
            ticker(1301.0, 70_120.0),
        ]);
        // The last minute averages above 70,000 too (for the proxy result).
        evs.extend((1240..1302).map(|s| ticker(s as f64 + 0.2, 70_120.0)));
        evs.push(ev(1400.0, 21, Kind::Other("resolution".into(), json!({ "start": 1000, "up_won": true }))));
        evs.sort_by_key(|e| e.ts);
        evs
    }

    fn run(cfg: Config) -> Report {
        let mut sim = Sim::new(cfg).unwrap();
        for e in session() {
            sim.update(&e).unwrap();
        }
        sim.finish().unwrap()
    }

    fn assert_cash_identity(r: &Report) {
        let expected = r.start_cash + r.pnl + r.est_pnl - r.open_cost + r.conflict_paid;
        assert!((r.end_cash - expected).abs() < 1e-9, "{r:?}");
    }

    #[test]
    fn cash_identity_holds_across_every_status() {
        let mut sim = Sim::new(Config { max_shares: 10.0, ..Config::default() }).unwrap();
        for e in session() {
            sim.update(&e).unwrap();
        }
        // Give the sim one holding of each status, whatever the strategy did.
        let mut book = PmBook::default();
        book.apply_snapshot(&json!({"bids": [], "asks": [{"price": "0.50", "size": "100"}]}));
        for (start, up_won, conflicting, close) in
            [(2000, None, false, Some(2.0)), (3000, Some(true), true, Some(2.0)), (4000, None, false, None)]
        {
            let w = Window { start, end: start + 300, up_won, conflicting,
                             open_spot: Some(1.0), close_spot: close, ..Window::default() };
            sim.windows.insert(start, w);
            sim.paper.buy(0, start, Outcome::Up, &book, 10.0, 0.99).unwrap();
        }
        sim.avg_rule = false;
        sim.windows.get_mut(&1000).unwrap().up_won = Some(true);
        let r = sim.finish().unwrap();
        assert_eq!((r.official, r.estimated, r.conflicting, r.unknown, r.unsettled), (1, 1, 1, 1, 2), "{r:?}");
        let cost = 5.0 + 0.05 * 10.0 * 0.25;
        assert!((r.est_pnl - (10.0 - cost)).abs() < 1e-9, "{r:?}");
        assert!((r.open_cost - 2.0 * cost).abs() < 1e-9, "{r:?}");
        assert_cash_identity(&r);
    }

    #[test]
    fn buys_cheap_up_and_settles() {
        let r = run(Config { max_shares: 10.0, ..Config::default() });
        assert_eq!((r.windows, r.official, r.fills, r.traded_windows), (1, 1, 1, 1));
        // 10 shares at 40c, fee 0.05 * 10 * 0.4 * 0.6, each pays $1.
        let expected = 10.0 - 4.0 - 0.12;
        assert!((r.end_cash - r.start_cash - expected).abs() < 1e-9, "{r:?}");
        assert_eq!(r.proxy_agreed, 1);
        assert!((r.pnl - expected).abs() < 1e-9, "{r:?}");
        assert_cash_identity(&r);
    }

    #[test]
    fn maker_bids_fill_on_trades_and_pairs() {
        // Model says 50/50 (spot = reference). Up trades 38/42, so the maker
        // bids 39c for Up (11c under fair). Down trades 56/60: 57c is over
        // fair, so no Down bid.
        let mut evs = vec![
            ev(999.0, 21, Kind::Other("market".into(), json!({ "start": 1000, "end": 1300, "up_token": "U", "down_token": "D" }))),
            ev(999.5, POLY_WS_CONN, Kind::WsIn(json!([
                { "event_type": "book", "asset_id": "U", "bids": [{"price": "0.38", "size": "100"}], "asks": [{"price": "0.42", "size": "100"}] },
                { "event_type": "book", "asset_id": "D", "bids": [{"price": "0.56", "size": "100"}], "asks": [{"price": "0.60", "size": "100"}] },
            ]).to_string())),
        ];
        evs.extend((940..1000).map(|s| ticker(s as f64 + 0.1, 70_000.0)));
        let trade = |sec: f64, asset: &str, side: &str, price: &str, size: &str| {
            ev(sec, POLY_WS_CONN, Kind::WsIn(json!({ "event_type": "last_trade_price", "asset_id": asset,
                "side": side, "price": price, "size": size }).to_string()))
        };
        evs.extend([
            ticker(1000.5, 70_000.0),                // decide: bid Up 39c, live at 1000.6
            trade(1000.55, "U", "SELL", "0.38", "50"), // before our bid arrives: no fill
            trade(1000.8, "U", "SELL", "0.38", "4"),   // a seller: hits our 39c bid first
            trade(1000.9, "D", "BUY", "0.62", "3"),    // Down buyer at 62c >= 1 - 39c: pairs with us
            trade(1000.95, "D", "BUY", "0.60", "50"),  // 60c < 61c: matches someone else
            ev(1400.0, 21, Kind::Other("resolution".into(), json!({ "start": 1000, "up_won": true }))),
        ]);
        evs.sort_by_key(|e| e.ts);
        let cfg = Config { strategy: "fair_value_maker".into(), edge: 0.05, ..Config::default() };
        let mut sim = Sim::new(cfg).unwrap();
        for e in &evs {
            sim.update(e).unwrap();
        }
        let r = sim.finish().unwrap();
        assert_eq!(r.fills, 2, "{r:?}");
        // 7 shares at 39c, no maker fee, Up won: 7 * 0.61
        assert!((r.end_cash - r.start_cash - 7.0 * 0.61).abs() < 1e-9, "{r:?}");
        assert_cash_identity(&r); // maker fills
    }

    #[test]
    fn same_input_same_report() {
        assert_eq!(run(Config::default()).row(), run(Config::default()).row());
    }

    fn kraken(sec: f64, mid: f64) -> Event {
        let t = json!({ "channel": "ticker", "data": [{ "bid": mid - 0.005, "ask": mid + 0.005 }] });
        ev(sec, KRAKEN_CONN, Kind::WsIn(t.to_string()))
    }

    /// Both exchanges quote 70,000 for the reference minute, then BTC jumps
    /// to 70,100. Up is offered at 40c from t=1050, which the model sees as
    /// cheap. `coinbase_alive` / `kraken_alive`: does that feed keep ticking
    /// after the window opens, or go silent at 1000.5?
    fn two_feed_run(source: &str, coinbase_alive: bool, kraken_alive: bool) -> Report {
        let mut evs = vec![
            ev(999.0, 21, Kind::Other("market".into(), json!({ "start": 1000, "end": 1300, "up_token": "U", "down_token": "D" }))),
            ev(1050.0, POLY_WS_CONN, Kind::WsIn(json!([
                { "event_type": "book", "asset_id": "U", "bids": [{"price": "0.38", "size": "100"}], "asks": [{"price": "0.40", "size": "100"}] },
                { "event_type": "book", "asset_id": "D", "bids": [{"price": "0.58", "size": "100"}], "asks": [{"price": "0.62", "size": "100"}] },
            ]).to_string())),
        ];
        for s in 940..1000 {
            evs.push(ticker(s as f64 + 0.1, 70_000.0));
            evs.push(kraken(s as f64 + 0.2, 70_000.0));
        }
        evs.push(ticker(1000.5, 70_100.0));
        evs.push(kraken(1000.5, 70_100.0));
        for s in 1001..1100 {
            if coinbase_alive {
                evs.push(ticker(s as f64 + 0.1, 70_100.0));
            }
            if kraken_alive {
                evs.push(kraken(s as f64 + 0.2, 70_100.0));
            }
        }
        evs.sort_by_key(|e| e.ts);
        let mut sim = Sim::new(Config { spot_source: source.into(), ..Config::default() }).unwrap();
        for e in &evs {
            sim.update(e).unwrap();
        }
        sim.finish().unwrap()
    }

    #[test]
    fn a_live_feed_cannot_hide_a_dead_one() {
        // Control: with fresh prices the cheap Up gets bought.
        assert!(two_feed_run("coinbase", true, true).fills > 0);
        assert!(two_feed_run("mean", true, true).fills > 0);
        // Coinbase dies at 1000.5; Kraken keeps ticking. By 1050 the Coinbase
        // price is ~50 s old, so a Coinbase-priced strategy must sit out.
        assert_eq!(two_feed_run("coinbase", false, true).fills, 0);
        // A mean needs both halves fresh: either feed dying stops trading.
        assert_eq!(two_feed_run("mean", false, true).fills, 0);
        assert_eq!(two_feed_run("mean", true, false).fills, 0);
        // A Kraken-priced strategy doesn't care that Coinbase died.
        assert!(two_feed_run("kraken", false, true).fills > 0);
    }

    fn opening(strategy: &str) -> Sim {
        let mut sim = Sim::new(Config { strategy: strategy.into(), ..Config::default() }).unwrap();
        for e in session().iter().take_while(|e| e.ts < 1001 * NS) {
            sim.update(e).unwrap();
        }
        sim
    }

    #[test]
    fn disconnect_beats_arrival_and_recovery_needs_both_snapshots() {
        for boundary in [
            Kind::TcpClose("window rollover".into()), Kind::WsClose,
            Kind::Other("ws_open".into(), json!(101)),
            Kind::Other("feed_error".into(), json!("timeout")),
        ] {
            let mut sim = opening("always_up");
            assert_eq!(sim.pending.len(), 1);
            sim.update(&ev(1000.6, POLY_WS_CONN, boundary)).unwrap();
            assert_eq!(sim.exclusions.dropped_orders, 1);
            assert!(sim.paper.fills.is_empty());
            let delta = json!({"event_type":"price_change","price_changes":[
                {"asset_id":"U","side":"SELL","price":"0.1","size":"10"}]});
            sim.update(&ev(1001.0, POLY_WS_CONN, Kind::WsIn(delta.to_string()))).unwrap();
            assert_eq!(sim.exclusions.ignored_deltas, 1);
            assert!(sim.windows[&1000].up.asks.is_empty());
            let snapshot = |sec, id| ev(sec, POLY_WS_CONN, Kind::WsIn(json!({
                "event_type":"book", "asset_id":id, "bids":[],
                "asks":[{"price":"0.50","size":"10"}]
            }).to_string()));
            sim.update(&snapshot(1002.0, "U")).unwrap();
            assert!(sim.pending.is_empty());
            assert_eq!(sim.exclusions.missing_book, 2);
            sim.update(&snapshot(1003.0, "D")).unwrap();
            sim.update(&ev(1003.2, POLY_WS_CONN, Kind::WsIn("PONG".into()))).unwrap();
            assert_eq!(sim.paper.fills.len(), 1);
            assert_eq!(sim.paper.fills[0].avg_price, 0.5);
        }
    }

    fn poly(sec: f64, msg: Value) -> Event {
        ev(sec, POLY_WS_CONN, Kind::WsIn(msg.to_string()))
    }

    fn snapshot(token: &str, bid: &str, ask: &str) -> Value {
        json!({"event_type":"book","asset_id":token,
               "bids":[{"price":bid,"size":"10"}],"asks":[{"price":ask,"size":"10"}]})
    }

    #[test]
    fn crossed_snapshot_drops_pending_until_valid_snapshot() {
        let mut sim = opening("always_up");
        assert_eq!(sim.pending.len(), 1);
        sim.update(&poly(1000.55, snapshot("U", "0.41", "0.40"))).unwrap();
        assert!(sim.pending.is_empty());
        assert_eq!(sim.exclusions.dropped_orders, 1);
        assert!(!sim.windows[&1000].up.initialized);
        assert_eq!(sim.windows[&1000].down.best_bid(), Some(0.58));
        sim.update(&poly(1001.0, json!({"event_type":"price_change","price_changes":[
            {"asset_id":"U","side":"BUY","price":"0.41","size":"0"},
            {"asset_id":"D","side":"BUY","price":"0.59","size":"10"}
        ]}))).unwrap();
        assert_eq!(sim.exclusions.ignored_deltas, 1);
        assert_eq!(sim.exclusions.missing_book, 1);
        assert_eq!(sim.windows[&1000].down.best_bid(), Some(0.59));
        assert!(sim.windows[&1000].up.asks.is_empty());
        assert!(sim.pending.is_empty());
        assert!(sim.paper.fills.is_empty());
        sim.update(&poly(1002.0, snapshot("U", "0.38", "0.45"))).unwrap();
        sim.update(&ticker(1002.2, 70_000.0)).unwrap();
        assert_eq!(sim.paper.fills.len(), 1);
        assert_eq!(sim.paper.fills[0].avg_price, 0.45);
        let report = sim.finish().unwrap();
        assert!(report.row().contains("crossed_books=1"));
        assert_eq!(serde_json::to_value(report.exclusions).unwrap()["crossed_books"], 1);
    }

    #[test]
    fn crossed_batch_drops_maker_before_recovery_and_trade() {
        let mut sim = opening("fair_value_maker");
        assert_eq!(sim.resting.len(), 1);
        // Two changes to one outcome, ending at bid == ask. Even recovery
        // within the same message must not resurrect the old Up bid.
        sim.update(&poly(1000.7, json!([
            {"event_type":"price_change","price_changes":[
                {"asset_id":"D","side":"BUY","price":"0.60","size":"10"},
                {"asset_id":"D","side":"BUY","price":"0.62","size":"10"}]},
            snapshot("D", "0.58", "0.62"),
            {"event_type":"last_trade_price","asset_id":"D","side":"BUY","price":"0.62","size":"5"}
        ]))).unwrap();
        assert!(sim.windows[&1000].ready());
        assert!(sim.resting.is_empty());
        assert!(sim.paper.fills.is_empty());
        assert_eq!(sim.exclusions.dropped_orders, 1);
        assert!(sim.finish().unwrap().row().contains("crossed_books=1"));
    }

    #[test]
    fn a_filled_order_is_not_counted_as_dropped() {
        let mut sim = opening("fair_value_maker");
        sim.update(&poly(1000.7, json!([
            {"event_type":"last_trade_price","asset_id":"U","side":"SELL","price":"0.38","size":"1000"},
            snapshot("U", "0.41", "0.40")
        ]))).unwrap();
        assert_eq!(sim.paper.fills.len(), 1);
        assert!(sim.resting.is_empty());
        assert_eq!((sim.exclusions.crossed_books, sim.exclusions.dropped_orders), (1, 0));
    }

    #[test]
    fn transient_cross_and_cross_in_another_market_preserve_orders() {
        for strategy in ["always_up", "fair_value_maker"] {
            let mut sim = opening(strategy);
            sim.update(&ev(1000.51, 21, Kind::Other("market".into(), json!({
                "start":1300,"end":1600,"up_token":"X","down_token":"Y"
            })))).unwrap();
            sim.update(&poly(1000.55, json!([
                snapshot("X", "0.40", "0.40"),
                {"event_type":"price_change","price_changes":[
                    {"asset_id":"U","side":"SELL","price":"0.37","size":"10"},
                    {"asset_id":"U","side":"SELL","price":"0.37","size":"0"}]}
            ]))).unwrap();
            assert!(!sim.windows[&1300].up.initialized);
            assert!(sim.windows[&1000].ready());
            assert_eq!(sim.exclusions.dropped_orders, 0);
            sim.update(&poly(1000.7, json!({"event_type":"last_trade_price","asset_id":"U",
                "side":"SELL","price":"0.38","size":"5"}))).unwrap();
            assert_eq!(sim.paper.fills.len(), 1);
            assert!(sim.finish().unwrap().row().contains("crossed_books=1"));
        }
    }

    #[test]
    fn arrival_uses_valid_pre_event_depth() {
        let mut sim = opening("always_up");
        sim.update(&poly(1000.6, json!({"event_type":"price_change","price_changes":[
            {"asset_id":"U","side":"SELL","price":"0.37","size":"10"}
        ]}))).unwrap();
        assert_eq!(sim.paper.fills.len(), 1);
        assert_eq!(sim.paper.fills[0].avg_price, 0.40);
        assert!(!sim.windows[&1000].ready());
    }

    #[test]
    fn pongs_do_not_refresh_spot_or_invalidate_quiet_books() {
        let mut sim = opening("always_up");
        sim.update(&ev(1006.0, COINBASE_CONN, Kind::Other("pong".into(), Value::Null))).unwrap();
        assert_eq!(sim.exclusions.stale_spot, 1);
        assert_eq!(sim.exclusions.dropped_orders, 1);
        assert!(sim.paper.fills.is_empty());
        sim.update(&ticker(1007.0, 70_000.0)).unwrap();
        sim.update(&ev(1007.2, POLY_WS_CONN, Kind::WsIn("PONG".into()))).unwrap();
        assert_eq!(sim.paper.fills.len(), 1);
    }

    #[test]
    fn maker_orders_cannot_survive_a_data_gap() {
        for conn in [COINBASE_CONN, POLY_WS_CONN, 0] {
            let mut sim = opening("fair_value_maker");
            assert!(!sim.resting.is_empty());
            sim.update(&ev(1000.7, conn, Kind::Other("feed_error".into(), Value::Null))).unwrap();
            assert!(sim.resting.is_empty());
            let trade = json!({"event_type":"last_trade_price","asset_id":"U",
                               "price":"0.38","size":"5","side":"SELL"});
            sim.update(&ev(1000.8, POLY_WS_CONN, Kind::WsIn(trade.to_string()))).unwrap();
            assert!(sim.paper.fills.is_empty());
        }
    }

    #[test]
    fn stale_mean_cannot_seed_reference() {
        let mut sim = Sim::new(Config { spot_source: "mean".into(), ..Config::default() }).unwrap();
        sim.update(&kraken(990.0, 70_000.0)).unwrap();
        sim.update(&ticker(1000.0, 70_010.0)).unwrap();
        assert!(sim.seconds.is_empty());
        sim.update(&kraken(1000.1, 70_012.0)).unwrap();
        assert_eq!(sim.seconds.back(), Some(&(1000, 70_011.0)));
        sim.update(&ev(1000.2, KRAKEN_CONN, Kind::WsClose)).unwrap();
        sim.update(&ticker(1000.3, 70_100.0)).unwrap();
        assert!(!sim.fresh_spot());
    }

    #[test]
    fn malformed_inputs_abort_before_arrivals() {
        for (conn, raw) in [
            (POLY_WS_CONN, "{"),
            (POLY_WS_CONN, r#"{"event_type":"book","asset_id":"U","bids":[{"price":"0.5","size":"1"},{"price":"0.5","size":"2"}],"asks":[{"price":"0.4","size":"1"}]}"#),
            (POLY_WS_CONN, r#"{"event_type":"book","asset_id":"U","asks":[]}"#),
            (POLY_WS_CONN, r#"{"event_type":"price_change","price_changes":[{"asset_id":"U","side":"BUY","price":"2","size":"4"}]}"#),
            (COINBASE_CONN, r#"{"type":"ticker","best_bid":"NaN","best_ask":"1"}"#),
            (KRAKEN_CONN, r#"{"channel":"ticker","data":[{"bid":5,"ask":4}]}"#),
        ] {
            let mut sim = opening("always_up");
            let error = sim.update(&ev(1001.0, conn, Kind::WsIn(raw.into()))).unwrap_err();
            assert!(error.to_string().contains(&format!("malformed=1 conn={conn}")));
            assert!(sim.paper.fills.is_empty());
        }
    }

    #[test]
    fn export_propagates_row_and_flush_failures() {
        struct Broken { fail_write: bool }
        impl std::io::Write for Broken {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.fail_write { return Err(std::io::Error::other("row")); }
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> { Err(std::io::Error::other("flush")) }
        }
        let mut sim = opening("none");
        sim.export = Some(Box::new(Broken { fail_write: true }));
        assert_eq!(sim.update(&ticker(1001.0, 70_000.0)).unwrap_err().to_string(), "row");
        let mut sim = opening("none");
        sim.export_to(Box::new(Broken { fail_write: false })).unwrap();
        assert_eq!(sim.finish().unwrap_err().to_string(), "flush");
    }

    #[test]
    fn reject_event_time_overflow() {
        let mut sim = Sim::new(Config::default()).unwrap();
        let event = Event { ts: u64::MAX, conn: 0, kind: Kind::Timer };
        assert!(sim.update(&event).unwrap_err().to_string().contains("deadline"));
    }

    #[test]
    fn latency_can_miss_the_window() {
        // Orders take 10 minutes to "arrive": the window closes first.
        let r = run(Config { latency_ms: 600_000, ..Config::default() });
        assert_eq!(r.fills, 0);
    }

    /// Asks for whatever the test queued, one batch per evaluation.
    struct Scripted(std::rc::Rc<std::cell::RefCell<VecDeque<Vec<Intent>>>>);

    impl Strategy for Scripted {
        fn decide(&mut self, _: &View) -> Vec<Intent> {
            self.0.borrow_mut().pop_front().unwrap_or_default()
        }
    }

    fn up(shares: f64, limit: f64, maker: bool) -> Intent {
        Intent { outcome: Outcome::Up, shares, limit, maker }
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    /// One market (1000..1300) with 4 Up offered at 40c, and a strategy that
    /// sends `batches`. The first evaluation is at 1000.0.
    fn scripted(batches: Vec<Vec<Intent>>, budget: f64) -> Sim {
        let cfg = Config { model: "point".into(), budget, max_shares: 10.0, ..Config::default() };
        let mut sim = Sim::new(cfg).unwrap();
        sim.strat = Box::new(Scripted(std::rc::Rc::new(std::cell::RefCell::new(batches.into()))));
        sim.update(&ev(999.0, 21, Kind::Other("market".into(), json!({
            "start":1000,"end":1300,"up_token":"U","down_token":"D"})))).unwrap();
        let mut book = snapshot("U", "0.38", "0.40");
        book["asks"][0]["size"] = json!("4");
        sim.update(&poly(999.5, json!([book, snapshot("D", "0.58", "0.62")]))).unwrap();
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim
    }

    #[test]
    fn whatever_the_strategy_asks_the_limit_and_the_cash_hold() {
        // Two orders of 1000 in one decision: 10 go out, 1990 are trimmed.
        let sim = scripted(vec![vec![up(1000.0, 0.5, false), up(1000.0, 0.3, true)]], 1000.0);
        assert_eq!(sim.coming(1000, Outcome::Up), 10.0);
        assert_eq!(sim.trimmed_shares, 1990.0);
        // $5 covers 9.75 shares at a worst cost of 0.5 + 0.05 * 0.25 = 0.5125.
        // Short cash is not a limit breach, so nothing is counted as trimmed.
        let sim = scripted(vec![vec![up(10.0, 0.5, false)]], 5.0);
        assert_eq!(sim.coming(1000, Outcome::Up), 9.75);
        close(sim.reserved(), 9.75 * 0.5125);
        assert_eq!(sim.trimmed_shares, 0.0);
        // Nonsense asks for nothing.
        let bad = vec![up(f64::NAN, 0.5, false), up(-5.0, 0.5, false), up(5.0, f64::NAN, false), up(5.0, 1.5, true)];
        let sim = scripted(vec![bad], 1000.0);
        assert!(sim.pending.is_empty() && sim.resting.is_empty() && sim.trimmed_shares == 0.0);
    }

    #[test]
    fn reserved_cash_is_released_however_an_order_ends() {
        // Partial fill, for less than the limit: 4 of 10 at 40c.
        let mut sim = scripted(vec![vec![up(10.0, 0.5, false)]], 1000.0);
        close(sim.reserved(), 10.0 * 0.5125);
        sim.update(&ticker(1000.2, 70_000.0)).unwrap();
        assert_eq!((sim.paper.fills[0].shares, sim.reserved()), (4.0, 0.0));
        close(sim.paper.cash, 1000.0 - 4.0 * (0.4 + 0.05 * 0.24));

        // Cancel: still reserved until the cancel arrives at 1001.1.
        let mut sim = scripted(vec![vec![up(10.0, 0.3, true)], vec![]], 1000.0);
        close(sim.reserved(), 3.0);
        sim.update(&ticker(1001.0, 70_000.0)).unwrap();
        close(sim.reserved(), 3.0);
        sim.update(&ticker(1001.1, 70_000.0)).unwrap();
        assert_eq!(sim.reserved(), 0.0);

        // Post-only rejection: the bid would cross the 40c offer.
        let mut sim = scripted(vec![vec![up(10.0, 0.45, true)]], 1000.0);
        close(sim.reserved(), 4.5);
        sim.update(&poly(1000.2, snapshot("D", "0.58", "0.62"))).unwrap();
        assert_eq!(sim.reserved(), 0.0);

        // Book cross: 4 offered at the bid fill 4 of 10; the rest is done.
        let mut sim = scripted(vec![vec![up(10.0, 0.39, true)]], 1000.0);
        sim.update(&poly(1000.2, snapshot("D", "0.58", "0.62"))).unwrap();
        let mut lower = snapshot("U", "0.38", "0.39");
        lower["asks"][0]["size"] = json!("4");
        sim.update(&poly(1000.3, lower)).unwrap();
        assert_eq!((sim.paper.fills[0].shares, sim.reserved()), (4.0, 0.0));

        // Expiry: a resting bid and a taker still in flight at the close.
        for maker in [true, false] {
            let mut sim = scripted(vec![], 1000.0);
            sim.cfg.latency_ms = 600_000;
            sim.strat = Box::new(Scripted(std::rc::Rc::new(std::cell::RefCell::new(
                vec![vec![up(10.0, 0.3, maker)]].into()))));
            sim.update(&ticker(1001.0, 70_000.0)).unwrap();
            assert!(sim.reserved() > 0.0);
            sim.update(&ticker(1300.0, 70_000.0)).unwrap();
            assert_eq!(sim.reserved(), 0.0);
        }

        // Dropped in a data gap.
        for maker in [true, false] {
            let mut sim = scripted(vec![vec![up(10.0, 0.3, maker)]], 1000.0);
            assert!(sim.reserved() > 0.0);
            sim.update(&ev(1000.05, POLY_WS_CONN, Kind::WsClose)).unwrap();
            assert_eq!((sim.reserved(), sim.exclusions.dropped_orders), (0.0, 1));
        }
    }

    /// splitmix64: a tiny seeded generator, so failures repeat exactly.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) % n
        }
    }

    struct Random(Rng);

    impl Strategy for Random {
        fn decide(&mut self, _: &View) -> Vec<Intent> {
            let r = &mut self.0;
            (0..r.below(4)).map(|_| Intent {
                outcome: if r.below(2) == 0 { Outcome::Up } else { Outcome::Down },
                shares: (1 + r.below(3000)) as f64 / 97.0,
                limit: (20 + r.below(75)) as f64 / 100.0,
                maker: r.below(2) == 0,
            }).collect()
        }
    }

    /// AC8: random events and random orders, checked after every event.
    #[test]
    fn random_sessions_never_break_the_ledger() {
        const BUDGET: f64 = 40.0;
        let (mut fills, mut conflicts, mut trimmed, mut paid_disputes) = (0, 0, 0.0, 0.0);
        for seed in 0..60u64 {
            let mut r = Rng(seed);
            let cfg = Config { model: "point".into(), budget: BUDGET, max_shares: 25.0,
                               latency_ms: [0, 100, 2500][seed as usize % 3], maker_fee_rate: 0.02,
                               ..Config::default() };
            let mut sim = Sim::new(cfg).unwrap();
            sim.strat = Box::new(Random(Rng(seed ^ 0xabcd)));
            let mut ms = 1_200_000u64;
            for step in 0..3000 {
                ms += r.below(1000);
                let sec = ms as f64 / 1000.0;
                // Markets are five minutes long, one after another.
                let start = (ms / 1000) / 300 * 300;
                let token = format!("{}{start}", ["U", "D"][r.below(2) as usize]);
                let cents = |c: u64| format!("{:.2}", c as f64 / 100.0);
                let e = match r.below(20) {
                    0..=5 => ticker(sec, 70_000.0 + r.below(20) as f64),
                    6..=9 => {
                        let bid = 20 + r.below(50);
                        let mut book = snapshot(&token, &cents(bid), &cents(bid + r.below(20)));
                        book["asks"][0]["size"] = json!((1 + r.below(30)).to_string());
                        poly(sec, book)
                    }
                    10..=13 => poly(sec, json!({"event_type":"last_trade_price","asset_id":token,
                        "side":(["BUY","SELL"][r.below(2) as usize]),
                        "price":cents(5 + r.below(90)),"size":(1 + r.below(30)).to_string()})),
                    14 => ev(sec, 21, Kind::Other("resolution".into(), json!({
                        "start":start - 300 * r.below(3) + 300 * r.below(2), "up_won":r.below(2) == 0}))),
                    15 if r.below(5) == 0 => ev(sec, POLY_WS_CONN, Kind::WsClose),
                    _ => ev(sec, 21, Kind::Other("market".into(), json!({
                        "start":start,"end":start + 300,
                        "up_token":format!("U{start}"),"down_token":format!("D{start}")}))),
                };
                sim.update(&e).unwrap();

                let at = format!("seed {seed} step {step}");
                let (cash, reserved) = (sim.paper.cash, sim.reserved());
                assert!(cash >= 0.0 && reserved >= 0.0 && reserved <= cash + 1e-9, "{at}: {cash} {reserved}");
                let settled: f64 = sim.windows.values().map(|w| w.paid - w.paid_cost).sum();
                assert!((cash + sim.paper.open_cost() - BUDGET - settled).abs() < 1e-7, "{at}");
                for &w in sim.windows.keys() {
                    for o in [Outcome::Up, Outcome::Down] {
                        assert!(sim.paper.held(w, o) + sim.coming(w, o) <= 25.0 + 1e-6, "{at}");
                    }
                }
            }
            let report = sim.finish().unwrap();
            assert_cash_identity(&report);
            fills += report.fills;
            conflicts += report.conflicting;
            trimmed += report.trimmed_shares;
            paid_disputes += report.conflict_paid;
        }
        // Make sure the random sessions reach the cases that matter.
        assert!(fills > 500 && conflicts > 20 && trimmed > 0.0 && paid_disputes > 0.0,
                "{fills} {conflicts} {trimmed} {paid_disputes}");
    }
}

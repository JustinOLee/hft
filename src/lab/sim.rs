//! The lab's state machine: recorded events in, paper trades and a report out.
//!
//! Same rules as the trading state machine (sm.rs): it never reads the
//! clock, the network or random numbers. "Now" is the current event's
//! timestamp. So the same session + the same config gives the same result,
//! every time, and two configs can be compared fairly on identical data.
//!
//! For each event at `now`:
//!   1. play out everything that happened before `now`: orders and cancels
//!      arriving after their pretend delay (latency_ms), markets closing and
//!      the spot price going stale, each at its own time (see `advance`)
//!   2. invalidate disconnected sources, then do the same for what is due at
//!      exactly `now`, so a disconnect wins a tie with an arrival. If it is
//!      recorded behind other events of that instant, the replay says so
//!      before the first of them (see `boundary_ahead`)
//!   3. apply the event: spot price, order book, new market, or resolution
//!   4. once per `eval_ms`, ask the strategy what it wants
//!
//! Nothing changes a book between events, so an order's arrival is judged on
//! the books earlier events left. A quiet period delays decisions (the strategy
//! is only asked on an event), but not arrivals.
//!
//! Order of updates: Polymarket numbers them (pmbook.rs). Outdated ones are
//! ignored. After a skipped number the book is excluded until its next
//! snapshot and the market's orders are dropped, as for a crossed book.
//!
//! Depth: shares we have bought are not offered to us again (pmbook.rs).
//! Strategies see what is still available; the midpoint score, the crossed-book
//! check and the CSV export use the book as recorded.
//!
//! Queue: a resting bid fills from sellers in trade messages and from offers
//! at or below its price, and stays until filled or canceled. `maker_queue`
//! says who goes first. "front": we do. "back": every recorded bid at our price
//! or better does (at least the best bid's size), and only what sellers bring
//! beyond that reaches us. Neither is a bound on what would really happen.
//!
//! Fees: the run charges its own rates (assumptions.rs). What a `market`
//! record says about fees is only compared with them.
//!
//! Money: a market is paid out when its first official result is processed.
//! Every unfilled order counts toward `max_shares` and reserves cash, so
//! orders still on the way cannot overshoot a limit or spend the same dollar.
//!
//! Orders: what happened to each can be recorded (trace.rs). Off by default, and
//! nothing here reads it back.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::Value;

use crate::event::{Event, Kind};
use crate::lab::assumptions::{self, Fees};
use crate::lab::config::Config;
use crate::lab::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_WS_CONN};
use crate::lab::model;
use crate::lab::paper::Paper;
use crate::lab::pmbook::{self, to_cents, to_ticks, Applied, PmBook, Ticks};
use crate::lab::strategy::{self, Intent, Outcome, Quote, Strategy, View};
use crate::lab::trace::{Cause, EndReason, OrderEvent, OrderEventKind as Did, OrderId, RejectReason, Trace, TrimReason};
use crate::lab::vol::Vol;
use crate::Error;

const NS: u64 = 1_000_000_000;

/// A connection starting, ending or failing: what we knew through it is lost.
pub(super) fn is_boundary(ev: &Event) -> bool {
    matches!(ev.kind, Kind::TcpClose(_) | Kind::WsClose | Kind::TcpConnect | Kind::TcpOpen)
        || matches!(&ev.kind, Kind::Other(k, _) if k == "feed_error" || k == "ws_open")
}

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
    /// Whether the recorded fee agrees with ours: None until a `market` record
    /// says anything, and false for good after one disagrees.
    fee_agrees: Option<bool>,
}

/// How much we know about how a market ended (the bool is "Up won").
/// Money from these is never added together: see `Report`.
#[derive(Clone, Copy)]
pub(super) enum Status {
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

    fn book_mut(&mut self, o: Outcome) -> &mut PmBook {
        match o {
            Outcome::Up => &mut self.up,
            Outcome::Down => &mut self.down,
        }
    }
}

/// A taker order on its way to the exchange.
struct Pending {
    due: u64,
    /// The order in which the strategy listed it (see `next_arrival`).
    seq: u64,
    window: u64,
    intent: Intent,
}

impl Pending {
    fn id(&self) -> OrderId {
        order_id(self.seq, self.window, &self.intent)
    }

    fn ended(&self, trace: &mut Trace, ts: u64, reason: EndReason) {
        trace.add(ts, self.id(), Did::Ended { reason, left: to_cents(self.intent.shares) });
    }
}

fn order_id(order: u64, window: u64, i: &Intent) -> OrderId {
    // A taker's limit need not be a whole tick. The highest tick within it,
    // with the tolerance of `Paper::buy`, accepts the same prices.
    let price_ticks = if i.maker { to_ticks(i.limit) } else { ((i.limit + 1e-9) * 1000.0).floor() as Ticks };
    OrderId { order, window, outcome: i.outcome, maker: i.maker, price_ticks }
}

/// A maker order resting in the (simulated) book.
///
/// It reaches the exchange `latency_ms` after the decision, and a cancel
/// also takes `latency_ms` to arrive. In between it can be filled, even if
/// we've already decided it's a bad price: that's how quotes get "picked off".
struct Resting {
    live_from: u64,
    dead_from: u64,
    seq: u64,
    window: u64,
    outcome: Outcome,
    price: f64,
    /// Hundredths of a share still on order.
    remaining: i64,
    /// Hundredths of a share that others will buy before we do. Set on
    /// arrival, only reduced by sellers, and always 0 in the "front" queue.
    ahead: i64,
    /// Hundredths of the shares now offered at or below our price that have
    /// already gone to someone in a queue, so a later message cannot use them
    /// again. Shares we bought are not here: the book's `taken` covers them.
    counted: i64,
    /// Set on arrival, once it has passed the post-only check. Until then it
    /// is still on the way and nothing can fill it.
    live: bool,
}

impl Resting {
    fn id(&self) -> OrderId {
        OrderId { order: self.seq, window: self.window, outcome: self.outcome, maker: true,
                  price_ticks: to_ticks(self.price) }
    }

    /// A fully filled bid has already ended (see `fill_resting`).
    fn ended(&self, trace: &mut Trace, ts: u64, reason: EndReason) {
        if self.remaining > 0 {
            trace.add(ts, self.id(), Did::Ended { reason, left: self.remaining });
        }
    }
}

/// Something of ours reaching the exchange. The number is an index into
/// `pending` or `resting`.
#[derive(Clone, Copy)]
enum Arrival {
    Cancel(usize),
    Take(usize),
    Post(usize),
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
    /// Snapshots and changes ignored because the book was already as new.
    pub outdated_updates: u64,
    /// Times a skipped number or a new epoch made an outcome book untrusted.
    pub sequence_gaps: u64,
    /// Changes applied with no number to check. Not an exclusion, but how much
    /// of the input could have been outdated or missing unnoticed.
    pub unsequenced_updates: u64,
    /// What `dropped_orders` were, each in its state just before removal.
    pub order_drops: OrderDrops,
}

/// The three counts add up to `dropped_orders`. All are totals over every
/// removal, so not orders or shares exposed at any one time, and not a loss:
/// dropping an order from the replay says nothing about the exchange
/// canceling it.
#[derive(serde::Serialize, Default, Debug)]
pub struct OrderDrops {
    /// Taker orders still on the way.
    pub taker_pending: u64,
    /// Post-only bids still on the way, so never in the book.
    pub maker_pending: u64,
    /// Bids resting in the book, including any with a cancel still on the way.
    pub maker_live: u64,
    /// What was left unfilled on the `maker_live` bids, in hundredths of a share.
    pub maker_live_hundredths: u64,
    /// The sum above did not fit; `finish` fails instead of reporting it.
    #[serde(skip)]
    overflowed: bool,
}

impl Exclusions {
    fn drop_taker(&mut self) {
        self.dropped_orders += 1;
        self.order_drops.taker_pending += 1;
    }

    fn drop_maker(&mut self, r: &Resting) {
        // A fully filled bid is done, not dropped.
        if r.remaining == 0 { return; }
        self.dropped_orders += 1;
        let drops = &mut self.order_drops;
        if !r.live {
            drops.maker_pending += 1;
            return;
        }
        drops.maker_live += 1;
        match drops.maker_live_hundredths.checked_add(r.remaining.unsigned_abs()) {
            Some(sum) => drops.maker_live_hundredths = sum,
            None => drops.overflowed = true,
        }
    }
}

pub struct Sim {
    exclusions: Exclusions,
    cfg: Config,
    fees: Fees,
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
    /// Numbers orders in the order they were made.
    next_seq: u64,
    /// Taker orders whose market closed before they could arrive.
    late_orders: u64,
    /// Shares strategies asked for beyond `max_shares`, and did not get.
    trimmed_shares: f64,
    next_eval: u64,
    /// What happened to every order, if asked for. Written, never read.
    trace: Trace,
    /// (order number, shares) of every resting-order fill.
    #[cfg(test)]
    maker_log: Vec<(u64, f64)>,
    /// If set, every evaluation is also written here as a CSV row.
    export: Option<Box<dyn std::io::Write>>,
}

/// Column names for `hft lab export`.
pub const EXPORT_HEADER: &str =
    "ts_ns,window,secs_left,spot,reference,sigma,p_up,up_bid,up_ask,up_bid_size,up_ask_size,down_bid,down_ask";

impl Sim {
    pub fn new(cfg: Config) -> Result<Sim, Error> {
        cfg.validate()?;
        let fees = cfg.fees()?;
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
            paper: Paper::new(cfg.budget, fees.taker),
            cfg,
            fees,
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
            next_seq: 0,
            late_orders: 0,
            trimmed_shares: 0.0,
            next_eval: 0,
            trace: Trace::default(),
            export: None,
            #[cfg(test)]
            maker_log: Vec::new(),
        })
    }

    /// Write one CSV row per evaluation to `out` (header first).
    pub fn export_to(&mut self, mut out: Box<dyn std::io::Write>) -> Result<(), Error> {
        writeln!(out, "{EXPORT_HEADER}")?;
        self.export = Some(out);
        Ok(())
    }

    /// Keep a record of every order (trace.rs). Call before the first event.
    pub fn record_orders(&mut self) {
        self.trace.start();
    }

    /// Parse and apply one event. Commands use `MergedReader::replay`, which
    /// also handles boundaries recorded behind other events of their instant.
    #[cfg(test)]
    fn update(&mut self, ev: &Event) -> Result<(), Error> {
        let msg = parse_message(ev)?;
        self.update_parsed(ev, msg.as_ref())
    }

    /// Apply one event, given the message inside it (see `parse_message`). A
    /// sweep parses each message once and hands it to many simulators.
    pub(super) fn update_parsed(&mut self, ev: &Event, msg: Option<&Value>) -> Result<(), Error> {
        // With no latency an order is due at the event it was decided on, and
        // it arrives before the next one, even one with the same timestamp.
        self.advance(self.now);
        self.now = ev.ts;
        // Everything strictly before this event, on what earlier events left.
        self.advance(ev.ts.saturating_sub(1));
        // A connection boundary wins ties with simulated arrivals. An
        // interrupted order cannot resume with the next session's depth.
        if is_boundary(ev) {
            self.invalidate(ev.conn);
        }
        self.advance(ev.ts);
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

    /// Bring our orders up to time `t`: handle every arrival due by then, one
    /// at a time and each at its own time, then drop whatever ended by `t`.
    fn advance(&mut self, t: u64) {
        while let Some((due, _)) = self.next_arrival().filter(|&(due, _)| due <= t) {
            self.expire(due);
            // Expiry may have removed it, and moves the indexes.
            if let Some((_, arrival)) = self.next_arrival().filter(|&(d, _)| d == due) {
                self.arrive(due, arrival);
            }
        }
        self.expire(t);
    }

    /// The timeline of what is still on the way: the earliest first and, at the
    /// same instant, cancels before new orders, those in the order the
    /// strategy listed them.
    fn next_arrival(&self) -> Option<(u64, Arrival)> {
        let takers = self.pending.iter().enumerate()
            .map(|(i, p)| ((p.due, 1, p.seq), Arrival::Take(i)));
        let posts = self.resting.iter().enumerate()
            .filter(|(_, r)| !r.live)
            .map(|(i, r)| ((r.live_from, 1, r.seq), Arrival::Post(i)));
        let cancels = self.resting.iter().enumerate()
            .filter(|(_, r)| r.dead_from != u64::MAX)
            .map(|(i, r)| ((r.dead_from, 0, r.seq), Arrival::Cancel(i)));
        takers.chain(posts).chain(cancels).min_by_key(|a| a.0).map(|((due, ..), a)| (due, a))
    }

    /// One arrival at `due`. Each order leaves the list it waited in before the
    /// next arrival, which releases the cash reserved for it.
    fn arrive(&mut self, due: u64, arrival: Arrival) {
        match arrival {
            Arrival::Cancel(i) => {
                self.resting.remove(i).ended(&mut self.trace, due, EndReason::Cancelled);
            }
            Arrival::Take(i) => {
                let p = self.pending.remove(i);
                let Some(w) = self.windows.get_mut(&p.window).filter(|w| w.ready()) else {
                    p.ended(&mut self.trace, due, EndReason::DataGap);
                    return;
                };
                let mut left = to_cents(p.intent.shares);
                let mut reason = EndReason::Cancelled;
                let i = &p.intent;
                if let Some(f) = self.paper.buy(due, p.window, i.outcome, w.book_mut(i.outcome), i.shares, i.limit) {
                    if self.cfg.verbose {
                        println!("{due} FILL   {:?} {} @ {:.3} fee {:.3}", f.outcome, f.shares, f.avg_price, f.fee);
                    }
                    let hundredths = to_cents(f.shares);
                    left -= hundredths;
                    if left == 0 { reason = EndReason::Filled; }
                    self.trace.add(due, p.id(), Did::Fill { hundredths, price: f.avg_price, fee: f.fee, cause: Cause::Offer });
                }
                self.trace.add(due, p.id(), Did::Ended { reason, left });
            }
            // Post-only: an offer it could buy at once rejects it.
            Arrival::Post(i) => {
                let r = &self.resting[i];
                let (window, outcome, limit) = (r.window, r.outcome, to_ticks(r.price));
                let back = self.cfg.maker_queue == "back";
                let market = self.windows.get_mut(&window).filter(|w| w.ready());
                let no_book = market.is_none();
                let ahead = market.and_then(|w| {
                    let book = w.book_mut(outcome);
                    book.available_asks().next().is_none_or(|(t, _)| t > limit)
                        .then(|| if back { queue_ahead(book, limit) } else { 0 })
                });
                if let Some(ahead) = ahead {
                    self.resting[i].ahead = ahead;
                    self.resting[i].live = true;
                    self.trace.add(due, self.resting[i].id(), Did::Live { ahead });
                } else {
                    let r = self.resting.remove(i);
                    if no_book {
                        r.ended(&mut self.trace, due, EndReason::DataGap);
                    } else {
                        self.trace.add(due, r.id(), Did::Rejected { reason: RejectReason::WouldTrade });
                        r.ended(&mut self.trace, due, EndReason::Rejected);
                    }
                }
            }
        }
    }

    /// Drop the orders that cannot outlast time `t`: those of a market that has
    /// closed, and all of them once the spot price is stale. Whichever happened
    /// first counts.
    fn expire(&mut self, t: u64) {
        let age = self.cfg.max_spot_age_ms * 1_000_000;
        // The last instant at which the spot price is still fresh.
        let fresh_until = self.spot.map(|_| self.spot_ts.saturating_add(age));
        let stale = fresh_until.is_none_or(|u| t > u);
        let closed_by = fresh_until.map_or(t, |u| u.min(t));
        let windows = &self.windows;
        let open = |start: &u64| windows.get(start).is_none_or(|w| closed_by < w.end * NS);
        let closed_at = |start: &u64| windows[start].end * NS;
        let trace = &mut self.trace;
        self.resting.retain(|r| {
            let keep = open(&r.window);
            if !keep {
                let reason = if r.live { EndReason::MarketClosed } else { EndReason::Late };
                r.ended(trace, closed_at(&r.window), reason);
            }
            keep
        });
        // A taker still in flight when its market closes can never fill.
        let before = self.pending.len();
        self.pending.retain(|p| {
            let keep = open(&p.window);
            if !keep { p.ended(trace, closed_at(&p.window), EndReason::Late); }
            keep
        });
        self.late_orders += (before - self.pending.len()) as u64;
        if stale {
            self.discard_orders(fresh_until.map_or(t, |u| u + 1));
        }
    }

    /// Drop every order at time `ts`, for want of data.
    fn discard_orders(&mut self, ts: u64) {
        for p in self.pending.drain(..) {
            self.exclusions.drop_taker();
            p.ended(&mut self.trace, ts, EndReason::DataGap);
        }
        for r in self.resting.drain(..) {
            self.exclusions.drop_maker(&r);
            r.ended(&mut self.trace, ts, EndReason::DataGap);
        }
    }

    /// A connection is lost at `t`, but other events of that instant come
    /// first. Drop now the orders those events would otherwise let arrive or
    /// end at `t`: arriving, being canceled, or in a market that closes. All
    /// count as dropped, as they do when the boundary itself comes first.
    ///
    /// The books, live bids and orders due later wait for the boundary, so
    /// trades and snapshots recorded before it still count. `now` stays as it
    /// is, because no recorded event has been applied.
    pub(super) fn boundary_ahead(&mut self, t: u64, conn: u64) {
        // The connections whose loss makes `invalidate` or `expire` drop orders.
        let loses_orders = match conn {
            0 | POLY_WS_CONN => true,
            COINBASE_CONN => self.spot_source != SpotSource::Kraken,
            KRAKEN_CONN => self.spot_source != SpotSource::Coinbase,
            _ => false,
        };
        if !loses_orders { return; }
        self.advance(self.now); // with no latency: decided on the last event
        self.advance(t.saturating_sub(1));
        let windows = &self.windows;
        let open = |start: &u64| windows.get(start).is_none_or(|w| t < w.end * NS);
        let (drops, trace) = (&mut self.exclusions, &mut self.trace);
        self.pending.retain(|p| {
            let keep = p.due > t && open(&p.window);
            if !keep {
                drops.drop_taker();
                p.ended(trace, t, EndReason::DataGap);
            }
            keep
        });
        self.resting.retain(|r| {
            let keep = (r.live || r.live_from > t) && r.dead_from > t && open(&r.window);
            if !keep {
                drops.drop_maker(r);
                r.ended(trace, t, EndReason::DataGap);
            }
            keep
        });
    }

    fn invalidate(&mut self, conn: u64) {
        // Older feed_error records have conn=0 and cannot identify a source.
        if conn == 0 || conn == POLY_WS_CONN {
            for w in self.windows.values_mut() {
                w.up.reset();
                w.down.reset();
            }
            self.discard_orders(self.now);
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
    /// price levels can look crossed halfway through. A book that passes is
    /// trusted, so what we have taken is brought up to date with it here.
    ///
    /// Only the crossed book is reset (deltas are ignored until a snapshot).
    /// Orders on both outcomes of its window are dropped, because every fill
    /// needs both books, and an order must not wait out the gap.
    fn exclude_if_crossed(&mut self, token: Option<&str>) {
        let Some(&(window, _)) = token.and_then(|t| self.tokens.get(t)) else { return };
        let Some(book) = self.book_mut(token) else { return };
        if !book.is_crossed() {
            book.refresh_taken();
            return;
        }
        book.reset();
        self.exclusions.crossed_books += 1;
        self.drop_window(window, EndReason::CrossedBook);
    }

    /// Drop every order of a market because one of its books is not trusted.
    fn drop_window(&mut self, window: u64, reason: EndReason) {
        let (drops, trace, now) = (&mut self.exclusions, &mut self.trace, self.now);
        self.pending.retain(|p| {
            let keep = p.window != window;
            if !keep {
                drops.drop_taker();
                p.ended(trace, now, reason);
            }
            keep
        });
        self.resting.retain(|r| {
            let keep = r.window != window;
            if !keep {
                drops.drop_maker(r);
                r.ended(trace, now, reason);
            }
            keep
        });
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
        // A message is one object or a list of them.
        let msgs = match v {
            Value::Array(a) => a.iter().collect(),
            other => vec![other],
        };
        for m in msgs {
            match m["event_type"].as_str() {
                Some("book") => {
                    if let Some(book) = self.book_mut(m["asset_id"].as_str()) {
                        if book.apply_snapshot(m) == Applied::Outdated {
                            self.exclusions.outdated_updates += 1;
                        }
                    }
                    self.exclude_if_crossed(m["asset_id"].as_str());
                }
                Some("price_change") => {
                    let changes = m["price_changes"].as_array().expect("validated batch");
                    for c in changes {
                        let token = c["asset_id"].as_str();
                        let Some(applied) = self.book_mut(token).map(|b| b.apply_change(c)) else { continue };
                        match applied {
                            Applied::Yes => {}
                            Applied::Unchecked => self.exclusions.unsequenced_updates += 1,
                            Applied::Outdated => self.exclusions.outdated_updates += 1,
                            Applied::NoBook => self.exclusions.ignored_deltas += 1,
                            Applied::Gap => {
                                self.exclusions.sequence_gaps += 1;
                                let (window, _) = self.tokens[token.expect("has a book")];
                                self.drop_window(window, EndReason::DataGap);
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
            // A spent order is done, not waiting to be dropped by a later gap.
            self.resting.retain(|r| r.remaining > 0);
        }
    }

    /// A trade printed. Would it have hit one of our resting bids?
    /// Polymarket matches a buyer of Up with a seller of Up, OR with a buyer
    /// of Down (together they pay $1 for a new Up+Down pair). So our Up bid
    /// at P would have been hit by:
    ///   - a taker SELLING Up at P or below (we're 1c above the old best
    ///     bid, so we'd have been first in line), or
    ///   - a taker BUYING Down at 1 - P or above.
    ///
    /// This relies on a trade message coming before the book change it caused.
    /// If the change came first, a bid going live in between would join the
    /// shorter queue and then count the same trade again. In the one recording
    /// checked, the trade always came first (docs/tickets/P-05e-late-trades.md).
    fn on_trade(&mut self, m: &Value) {
        let Some(&(window, traded)) = m["asset_id"].as_str().and_then(|a| self.tokens.get(a)) else { return };
        if !self.windows[&window].ready() { return; }
        let num = |k: &str| m[k].as_str().and_then(|s| s.parse::<f64>().ok());
        let (Some(price), Some(size)) = (num("price"), num("size")) else { return };
        let mut size = to_cents(size);
        let side = m["side"].as_str().unwrap_or("");
        let mut fills = Vec::new();
        for (i, r) in self.resting.iter_mut().enumerate() {
            if r.window != window || !r.live || r.remaining == 0 || size == 0 {
                continue;
            }
            let hits = if r.outcome == traded {
                side == "SELL" && price <= r.price + 1e-9
            } else {
                side == "BUY" && price >= 1.0 - r.price - 1e-9
            };
            if hits {
                // Those ahead of us are served first, and what they buy is
                // not there for our other orders either.
                let used = size.min(r.ahead);
                r.ahead -= used;
                size -= used;
                if used > 0 {
                    self.trace.add(self.now, r.id(), Did::Queue { ahead: r.ahead, cause: Cause::Trade });
                }
                let n = size.min(r.remaining);
                size -= n;
                fills.push((i, n));
            }
        }
        // A printed trade, not an offer in the book: no ask depth is used.
        for (i, n) in fills {
            self.fill_resting(i, n, Cause::Trade);
        }
    }

    /// Someone offered our outcome at or below our bid. In the recording
    /// that offer just rests in the book; with our bid there, it would have
    /// traded with the buyers ahead of us and then with us. We see only shares
    /// we have not taken, and a fill takes them, so no later message or order
    /// can use them again. What we do not get stays on order.
    fn check_book_crosses(&mut self) {
        for i in 0..self.resting.len() {
            let r = &self.resting[i];
            if !r.live || r.remaining == 0 {
                continue;
            }
            let (window, outcome, limit) = (r.window, r.outcome, to_ticks(r.price));
            let Some(w) = self.windows.get_mut(&window) else { continue };
            if !w.ready() { continue; }
            let crossing = offered_cents(w.book_mut(outcome), limit);
            let r = &mut self.resting[i];
            // The refresh rule of `PmBook::refresh_taken`: an offer that
            // shrank is assumed to have lost shares already counted.
            r.counted = r.counted.min(crossing);
            let new = crossing - r.counted;
            let used = new.min(r.ahead);
            r.ahead -= used;
            r.counted += used;
            let (counted, before) = (r.counted, r.remaining);
            if used > 0 {
                self.trace.add(self.now, r.id(), Did::Queue { ahead: r.ahead, cause: Cause::Offer });
                self.count_for_others(i, used);
            }
            let want = (new - used).min(before);
            if want == 0 {
                continue;
            }
            let filled = self.fill_resting(i, want, Cause::Offer);
            let book = self.windows.get_mut(&window).expect("exists").book_mut(outcome);
            take_offered(book, limit, counted, filled);
        }
    }

    /// Order `i`'s queue used `used` offered shares. Our other orders that
    /// could have bought them must not count them for their own queues.
    fn count_for_others(&mut self, i: usize, used: i64) {
        let (window, outcome) = (self.resting[i].window, self.resting[i].outcome);
        let Some(w) = self.windows.get_mut(&window) else { return };
        let book = w.book_mut(outcome);
        for (j, r) in self.resting.iter_mut().enumerate() {
            if j != i && r.live && r.window == window && r.outcome == outcome {
                r.counted = (r.counted + used).min(offered_cents(book, to_ticks(r.price)));
            }
        }
    }

    /// `n` hundredths of a share of resting order `i` traded. Returns how
    /// many were paid for. Short of cash ends the order, which releases what
    /// it reserved.
    fn fill_resting(&mut self, i: usize, n: i64, cause: Cause) -> i64 {
        let r = &self.resting[i];
        let (window, outcome, price) = (r.window, r.outcome, r.price);
        #[cfg(test)]
        let seq = r.seq;
        let fill = self.paper.fill_maker(self.now, window, outcome, price, n, self.fees.maker);
        let filled = fill.as_ref().map_or(0, |f| to_cents(f.shares));
        let r = &mut self.resting[i];
        let left = r.remaining - filled;
        r.remaining = if filled < n { 0 } else { left };
        if let Some(f) = &fill {
            self.trace.add(self.now, r.id(), Did::Fill { hundredths: filled, price: f.avg_price, fee: f.fee, cause });
        }
        if r.remaining == 0 {
            let reason = if left > 0 { EndReason::OutOfCash } else { EndReason::Filled };
            self.trace.add(self.now, r.id(), Did::Ended { reason, left });
        }
        let Some(f) = fill else { return 0 };
        #[cfg(test)]
        self.maker_log.push((seq, f.shares));
        if self.cfg.verbose {
            println!("{} MAKER  {:?} {} @ {:.3}", self.now, f.outcome, f.shares, f.avg_price);
        }
        filled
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
        let agrees = self.fees.recorded_agrees(d);
        let w = self.windows.entry(start).or_default();
        (w.start, w.end, w.up_token, w.down_token) = (start, end, up, down);
        // Silence never erases evidence, and agreement never erases a mismatch.
        w.fee_agrees = w.fee_agrees.into_iter().chain(agrees).reduce(|a, b| a && b);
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
        // What a strategy sees: asks we have already bought are gone.
        let quote = |b: &PmBook| {
            let ask = b.best_available_ask();
            Quote { bid: b.best_bid(), ask: ask.map(|a| a.0), ask_size: ask.map_or(0.0, |a| a.1) }
        };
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
                f(view.up.bid), f(w.up.best_ask()), best_size(&w.up.bids, true), best_size(&w.up.asks, false),
                f(view.down.bid), f(w.down.best_ask())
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
            if r.dead_from == u64::MAX {
                self.trace.add(self.now, r.id(), Did::CancelSent { due_ns: due });
            }
            r.dead_from = r.dead_from.min(due);
        }
        // With no latency the cancel has already arrived.
        let (trace, now) = (&mut self.trace, self.now);
        self.resting.retain(|r| {
            let keep = r.dead_from > now;
            if !keep { r.ended(trace, now, EndReason::Cancelled); }
            keep
        });
        for intent in self.strat.decide(&view) {
            if self.cfg.verbose {
                println!(
                    "{} DECIDE {:?} {} @<= {:.3}  (p_up {:.3}, up {:?}/{:?}, {:.0}s left, spot-open {:+.1})",
                    self.now, intent.outcome, intent.shares, intent.limit, p_up, view.up.bid, view.up.ask,
                    seconds_left, spot - open
                );
            }
            // Refused orders use up a number too, so the record can name them.
            self.next_seq += 1;
            let seq = self.next_seq;
            let id = order_id(seq, start, &intent);
            self.trace.add(self.now, id, Did::Decided { hundredths: to_cents(intent.shares).max(0), p_up });
            // Resting orders are whole hundredths; dust is not ordered.
            let allowed = self.allowed(id, &intent)
                .and_then(|s| if intent.maker && to_cents(s) == 0 { Err((RejectReason::TooSmall, s)) } else { Ok(s) });
            let shares = match allowed {
                Ok(shares) => shares,
                Err((reason, unsent)) => {
                    let left = to_cents(unsent).max(0);
                    self.trace.add(self.now, id, Did::Rejected { reason });
                    self.trace.add(self.now, id, Did::Ended { reason: EndReason::Rejected, left });
                    continue;
                }
            };
            if intent.maker {
                let remaining = to_cents(shares);
                self.resting.push(Resting {
                    live_from: due,
                    dead_from: u64::MAX,
                    seq,
                    window: start,
                    outcome: intent.outcome,
                    price: intent.limit,
                    remaining,
                    ahead: 0,
                    counted: 0,
                    live: false,
                });
            } else {
                self.pending.push(Pending { due, seq, window: start, intent: Intent { shares, ..intent } });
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
            .fold(taking, |sum, r| sum + r.remaining as f64 / 100.0)
    }

    /// Cash that unfilled orders could still cost, at their worst prices.
    fn reserved(&self) -> f64 {
        let taking = self.pending.iter()
            .fold(0.0, |sum, p| sum + p.intent.shares * self.worst_cost(p.intent.limit, false));
        self.resting.iter().fold(taking, |sum, r| sum + r.remaining as f64 / 100.0 * self.worst_cost(r.price, true))
    }

    /// The most one share can cost, fee included, at any price this order
    /// accepts. price + fee * price * (1 - price) rises with price (for fee
    /// rates up to 1), so that is at the limit.
    fn worst_cost(&self, limit: f64, maker: bool) -> f64 {
        let (price, rate) = if maker {
            (limit, self.fees.maker)
        } else {
            (limit + 1e-9, self.fees.taker) // `Paper::buy`'s price tolerance
        };
        let price = price.clamp(0.0, 1.0);
        price + rate * price * (1.0 - price)
    }

    /// How many of the shares a strategy asked for may be ordered: within
    /// `max_shares` (the excess is counted) and within unreserved cash. If none,
    /// why, and the shares it was still for when refused.
    fn allowed(&mut self, id: OrderId, i: &Intent) -> Result<f64, (RejectReason, f64)> {
        let valid_limit = i.limit.is_finite() && (!i.maker || (0.0..=1.0).contains(&i.limit));
        if !valid_limit || !i.shares.is_finite() || i.shares <= 0.0 {
            return Err((RejectReason::Invalid, i.shares));
        }
        let mut shares = i.shares;
        let room = self.cfg.max_shares - self.paper.held(id.window, i.outcome) - self.coming(id.window, i.outcome);
        if shares > room + 1e-9 {
            shares = whole_cents(room);
            self.trimmed_shares += i.shares - shares;
            if shares <= 0.0 { return Err((RejectReason::ShareLimit, i.shares)); }
            self.trimmed(id, i.shares, shares, TrimReason::ShareLimit);
        }
        let cost = self.worst_cost(i.limit, i.maker);
        // The margin covers float rounding, so a fill can't overdraw.
        let free = (self.paper.cash - self.reserved() - 1e-9).max(0.0);
        if shares * cost > free {
            let before = shares;
            shares = whole_cents(free / cost);
            if shares <= 0.0 { return Err((RejectReason::Cash, before)); }
            self.trimmed(id, before, shares, TrimReason::Cash);
        }
        Ok(shares)
    }

    /// Record a cut, unless it only removed a fraction of a hundredth.
    fn trimmed(&mut self, id: OrderId, from: f64, to: f64, reason: TrimReason) {
        let hundredths = to_cents(to);
        if hundredths < to_cents(from) {
            self.trace.add(self.now, id, Did::Trimmed { hundredths, reason });
        }
    }

    /// Every announced market: start and end in unix seconds, and how it
    /// stands. Ask after the replay, before `finish`.
    pub(super) fn markets(&self) -> Vec<(u64, u64, Status)> {
        self.windows.values().filter(|w| w.end != 0)
            .map(|w| (w.start, w.end, w.status(self.avg_rule)))
            .collect()
    }

    /// End of data: settle what is still open and score the forecasts.
    pub fn finish(self) -> Result<Report, Error> {
        Ok(self.finish_with_orders()?.0)
    }

    /// `finish`, and the record of every order: empty without `record_orders`.
    pub fn finish_with_orders(mut self) -> Result<(Report, Vec<OrderEvent>), Error> {
        // Only orders with no latency can still be due by the last event.
        self.advance(self.now);
        for p in &self.pending {
            p.ended(&mut self.trace, self.now, EndReason::EndOfData);
        }
        for r in &self.resting {
            r.ended(&mut self.trace, self.now, EndReason::EndOfData);
        }
        if self.exclusions.order_drops.overflowed {
            return Err("dropped live bid shares overflow".into());
        }
        if let Some(out) = self.export.as_mut() {
            out.flush()?;
        }
        let mut r = Report { exclusions: self.exclusions, name: self.cfg.name.clone(), maker_queue: self.cfg.maker_queue.clone(),
                             start_cash: self.cfg.budget, fees_label: self.fees.label(), ..Report::default() };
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
            // Only markets the run was limited to: a fee change is handled by
            // splitting a session with first_window / last_window.
            let (first, last) = (self.cfg.first_window, self.cfg.last_window);
            if start >= first && (last == 0 || start <= last) {
                match w.fee_agrees {
                    Some(true) => r.fee_confirmed += 1,
                    Some(false) => r.fee_mismatch += 1,
                    None => r.fee_without_evidence += 1,
                }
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
        // Still on the way: the data does not show they would have failed, so
        // they are neither filled nor dropped.
        r.late_orders = self.late_orders + self.pending.len() as u64;
        r.depth_blocked = self.paper.depth_blocked();
        if r.forecasts > 0 {
            r.brier_model = model_sq / r.forecasts as f64;
            r.brier_market = market_sq / r.forecasts as f64;
        }
        r.fills = self.paper.fills.len() as u32;
        r.fees = self.paper.fees;
        r.end_cash = self.paper.cash;
        Ok((r, self.trace.events()))
    }
}

/// The "back" queue a bid joins, in hundredths: every recorded bid at its price
/// or better. A price above them all is assumed to be matched by the buyers at
/// the best bid. Our own orders never appear in these bids.
fn queue_ahead(book: &PmBook, limit: Ticks) -> i64 {
    let at_or_better: i64 = book.bids.range(limit..).map(|(_, &n)| to_cents(n)).sum();
    match book.bids.last_key_value() {
        Some((&best, &n)) if best < limit => to_cents(n),
        _ => at_or_better,
    }
}

/// Shares still for sale to us at `limit` or below, in hundredths.
fn offered_cents(book: &PmBook, limit: Ticks) -> i64 {
    book.available_asks().take_while(|&(t, _)| t <= limit).map(|(_, n)| n).sum()
}

/// Mark `bought` offered shares as ours, cheapest first, after the first `skip`:
/// those went to buyers ahead of us, and we did not take them.
fn take_offered(book: &mut PmBook, limit: Ticks, mut skip: i64, mut bought: i64) {
    let asks: Vec<_> = book.available_asks().take_while(|&(t, _)| t <= limit).collect();
    for (t, n) in asks {
        let passed = n.min(skip);
        skip -= passed;
        let ours = (n - passed).min(bought);
        book.take(t, ours);
        bought -= ours;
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
    // Before validation, whose error would not name the market.
    if let Kind::Other(kind, market) = &ev.kind {
        if kind == "market" {
            assumptions::check_contract(market)?;
        }
    }
    super::validate::message(ev)
        .and_then(|v| {
            if let Some(v) = v.as_ref().filter(|_| ev.conn == POLY_WS_CONN) {
                check_positions(v)?;
            }
            Ok(v)
        })
        .map_err(|reason| format!("malformed=1 conn={} ts_ns={} aborted: {reason}", ev.conn, ev.ts).into())
}

/// Every update number in a Polymarket message must be well formed.
fn check_positions(v: &Value) -> Result<(), &'static str> {
    for m in v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice) {
        match m["event_type"].as_str() {
            Some("book") => { pmbook::position(m)?; }
            Some("price_change") => {
                for c in m["price_changes"].as_array().into_iter().flatten() {
                    pmbook::position(c)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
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
    /// The `maker_queue` the run used, for every strategy.
    pub maker_queue: String,
    /// The fee schedule's id, or "custom" (assumptions.rs).
    pub fees_label: &'static str,
    /// Markets (within the window levers) whose recorded fee agrees with the
    /// run's rates, disagrees, or was not recorded.
    pub fee_confirmed: u32,
    pub fee_mismatch: u32,
    pub fee_without_evidence: u32,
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
    /// Shares taker orders missed only because we had already bought them.
    pub depth_blocked: f64,
    /// Taker orders that did not arrive before their market closed, or were
    /// still on the way when the data ended.
    pub late_orders: u64,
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
            + &format!(" depth_blocked={:.2}", self.depth_blocked)
            + &format!(" late_orders={}", self.late_orders)
            + &format!(" fees={} fee_mismatch={}", self.fees_label, self.fee_mismatch)
            + &format!(" outdated_updates={} sequence_gaps={} unsequenced_updates={}", self.exclusions.outdated_updates,
                self.exclusions.sequence_gaps, self.exclusions.unsequenced_updates)
            + &format!(" dropped_live_bids={} dropped_live_shares={}.{:02}", self.exclusions.order_drops.maker_live,
                self.exclusions.order_drops.maker_live_hundredths / 100,
                self.exclusions.order_drops.maker_live_hundredths % 100)
            // Stays last.
            + &format!(" maker_queue={}", self.maker_queue)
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
            sim.paper.buy(0, start, Outcome::Up, &mut book, 10.0, 0.99).unwrap();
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

    fn maker_session() -> Vec<Event> {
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
        evs
    }

    fn make(cfg: Config) -> Report {
        let cfg = Config { strategy: "fair_value_maker".into(), edge: 0.05, ..cfg };
        let mut sim = Sim::new(cfg).unwrap();
        for e in &maker_session() {
            sim.update(e).unwrap();
        }
        sim.finish().unwrap()
    }

    #[test]
    fn maker_bids_fill_on_trades_and_pairs() {
        let r = make(Config::default());
        assert_eq!(r.fills, 2, "{r:?}");
        // 7 shares at 39c, no maker fee, Up won: 7 * 0.61
        assert!((r.end_cash - r.start_cash - 7.0 * 0.61).abs() < 1e-9, "{r:?}");
        assert_cash_identity(&r); // maker fills
    }

    /// A fee change is a new schedule entry: each result names the one it used.
    #[test]
    fn each_result_charges_and_names_its_own_schedule() {
        // Taker: 10 shares at 40c, so rate * 10 * 0.4 * 0.6. Maker: 7 shares
        // at 39c, so rate * 7 * 0.39 * 0.61.
        for (id, taker_fee, maker_fee) in [
            ("polymarket-btc-updown-2026-12-30", 0.12, 0.0),
            ("test-only-changed-fee", 0.24, 0.033306),
        ] {
            let cfg = Config { fee_schedule: id.into(), max_shares: 10.0, ..Config::default() };
            for (r, fee, profit) in [(run(cfg.clone()), taker_fee, 10.0 - 4.0), (make(cfg), maker_fee, 7.0 * 0.61)] {
                assert!((r.fees - fee).abs() < 1e-9, "{id}: {r:?}");
                assert!((r.pnl - (profit - fee)).abs() < 1e-9, "{id}: {r:?}");
                assert!(r.row().contains(&format!(" fees={id} fee_mismatch=0 ")), "{}", r.row());
                assert_cash_identity(&r);
            }
        }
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
        let buy = || vec![up(10.0, 0.5, false)];
        let (mut sim, _) = watched(&[("0.40", "100")], vec![buy(), buy()]);
        sim.update(&ticker(1000.5, 70_000.0)).unwrap();
        sim.update(&ev(1006.0, COINBASE_CONN, Kind::Other("pong".into(), Value::Null))).unwrap();
        // The pong did not refresh the spot price: no decision at 1006.
        assert_eq!(sim.exclusions.stale_spot, 1);
        // The order due at 1000.6 arrived while the spot price was fresh, so
        // the later stale period does not undo it.
        assert_eq!(sim.exclusions.dropped_orders, 0);
        assert_eq!(sim.paper.fills.len(), 1);
        assert_eq!(sim.paper.fills[0].ts, 1_000_600_000_000);
        // The books, quiet since 999.5, are still good for the next order.
        sim.update(&ticker(1007.0, 70_000.0)).unwrap();
        sim.update(&ev(1007.2, POLY_WS_CONN, Kind::WsIn("PONG".into()))).unwrap();
        assert_eq!(sim.exclusions.missing_book, 0);
        assert_eq!(sim.paper.fills.len(), 2);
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
        sim.record_orders();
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

        // Book cross: 4 offered at the bid fill 4 of 10; the rest stays.
        let mut sim = scripted(vec![vec![up(10.0, 0.39, true)]], 1000.0);
        sim.update(&poly(1000.2, snapshot("D", "0.58", "0.62"))).unwrap();
        let mut lower = snapshot("U", "0.38", "0.39");
        lower["asks"][0]["size"] = json!("4");
        sim.update(&poly(1000.3, lower)).unwrap();
        assert_eq!(sim.paper.fills[0].shares, 4.0);
        close(sim.reserved(), 6.0 * 0.39);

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

    fn drops(sim: &Sim) -> [u64; 4] {
        let d = &sim.exclusions.order_drops;
        assert_eq!(d.taker_pending + d.maker_pending + d.maker_live, sim.exclusions.dropped_orders);
        assert!(d.maker_live_hundredths >= d.maker_live && !d.overflowed, "{d:?}");
        [d.taker_pending, d.maker_pending, d.maker_live, d.maker_live_hundredths]
    }

    /// P-05d AC2: a taker and a post are due together at 1000.1, when their
    /// feed is lost. The merged replay sees the loss first, or behind a PONG,
    /// whether that is in an earlier file or earlier in the same one.
    #[test]
    fn a_taker_and_a_post_lost_on_arrival_have_no_live_size() {
        use crate::lab::merge::MergedReader;
        let due = 1_000_100_000_000u64;
        let record = |conn: u64, kind: &str, data: &str| {
            format!("{{\"ts\":{due},\"conn\":{conn},\"kind\":\"{kind}\",\"data\":{data}}}\n")
        };
        let pong = record(POLY_WS_CONN, "ws_in", "\"PONG\"");
        // An event of the same instant from a source that is not a feed.
        let other = record(99, "timer", "null");
        for (i, kind) in ["ws_close", "feed_error"].into_iter().enumerate() {
            let loss = &record(POLY_WS_CONN, kind, "\"x\"");
            for (j, files) in [
                vec![("a.log", loss.clone())],
                vec![("a.log", pong.clone() + loss)],
                vec![("a.log", loss.clone() + &pong)],
                // Two files, the loss read second and then first.
                vec![("a.log", other.clone()), ("b.log", loss.clone())],
                vec![("a.log", loss.clone()), ("b.log", other.clone())],
            ]
            .iter()
            .enumerate()
            {
                let dir = std::env::temp_dir().join(format!("hft-gap-unit-{i}-{j}-{}", std::process::id()));
                std::fs::create_dir(&dir).unwrap();
                for (name, text) in files {
                    std::fs::write(dir.join(name), text).unwrap();
                }
                let mut sim = scripted(vec![vec![up(5.0, 0.5, false), up(5.0, 0.3, true)]], 1000.0);
                assert_eq!((sim.pending.len(), sim.resting.len()), (1, 1));
                let events = MergedReader::open_dir(dir.to_str().unwrap(), false);
                events.unwrap().replay(std::slice::from_mut(&mut sim)).unwrap();
                std::fs::remove_dir_all(dir).unwrap();
                assert_eq!(drops(&sim), [1, 1, 0, 0], "{i} {j}");
                assert!(sim.paper.fills.is_empty(), "{i} {j}");
            }
        }
    }

    /// An exposure total that does not fit fails the run, never wraps.
    #[test]
    fn dropped_live_size_cannot_overflow_silently() {
        let bid = || vec![up(1.0, 0.3, true); 3];
        let mut sim = scripted(vec![bid()], 1000.0);
        sim.update(&ticker(1000.2, 70_000.0)).unwrap();
        sim.resting.iter_mut().for_each(|r| r.remaining = i64::MAX);
        sim.update(&ev(1000.3, POLY_WS_CONN, Kind::WsClose)).unwrap();
        assert!(sim.finish().unwrap_err().to_string().contains("overflow"));
    }

    /// P-05a AC7: two bids of 5 at 39c and one offer of 6 at 39c.
    #[test]
    fn two_resting_bids_cannot_both_use_one_crossing_ask() {
        let mut sim = scripted(vec![vec![up(5.0, 0.39, true), up(5.0, 0.39, true)]], 1000.0);
        sim.update(&poly(1000.2, snapshot("D", "0.58", "0.62"))).unwrap();
        let mut lower = snapshot("U", "0.38", "0.39");
        lower["asks"][0]["size"] = json!("6");
        sim.update(&poly(1000.3, lower)).unwrap();
        let bought: f64 = sim.paper.fills.iter().map(|f| f.shares).sum();
        assert_eq!(bought, 6.0, "{:?}", sim.paper.fills);
    }

    type Seen = std::rc::Rc<std::cell::RefCell<Vec<(Option<f64>, f64)>>>;

    /// Sends `batches`, one per evaluation, and notes the Up ask it was shown.
    struct Watch(VecDeque<Vec<Intent>>, Seen);

    impl Strategy for Watch {
        fn decide(&mut self, v: &View) -> Vec<Intent> {
            self.1.borrow_mut().push((v.up.ask, v.up.ask_size));
            self.0.pop_front().unwrap_or_default()
        }
    }

    fn offers(token: &str, asks: &[(&str, &str)]) -> Value {
        let asks: Vec<_> = asks.iter().map(|(p, s)| json!({"price": p, "size": s})).collect();
        json!({"event_type":"book", "asset_id":token, "bids":[{"price":"0.10","size":"10"}], "asks":asks})
    }

    fn market(start: u64, up: &str, down: &str) -> Event {
        ev(start as f64 - 1.0, 21, Kind::Other("market".into(), json!({
            "start":start, "end":start + 300, "up_token":up, "down_token":down})))
    }

    /// One market with the given Up offers. No evaluation yet: the first
    /// `ticker` makes the first decision.
    fn watched(asks: &[(&str, &str)], batches: Vec<Vec<Intent>>) -> (Sim, Seen) {
        let cfg = Config { model: "point".into(), max_shares: 1000.0, ..Config::default() };
        let mut sim = Sim::new(cfg).unwrap();
        let seen = Seen::default();
        sim.strat = Box::new(Watch(batches.into(), seen.clone()));
        sim.update(&market(1000, "U", "D")).unwrap();
        sim.update(&poly(999.5, json!([offers("U", asks), offers("D", asks)]))).unwrap();
        (sim, seen)
    }

    fn bought(sim: &Sim) -> Vec<(f64, f64)> {
        sim.paper.fills.iter().map(|f| (f.shares, (f.avg_price * 1000.0).round() / 1000.0)).collect()
    }

    /// P-05a AC6: the used-up level is skipped, by orders and by strategies.
    #[test]
    fn a_used_level_is_skipped_to_the_next_one() {
        let buy = || vec![up(10.0, 0.5, false)];
        let (mut sim, seen) = watched(&[("0.40", "10"), ("0.45", "25")], vec![buy(), buy()]);
        for sec in [1000.0, 1001.0, 1002.0] {
            sim.update(&ticker(sec, 70_000.0)).unwrap();
        }
        assert_eq!(bought(&sim), [(10.0, 0.40), (10.0, 0.45)]);
        assert_eq!(*seen.borrow(), [(Some(0.40), 10.0), (Some(0.45), 25.0), (Some(0.45), 15.0)]);
        // The second order got all it wanted, so nothing was missed.
        assert_eq!(sim.finish().unwrap().depth_blocked, 0.0);
    }

    /// P-05a AC5: neither a disconnect nor a crossed book hands shares back.
    #[test]
    fn taken_shares_survive_a_gap_and_a_crossed_book() {
        let mut crossed = offers("U", &[("0.05", "10")]); // under the 10c bid
        crossed["bids"][0]["size"] = json!("1");
        for gap in [ev(1001.2, POLY_WS_CONN, Kind::WsClose), poly(1001.2, crossed)] {
            let buy = || vec![up(10.0, 0.5, false)];
            let (mut sim, _) = watched(&[("0.40", "10")], vec![buy(), vec![], buy()]);
            sim.update(&ticker(1000.0, 70_000.0)).unwrap();
            sim.update(&ticker(1001.0, 70_000.0)).unwrap();
            sim.update(&gap).unwrap();
            sim.update(&poly(1001.5, json!([offers("U", &[("0.40", "12")]), offers("D", &[("0.40", "10")])]))).unwrap();
            sim.update(&ticker(1002.0, 70_000.0)).unwrap();
            sim.update(&ticker(1003.0, 70_000.0)).unwrap();
            // Only the 2 new shares.
            assert_eq!(bought(&sim), [(10.0, 0.40), (2.0, 0.40)]);
            assert_eq!(sim.finish().unwrap().depth_blocked, 8.0);
        }
    }

    /// P-05a AC8: outcomes and markets keep separate counts.
    #[test]
    fn outcomes_and_markets_are_counted_separately() {
        let down = Intent { outcome: Outcome::Down, ..up(10.0, 0.5, false) };
        let both = vec![up(10.0, 0.5, false), down];
        let (mut sim, _) = watched(&[("0.40", "10")], vec![both.clone(), both.clone(), vec![], both.clone(), both]);
        sim.update(&Event { ts: 999_600_000_000, ..market(1300, "X", "Y") }).unwrap();
        sim.update(&poly(999.6, json!([offers("X", &[("0.40", "10")]), offers("Y", &[("0.40", "10")])]))).unwrap();
        for sec in [1000.0, 1001.0, 1002.0, 1300.0, 1301.0, 1302.0] {
            sim.update(&ticker(sec, 70_000.0)).unwrap();
        }
        let got: Vec<_> = sim.paper.fills.iter().map(|f| (f.window, f.outcome, f.shares)).collect();
        assert_eq!(got, [(1000, Outcome::Up, 10.0), (1000, Outcome::Down, 10.0),
                         (1300, Outcome::Up, 10.0), (1300, Outcome::Down, 10.0)]);
        // In each, the second order for the same offer found nothing left.
        assert_eq!(sim.finish().unwrap().depth_blocked, 40.0);
    }

    /// Taker and maker fills draw on one count, and post-only sees it too.
    #[test]
    fn takers_makers_and_post_only_share_the_depth() {
        // The taker takes all 10, so a bid at 40c would no longer cross.
        let (mut sim, _) = watched(&[("0.40", "10")], vec![vec![up(10.0, 0.4, false)], vec![up(10.0, 0.4, true)]]);
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim.cfg.eval_ms = 1_000_000_000; // the bid decided next is the last decision
        for sec in [1001.0, 1002.0] {
            sim.update(&ticker(sec, 70_000.0)).unwrap();
        }
        sim.update(&poly(1002.5, offers("U", &[("0.40", "10")]))).unwrap();
        assert_eq!((sim.resting.len(), sim.resting[0].remaining, sim.paper.fills.len()), (1, 1000, 1));
        // 3 more are offered: the bid gets exactly those, and keeps the rest.
        sim.update(&poly(1003.0, offers("U", &[("0.40", "13")]))).unwrap();
        assert_eq!(bought(&sim), [(10.0, 0.40), (3.0, 0.40)]);
        close(sim.coming(1000, Outcome::Up), 7.0);
        assert_eq!(sim.windows[&1000].up.best_available_ask(), None);
        // The same offer again fills nothing; only 2 new shares do.
        sim.update(&poly(1003.1, offers("U", &[("0.40", "13")]))).unwrap();
        sim.update(&poly(1003.2, offers("U", &[("0.40", "15")]))).unwrap();
        assert_eq!(bought(&sim), [(10.0, 0.40), (3.0, 0.40), (2.0, 0.40)]);
        close(sim.coming(1000, Outcome::Up), 5.0);
        // A printed trade takes no offered shares.
        let (mut sim, _) = watched(&[("0.40", "10")], vec![vec![up(10.0, 0.3, true)]]);
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim.update(&poly(1000.5, json!({"event_type":"last_trade_price","asset_id":"U",
            "side":"SELL","price":"0.30","size":"5"}))).unwrap();
        assert_eq!(bought(&sim), [(5.0, 0.30)]);
        assert_eq!(sim.windows[&1000].up.best_available_ask(), Some((0.40, 10.0)));
    }

    #[test]
    fn a_crossing_offer_leaves_no_float_sliver() {
        let (mut sim, _) = watched(&[("0.40", "10")], vec![vec![up(10.0, 0.3, true)]]);
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim.update(&poly(1000.5, offers("D", &[("0.40", "10")]))).unwrap();
        // 0.29 * 100 is just under 29 in floating point.
        sim.update(&poly(1000.6, offers("U", &[("0.30", "0.29")]))).unwrap();
        assert_eq!(bought(&sim), [(0.29, 0.30)]);
        assert_eq!(sim.windows[&1000].up.best_available_ask(), None);
    }

    /// The midpoint and every CSV column stay on the recorded book.
    #[test]
    fn export_and_midpoint_ignore_what_we_took() {
        #[derive(Clone, Default)]
        struct Sink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        let (mut sim, seen) = watched(&[("0.40", "10")], vec![vec![up(10.0, 0.5, false)]]);
        let sink = Sink::default();
        sim.export_to(Box::new(sink.clone())).unwrap();
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim.update(&ticker(1001.0, 70_000.0)).unwrap();
        assert_eq!(seen.borrow()[1], (None, 0.0));
        let csv = String::from_utf8(sink.0.borrow().clone()).unwrap();
        let columns: Vec<Vec<_>> = csv.lines().skip(1).map(|l| l.split(',').skip(7).collect()).collect();
        assert_eq!(columns[1], ["0.1", "0.4", "10", "10", "0.1", "0.4"]);
        assert_eq!(columns[0], columns[1]);
        assert_eq!(sim.windows[&1000].forecasts[1].1, Some(0.25));
    }

    /// One outcome's offers, counted separately from `PmBook`, in hundredths.
    #[derive(Default)]
    struct Count {
        open: bool,
        bid: u64,
        offered: BTreeMap<u64, i64>,
        taken: BTreeMap<u64, i64>,
    }

    impl Count {
        fn left(&self) -> Vec<(i64, i64)> {
            self.offered.iter()
                .map(|(&c, &n)| (c as i64 * 10, n - self.taken.get(&c).copied().unwrap_or(0)))
                .filter(|l| l.1 > 0)
                .collect()
        }

        /// A purchase of `n`, cheapest first. Returns what it cost in
        /// cent-hundredths. Fails if more is bought than the history allows.
        fn buy(&mut self, mut n: i64, at: &str) -> i64 {
            let mut cost = 0;
            for (ticks, left) in self.left() {
                let k = n.min(left);
                *self.taken.entry(ticks as u64 / 10).or_default() += k;
                n -= k;
                cost += k * ticks / 10;
            }
            assert_eq!(n, 0, "{at}: bought shares that were not for sale");
            cost
        }

        fn checked(&mut self) {
            if !self.open {
                return;
            }
            if self.offered.keys().next().is_some_and(|&ask| self.bid >= ask) {
                (self.open, self.bid) = (false, 0);
                self.offered.clear();
                return;
            }
            let offered = &self.offered;
            self.taken.retain(|c, t| {
                *t = (*t).min(offered.get(c).copied().unwrap_or(0));
                *t > 0
            });
        }
    }

    /// P-05a AC9: random books, gaps and orders. After every event each level
    /// holds exactly what the separate count says is left.
    #[test]
    fn random_sessions_never_take_more_than_was_offered() {
        let (mut takers, mut makers, mut blocked, mut crossed) = (0, 0, 0.0, 0);
        for seed in 0..60u64 {
            let mut r = Rng(seed);
            let cfg = Config { model: "point".into(), budget: 1e6, max_shares: 1e6, maker_fee_rate: Some(0.0),
                               latency_ms: [0, 100, 2500][seed as usize % 3], ..Config::default() };
            let mut sim = Sim::new(cfg).unwrap();
            sim.strat = Box::new(Random(Rng(seed ^ 0xabcd)));
            sim.update(&market(1200, "U", "D")).unwrap();
            let mut counts: BTreeMap<&str, Count> = BTreeMap::new();
            let mut ms = 1_200_000u64;
            for step in 0..600 {
                ms += r.below(500);
                let sec = ms as f64 / 1000.0;
                let token = ["U", "D"][r.below(2) as usize];
                let cents = |c: u64| format!("{:.2}", c as f64 / 100.0);
                let size = |n: i64| format!("{}.{:02}", n / 100, n % 100);
                let kind = r.below(20);
                let (e, message) = match kind {
                    0..=5 => (ticker(sec, 70_000.0 + r.below(20) as f64), None),
                    6..=8 => {
                        // A snapshot; now and then its bid crosses its offers.
                        let bid = if r.below(8) == 0 { 40 } else { 10 };
                        let offered: BTreeMap<u64, i64> =
                            (0..r.below(4)).map(|_| (30 + r.below(6), 1 + r.below(2000) as i64)).collect();
                        let asks: Vec<_> = offered.iter()
                            .map(|(&c, &n)| json!({"price":cents(c), "size":size(n)})).collect();
                        let book = json!({"event_type":"book", "asset_id":token,
                            "bids":[{"price":cents(bid), "size":"1"}], "asks":asks});
                        (poly(sec, book), Some((token, bid, offered, true)))
                    }
                    9..=17 => {
                        let price = 30 + r.below(6);
                        let n = if r.below(4) == 0 { 0 } else { 1 + r.below(2000) as i64 };
                        let change = json!({"event_type":"price_change", "price_changes":[
                            {"asset_id":token, "side":"SELL", "price":cents(price), "size":size(n)}]});
                        (poly(sec, change), Some((token, 0, BTreeMap::from([(price, n)]), false)))
                    }
                    18 if r.below(4) == 0 => (ev(sec, POLY_WS_CONN, Kind::WsClose), None),
                    _ => (ev(sec, 21, Kind::Timer), None),
                };
                let seen = sim.paper.fills.len();
                let gap = matches!(e.kind, Kind::WsClose);
                sim.update(&e).unwrap();

                let at = format!("seed {seed} step {step}");
                // Takers (they pay a fee) arrive before the message changes
                // the book; bids are crossed after it.
                let (taker, maker): (Vec<_>, Vec<_>) =
                    sim.paper.fills[seen..].iter().partition(|f| f.fee > 0.0);
                let name = |f: &crate::lab::paper::Fill| if f.outcome == Outcome::Up { "U" } else { "D" };
                for f in &taker {
                    let n = (f.shares * 100.0).round() as i64;
                    let cost = counts.get_mut(name(f)).expect("has a book").buy(n, &at);
                    assert!((f.avg_price - cost as f64 / n as f64 / 100.0).abs() < 1e-9, "{at}: {f:?}");
                }
                if gap {
                    // Fills at a disconnect arrived before it: one due at
                    // that very instant is dropped.
                    assert!(sim.paper.fills[seen..].iter().all(|f| f.ts < e.ts), "{at}");
                    for c in counts.values_mut() {
                        (c.open, c.bid) = (false, 0);
                        c.offered.clear();
                    }
                }
                if let Some((token, bid, offered, snapshot)) = message {
                    let c = counts.entry(token).or_default();
                    if snapshot {
                        (c.open, c.bid, c.offered) = (true, bid, offered);
                        c.checked();
                    } else if c.open {
                        for (price, n) in offered {
                            if n > 0 { c.offered.insert(price, n); } else { c.offered.remove(&price); }
                        }
                        c.checked();
                    }
                }
                for f in &maker {
                    counts.get_mut(name(f)).expect("has a book").buy((f.shares * 100.0).round() as i64, &at);
                }
                takers += taker.len();
                makers += maker.len();
                for (token, outcome) in [("U", Outcome::Up), ("D", Outcome::Down)] {
                    let w = &sim.windows[&1200];
                    let book = if outcome == Outcome::Up { &w.up } else { &w.down };
                    let expected = counts.get(token).map_or_else(Vec::new, Count::left);
                    assert_eq!(book.available_asks().collect::<Vec<_>>(), expected, "{at} {token}");
                }
            }
            crossed += sim.exclusions.crossed_books;
            blocked += sim.finish().unwrap().depth_blocked;
        }
        // Make sure the random sessions reach the cases that matter.
        assert!(takers > 500 && makers > 200 && blocked > 0.0 && crossed > 50,
                "{takers} {makers} {blocked} {crossed}");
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
                               latency_ms: [0, 100, 2500][seed as usize % 3], maker_fee_rate: Some(0.02),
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
                drops(&sim);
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

    // P-05b: arrivals on their own timeline. `tests/arrivals.rs` has the rest.

    /// AC6: a taker and a post-only bid reach 4 shares offered at 40c
    /// together, with no event in between. They see each other in list order.
    #[test]
    fn orders_arriving_together_use_depth_in_list_order() {
        let (bid, take) = (up(5.0, 0.40, true), up(10.0, 0.50, false));
        for (batch, expected) in [
            // Bid first: it would cross, so it is rejected. The taker gets 4.
            (vec![bid.clone(), take.clone()], vec![(4.0, 0.40)]),
            // Taker first: it takes all 4, so the bid can rest, and gets the
            // 3 new shares when 7 are offered.
            (vec![take.clone(), bid.clone()], vec![(4.0, 0.40), (3.0, 0.40)]),
        ] {
            let (mut sim, _) = watched(&[("0.40", "4")], vec![batch]);
            sim.update(&ticker(1000.0, 70_000.0)).unwrap();
            sim.update(&poly(1000.5, offers("U", &[("0.40", "7")]))).unwrap();
            assert_eq!(bought(&sim), expected);
            assert_eq!(sim.paper.fills[0].ts, 1_000_100_000_000);
        }
    }

    /// AC7: a bid at 30c is replaced by one at 20c. The cancel arrives at
    /// 1001.1; a seller at 30c can only hit the old bid before that.
    #[test]
    fn a_trade_fills_a_replaced_bid_only_before_its_cancel() {
        for (ts, fills) in [(1_001_099_999_999u64, 1), (1_001_100_000_000, 0), (1_001_100_000_001, 0)] {
            let (mut sim, _) =
                watched(&[("0.40", "10")], vec![vec![up(5.0, 0.30, true)], vec![up(5.0, 0.20, true)]]);
            sim.update(&ticker(1000.0, 70_000.0)).unwrap();
            sim.update(&ticker(1001.0, 70_000.0)).unwrap();
            let trade = json!({"event_type":"last_trade_price","asset_id":"U",
                               "side":"SELL","price":"0.30","size":"2"});
            sim.update(&Event { ts, ..poly(1001.1, trade) }).unwrap();
            assert_eq!(sim.paper.fills.len(), fills, "{ts}");
        }
    }

    /// The event to put exactly on an arrival, and which kind of tie it makes.
    #[derive(Clone, Copy, PartialEq)]
    enum Tie {
        Disconnect,
        BookChange,
        Cancel,
    }

    fn trade(token: &str, side: &str, price: &str, size: &str) -> Event {
        poly(0.0, json!({"event_type":"last_trade_price","asset_id":token,
                         "side":side,"price":price,"size":size}))
    }

    /// AC10: random sessions, each replayed twice, the second time with extra
    /// harmless events. They are only added after a real event in the same
    /// `eval_ms` slot, so the strategy is asked at the same times.
    ///
    /// Some real events are put exactly on an arrival. A disconnect must beat
    /// it. A book change, or a seller meeting a cancel, is applied after it,
    /// so a timer at that instant, just before the event, changes nothing.
    #[test]
    fn random_sessions_do_not_depend_on_how_quiet_periods_are_split() {
        const BUDGET: f64 = 40.0;
        let (mut takers, mut makers, mut late, mut dropped) = (0, 0, 0, 0);
        let mut kinds = [0u64; 3];
        let (mut disconnects, mut book_changes, mut cancels) = (0, 0, 0);
        for seed in 0..80u64 {
            let mut r = Rng(seed);
            let latency_ms = [0, 100, 2500, 7000][seed as usize % 4];
            let build = || {
                let cfg = Config { model: "point".into(), budget: BUDGET, max_shares: 25.0, latency_ms,
                                   maker_fee_rate: Some(0.0), ..Config::default() };
                let mut sim = Sim::new(cfg).unwrap();
                sim.strat = Box::new(Random(Rng(seed ^ 0xabcd)));
                sim
            };
            let (mut sim, mut split) = (build(), build());
            let mut ns = 1_200 * NS;
            // Extra events use their own generator.
            let mut x = Rng(seed ^ 0x1234);
            let mut previous: Option<u64> = None;
            for step in 0..1500 {
                // Mostly busy, now and then quiet for long enough to go stale.
                let ms = if r.below(30) == 0 { 3000 + r.below(9000) } else { r.below(700) };
                let tie = sim.next_arrival().filter(|a| a.0 > ns && r.below(8) == 0).map(|(due, arrival)| {
                    let kind = match arrival {
                        Arrival::Cancel(_) => Tie::Cancel,
                        _ if r.below(3) == 0 => Tie::Disconnect,
                        _ => Tie::BookChange,
                    };
                    (due, arrival, kind)
                });
                ns = tie.map_or(ns + ms * 1_000_000, |t| t.0);
                let start = (ns / NS) / 300 * 300;
                let token = format!("{}{start}", ["U", "D"][r.below(2) as usize]);
                let cents = |c: u64| format!("{:.2}", c as f64 / 100.0);
                let book = |r: &mut Rng, token: &str| {
                    let bid = 20 + r.below(50);
                    let mut book = snapshot(token, &cents(bid), &cents(bid + r.below(20)));
                    book["asks"][0]["size"] = json!((1 + r.below(30)).to_string());
                    poly(0.0, book)
                };
                let mut e = match tie {
                    Some((_, _, Tie::Disconnect)) => ev(0.0, POLY_WS_CONN, Kind::WsClose),
                    // The book the arriving order is for.
                    Some((_, Arrival::Take(i), _)) => {
                        let (window, o) = (sim.pending[i].window, sim.pending[i].intent.outcome);
                        book(&mut r, &format!("{}{window}", if o == Outcome::Up { "U" } else { "D" }))
                    }
                    Some((_, Arrival::Post(i), _)) => {
                        let (window, o) = (sim.resting[i].window, sim.resting[i].outcome);
                        book(&mut r, &format!("{}{window}", if o == Outcome::Up { "U" } else { "D" }))
                    }
                    // A seller at the price of the bid being canceled.
                    Some((_, Arrival::Cancel(i), _)) => {
                        let o = &sim.resting[i];
                        let token = format!("{}{}", if o.outcome == Outcome::Up { "U" } else { "D" }, o.window);
                        trade(&token, "SELL", &cents((o.price * 100.0).round() as u64), "30")
                    }
                    None => match r.below(20) {
                        0..=5 => ticker(0.0, 70_000.0 + r.below(20) as f64),
                        6..=9 => book(&mut r, &token),
                        10..=13 => trade(&token, ["BUY", "SELL"][r.below(2) as usize],
                                         &cents(5 + r.below(90)), &(1 + r.below(30)).to_string()),
                        14 => ev(0.0, 21, Kind::Other("resolution".into(), json!({
                            "start":start - 300 * r.below(2), "up_won":r.below(2) == 0}))),
                        15 if r.below(4) == 0 => ev(0.0, POLY_WS_CONN, Kind::WsClose),
                        _ => ev(0.0, 21, Kind::Other("market".into(), json!({
                            "start":start,"end":start + 300,
                            "up_token":format!("U{start}"),"down_token":format!("D{start}")}))),
                    },
                };
                e.ts = ns;
                let at = format!("seed {seed} step {step}");

                // Fill the gap before this event, in the second replay only.
                if let Some(from) = previous {
                    let slot = split.cfg.eval_ms * 1_000_000;
                    let limit = ns.min((from / slot + 1) * slot);
                    let mut times: Vec<u64> = (0..x.below(4)).filter(|_| limit > from)
                        .map(|_| from + x.below(limit - from)).collect();
                    // Also exactly when something of ours is due to arrive.
                    times.extend(split.next_arrival().map(|a| a.0).filter(|&d| d >= from && d < limit));
                    times.sort_unstable();
                    for ts in times {
                        let (conn, kind) = [
                            (21, Kind::Timer),
                            (POLY_WS_CONN, Kind::WsIn("PONG".into())),
                            (COINBASE_CONN, Kind::Other("pong".into(), Value::Null)),
                        ][x.below(3) as usize].clone();
                        split.update(&Event { ts, conn, kind }).unwrap();
                    }
                    match tie.map(|t| t.2) {
                        Some(Tie::Disconnect) => disconnects += 1,
                        // Only where the timer cannot cause an evaluation.
                        Some(kind) if ns / slot == from / slot => {
                            split.update(&Event { ts: ns, conn: 21, kind: Kind::Timer }).unwrap();
                            *(if kind == Tie::Cancel { &mut cancels } else { &mut book_changes }) += 1;
                        }
                        _ => {}
                    }
                }
                previous = Some(ns);

                let seen = sim.paper.fills.len();
                sim.update(&e).unwrap();
                split.update(&e).unwrap();
                if matches!(e.kind, Kind::WsClose) {
                    assert!(sim.paper.fills[seen..].iter().all(|f| f.ts < ns), "{at}");
                }
                assert_eq!(format!("{:?}", sim.paper.fills), format!("{:?}", split.paper.fills), "{at}");
                assert_eq!(drops(&sim), drops(&split), "{at}");

                // The P-04a identities.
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
            // With no maker fee, only takers pay one.
            takers += sim.paper.fills.iter().filter(|f| f.fee > 0.0).count();
            makers += sim.paper.fills.iter().filter(|f| f.fee == 0.0).count();
            let (report, other) = (sim.finish().unwrap(), split.finish().unwrap());
            assert_cash_identity(&report);
            assert_eq!(report.row(), other.row(), "seed {seed}");
            late += report.late_orders;
            dropped += report.exclusions.dropped_orders;
            let d = &report.exclusions.order_drops;
            for (total, n) in kinds.iter_mut().zip([d.taker_pending, d.maker_pending, d.maker_live]) {
                *total += n;
            }
        }
        // Make sure the random sessions reach the cases that matter.
        assert!(takers > 100 && makers > 30 && late > 0 && dropped > 100, "{takers} {makers} {late} {dropped}");
        assert!(disconnects > 0 && book_changes > 0 && cancels > 0, "{disconnects} {book_changes} {cancels}");
        // Every kind of drop occurs.
        assert!(kinds.iter().all(|&n| n > 20), "{kinds:?}");
        println!("fills {takers}/{makers}, late {late}, dropped {dropped}; ties: \
                  disconnect {disconnects}, book change {book_changes}, cancel {cancels}");
    }

    // P-05c: the queue. `tests/queue.rs` has AC1, AC2 and the labels.

    fn levels(token: &str, bids: &[(&str, &str)], asks: &[(&str, &str)]) -> Value {
        let side = |l: &[(&str, &str)]| l.iter().map(|(p, s)| json!({"price": p, "size": s})).collect::<Vec<_>>();
        json!({"event_type":"book", "asset_id":token, "bids":side(bids), "asks":side(asks)})
    }

    fn change(token: &str, side: &str, price: &str, size: &str) -> Value {
        json!({"event_type":"price_change", "price_changes":[
            {"asset_id":token, "side":side, "price":price, "size":size}]})
    }

    fn sale(token: &str, side: &str, price: &str, size: &str) -> Value {
        json!({"event_type":"last_trade_price", "asset_id":token, "side":side, "price":price, "size":size})
    }

    fn bid(shares: f64, limit: f64) -> Intent {
        up(shares, limit, true)
    }

    /// Both books show `bids` and 100 offered at 60c. `batches` are sent one
    /// per evaluation, the first at 1000.0; it is live at 1000.1.
    fn queued(queue: &str, bids: &[(&str, &str)], batches: Vec<Vec<Intent>>) -> Sim {
        let cfg = Config { model: "point".into(), max_shares: 1000.0, maker_queue: queue.into(), ..Config::default() };
        let mut sim = Sim::new(cfg).unwrap();
        sim.record_orders();
        sim.strat = Box::new(Scripted(std::rc::Rc::new(std::cell::RefCell::new(batches.into()))));
        sim.update(&market(1000, "U", "D")).unwrap();
        let asks = [("0.60", "100")];
        sim.update(&poly(999.5, json!([levels("U", bids, &asks), levels("D", bids, &asks)]))).unwrap();
        sim.update(&ticker(1000.0, 70_000.0)).unwrap();
        sim
    }

    /// `queued` with one decision only, and time for it to arrive.
    fn resting(queue: &str, bids: &[(&str, &str)], orders: Vec<Intent>) -> Sim {
        let mut sim = queued(queue, bids, vec![orders]);
        sim.next_eval = u64::MAX;
        sim.update(&ticker(1000.2, 70_000.0)).unwrap();
        sim
    }

    fn send(sim: &mut Sim, sec: f64, msg: Value) {
        sim.update(&poly(sec, msg)).unwrap();
    }

    /// Shares still ahead of each resting order.
    fn ahead(sim: &Sim) -> Vec<f64> {
        sim.resting.iter().map(|r| r.ahead as f64 / 100.0).collect()
    }

    fn got(sim: &Sim) -> Vec<f64> {
        sim.paper.fills.iter().map(|f| f.shares).collect()
    }

    /// AC3, and the other places a bid can join.
    #[test]
    fn a_bid_joins_behind_its_price_and_better() {
        let book = [("0.41", "20"), ("0.40", "30"), ("0.38", "7")];
        for (price, expected) in [(0.40, 50.0), (0.41, 20.0), (0.39, 50.0), (0.38, 57.0), (0.37, 57.0),
                                  // Above every bid: the size at the best.
                                  (0.45, 20.0)] {
            assert_eq!(ahead(&resting("back", &book, vec![bid(10.0, price)])), [expected], "{price}");
            assert_eq!(ahead(&resting("front", &book, vec![bid(10.0, price)])), [0.0], "{price}");
        }
        assert_eq!(ahead(&resting("back", &[], vec![bid(10.0, 0.40)])), [0.0]);
    }

    /// AC4 and AC5: 50 ahead at 40c, our 30 at 42c, offers at 41c.
    #[test]
    fn a_standing_offer_moves_the_line_once() {
        let mut sim = resting("back", &[("0.40", "50")], vec![bid(30.0, 0.42)]);
        for sec in [1000.3, 1000.4, 1000.5] {
            send(&mut sim, sec, change("U", "SELL", "0.41", "30"));
            send(&mut sim, sec, sale("U", "BUY", "0.60", "5")); // any other message
            assert_eq!((ahead(&sim), got(&sim)), (vec![20.0], vec![]));
        }
        // 40 new shares: 20 finish the line, 20 are ours.
        send(&mut sim, 1000.6, change("U", "SELL", "0.41", "70"));
        assert_eq!((ahead(&sim), got(&sim), sim.resting[0].remaining), (vec![0.0], vec![20.0], 1000));
        // Those in line bought from the offer, not us: only our 20 are taken.
        assert_eq!(sim.windows[&1000].up.available_asks().next(), Some((410, 5000)));
        send(&mut sim, 1000.7, change("U", "SELL", "0.41", "70"));
        assert_eq!(got(&sim), [20.0]);
        send(&mut sim, 1000.8, change("U", "SELL", "0.41", "85"));
        assert_eq!((got(&sim), sim.resting.len(), sim.reserved()), (vec![20.0, 10.0], 0, 0.0));
    }

    /// The refresh rule: an offer that shrinks takes counted shares with it, so
    /// what returns is new. Also when it leaves altogether.
    #[test]
    fn a_shrunk_offer_counts_what_comes_back() {
        for low in ["10", "0"] {
            let mut sim = resting("back", &[("0.40", "100")], vec![bid(10.0, 0.42)]);
            for (sec, size) in [(1000.3, "30"), (1000.4, low), (1000.5, "30")] {
                send(&mut sim, sec, change("U", "SELL", "0.41", size));
            }
            let again = 30.0 - low.parse::<f64>().unwrap();
            assert_eq!(ahead(&sim), [100.0 - 30.0 - again], "{low}");
        }
    }

    /// AC6.
    #[test]
    fn only_sellers_move_the_line_and_a_new_quote_starts_again() {
        let mut sim = queued("back", &[("0.40", "50")], vec![vec![bid(10.0, 0.40)], vec![bid(10.0, 0.40)]]);
        send(&mut sim, 1000.2, sale("U", "SELL", "0.40", "15"));
        assert_eq!(ahead(&sim), [35.0]);
        send(&mut sim, 1000.3, change("U", "BUY", "0.40", "5")); // others cancel
        assert_eq!(ahead(&sim), [35.0]);
        send(&mut sim, 1000.4, change("U", "BUY", "0.40", "80")); // others join
        assert_eq!(ahead(&sim), [35.0]);
        sim.update(&ticker(1001.0, 70_000.0)).unwrap(); // replace at the same price
        sim.update(&ticker(1001.2, 70_000.0)).unwrap();
        assert_eq!(ahead(&sim), [80.0]);
    }

    /// AC7: one seller, two of our bids.
    #[test]
    fn a_trade_is_shared_once_between_our_bids() {
        let mut sim = resting("back", &[("0.40", "50")], vec![bid(10.0, 0.40), bid(10.0, 0.40)]);
        // 30 go to those ahead of the first; none is left for the second.
        send(&mut sim, 1000.3, sale("U", "SELL", "0.40", "30"));
        assert_eq!((ahead(&sim), got(&sim)), (vec![20.0, 50.0], vec![]));
        // 35: 20 ahead of the first, 10 to it, 5 to those ahead of the second.
        send(&mut sim, 1000.4, sale("U", "SELL", "0.40", "35"));
        assert_eq!((ahead(&sim), got(&sim)), (vec![45.0], vec![10.0]));
    }

    /// AC7: an Up and a Down bid. A trade reaches only one of them.
    #[test]
    fn a_trade_moves_only_the_line_it_could_fill() {
        let down = Intent { outcome: Outcome::Down, ..bid(10.0, 0.40) };
        let mut sim = resting("back", &[("0.40", "50")], vec![bid(10.0, 0.40), down]);
        send(&mut sim, 1000.3, sale("U", "SELL", "0.40", "30"));
        assert_eq!(ahead(&sim), [20.0, 50.0]);
        send(&mut sim, 1000.4, sale("D", "BUY", "0.60", "5")); // 60c pairs with Up at 40c
        assert_eq!(ahead(&sim), [15.0, 50.0]);
        send(&mut sim, 1000.5, sale("D", "SELL", "0.40", "8"));
        assert_eq!(ahead(&sim), [15.0, 42.0]);
    }

    /// AC7: one offer, two of our bids.
    #[test]
    fn an_offer_is_counted_once_between_our_bids() {
        let mut sim = resting("back", &[("0.40", "50")], vec![bid(10.0, 0.42), bid(10.0, 0.42)]);
        // 50 ahead of the first, 10 to it. Nothing is left for the second.
        for sec in [1000.3, 1000.4] {
            send(&mut sim, sec, change("U", "SELL", "0.41", "60"));
            assert_eq!((ahead(&sim), got(&sim)), (vec![50.0], vec![10.0]));
        }
        send(&mut sim, 1000.5, change("U", "SELL", "0.41", "90")); // 30 new
        assert_eq!((ahead(&sim), got(&sim)), (vec![20.0], vec![10.0]));
    }

    /// A higher bid sees offers a lower one cannot, without using them up
    /// for the lower one; what both can see counts once.
    #[test]
    fn bids_at_two_prices_count_only_what_each_can_buy() {
        let mut sim = resting("back", &[("0.39", "50")], vec![bid(10.0, 0.41), bid(10.0, 0.43)]);
        send(&mut sim, 1000.3, change("U", "SELL", "0.43", "30"));
        assert_eq!(ahead(&sim), [50.0, 20.0]);
        send(&mut sim, 1000.4, change("U", "SELL", "0.41", "10"));
        assert_eq!((ahead(&sim), got(&sim)), (vec![40.0, 20.0], vec![]));
    }

    /// Short of cash, a cross fills what it can and ends the order.
    #[test]
    fn a_cross_cut_short_by_cash_ends_the_order() {
        for (queue, cash, bought) in [("front", 1.0, vec![2.5]), ("back", 1.0, vec![2.5]),
                                      ("front", 0.0, vec![]), ("back", 0.0, vec![])] {
            // The offer is smaller than the order: it is cash that ends it.
            let mut sim = resting(queue, &[], vec![bid(10.0, 0.40)]);
            sim.paper.cash = cash;
            send(&mut sim, 1000.3, change("U", "SELL", "0.40", "5"));
            assert_eq!((got(&sim), sim.resting.len(), sim.reserved()), (bought.clone(), 0, 0.0), "{queue}");
            assert!(sim.paper.cash >= 0.0);
            sim.paper.cash = 100.0;
            send(&mut sim, 1000.4, change("U", "SELL", "0.40", "40"));
            assert_eq!(got(&sim), bought, "{queue}: filled again");
        }
    }

    /// PR-10: fractions are exact in trades and crosses, and nothing is left.
    #[test]
    fn fractional_maker_fills_leave_no_remainder() {
        // At 42c, above the 40c bid, so an offer at 41c does not cross the book.
        for first in [sale("U", "SELL", "0.41", "50.29"), change("U", "SELL", "0.41", "50.29")] {
            let mut sim = resting("back", &[("0.40", "50")], vec![bid(10.0, 0.42)]);
            send(&mut sim, 1000.3, first);
            assert_eq!((got(&sim), sim.resting[0].remaining), (vec![0.29], 971));
            send(&mut sim, 1000.4, sale("U", "SELL", "0.40", "10"));
            assert_eq!((got(&sim), sim.resting.len(), sim.reserved()), (vec![0.29, 9.71], 0, 0.0));
        }
    }

    /// Short of cash, a trade fills what it can and ends the order, as a
    /// cross does.
    #[test]
    fn a_trade_cut_short_by_cash_ends_the_order() {
        for (cash, bought) in [(1.0, vec![2.5]), (0.0, vec![])] {
            let mut sim = resting("front", &[], vec![bid(10.0, 0.40)]);
            sim.paper.cash = cash;
            send(&mut sim, 1000.3, sale("U", "SELL", "0.40", "5"));
            assert_eq!((got(&sim), sim.resting.len(), sim.reserved()), (bought, 0, 0.0));
            assert!(sim.paper.cash >= 0.0);
        }
    }

    /// AC8: takers alone do not care.
    #[test]
    fn takers_are_the_same_in_either_queue() {
        let mut total = 0;
        for seed in 0..10 {
            let run = |queue: &str| {
                let mut sim = chaos(seed, queue, false);
                let fills = format!("{:?}", sim.paper.fills);
                let n = sim.paper.fills.len();
                sim.strat = Box::new(Nothing);
                (fills, sim.finish().unwrap().row().replace(&format!("maker_queue={queue}"), ""), n)
            };
            let (front, back) = (run("front"), run("back"));
            assert_eq!(front, back, "seed {seed}");
            total += front.2;
        }
        assert!(total > 100, "{total}");
    }

    struct Nothing;

    impl Strategy for Nothing {
        fn decide(&mut self, _: &View) -> Vec<Intent> {
            Vec::new()
        }
    }

    /// Up to two orders per decision, whatever has happened to earlier ones.
    struct Orders(Rng, bool);

    impl Strategy for Orders {
        fn decide(&mut self, _: &View) -> Vec<Intent> {
            let (r, maker) = (&mut self.0, self.1);
            (0..r.below(3)).map(|_| Intent {
                outcome: if r.below(2) == 0 { Outcome::Up } else { Outcome::Down },
                shares: (1 + r.below(3000)) as f64 / 97.0,
                limit: (38 + r.below(9)) as f64 / 100.0,
                maker,
            }).collect()
        }
    }

    /// One random market event for one of the tokens: bids from 37c, offers
    /// from 39c (so they often reach our bids), and sales at around both.
    fn activity(r: &mut Rng, token: &str) -> Value {
        let cents = |c: u64| format!("{:.2}", c as f64 / 100.0);
        let size = |r: &mut Rng| (1 + r.below(30)).to_string();
        let maybe = |r: &mut Rng| if r.below(3) == 0 { "0".to_string() } else { (1 + r.below(30)).to_string() };
        match r.below(12) {
            0 => {
                let best = 37 + r.below(5);
                levels(token, &[(&cents(best), &size(r)), (&cents(best - 2), &size(r))],
                       &[(&cents(best + 1 + r.below(8)), &size(r)), ("0.60", "20")])
            }
            1..=4 => change(token, "SELL", &cents(39 + r.below(9)), &maybe(r)),
            5 | 6 => change(token, "BUY", &cents(35 + r.below(7)), &maybe(r)),
            _ => sale(token, ["BUY", "SELL"][r.below(2) as usize], &cents([36, 52][r.below(2) as usize] + r.below(14)), &size(r)),
        }
    }

    /// A random session with several decisions and orders in each market.
    fn chaos(seed: u64, queue: &str, maker: bool) -> Sim {
        let mut pair = Pair::new(seed, maker);
        let mut sim = pair.build(queue);
        for _ in 0..1500 {
            sim.update(&pair.next()).unwrap();
        }
        sim
    }

    /// The same random events for both queues.
    struct Pair {
        seed: u64,
        maker: bool,
        r: Rng,
        ms: u64,
        opened: u64,
    }

    impl Pair {
        fn new(seed: u64, maker: bool) -> Pair {
            Pair { seed, maker, r: Rng(seed), ms: 1_200_000, opened: 0 }
        }

        /// Cash and share limits that never bind, so orders stay the same size.
        fn build(&self, queue: &str) -> Sim {
            let cfg = Config { model: "point".into(), budget: 1e9, max_shares: 1e9, maker_queue: queue.into(),
                               latency_ms: [0, 100, 2500][self.seed as usize % 3], ..Config::default() };
            let mut sim = Sim::new(cfg).unwrap();
            sim.strat = Box::new(Orders(Rng(self.seed ^ 0xabcd), self.maker));
            sim
        }

        fn next(&mut self) -> Event {
            self.ms += 1 + self.r.below(400);
            let (sec, start) = (self.ms as f64 / 1000.0, self.ms / 300_000 * 300);
            if self.opened != start {
                self.opened = start;
                return ev(sec, 21, market(start, &format!("U{start}"), &format!("D{start}")).kind);
            }
            let token = format!("{}{start}", ["U", "D"][self.r.below(2) as usize]);
            match self.r.below(40) {
                0..=7 => ticker(sec, 70_000.0),
                8 if self.r.below(8) == 0 => ev(sec, POLY_WS_CONN, Kind::WsClose),
                _ => poly(sec, activity(&mut self.r, &token)),
            }
        }
    }

    fn filled_by_order(sim: &Sim) -> BTreeMap<u64, f64> {
        let mut by_order = BTreeMap::new();
        for &(seq, n) in &sim.maker_log {
            *by_order.entry(seq).or_insert(0.0) += n;
        }
        by_order
    }

    /// Orders of `back` that have filled more than the same order in `front`.
    fn back_beyond_front(front: &Sim, back: &Sim) -> Vec<u64> {
        let front = filled_by_order(front);
        filled_by_order(back).into_iter()
            .filter(|(seq, n)| *n > front.get(seq).copied().unwrap_or(0.0) + 1e-6)
            .map(|(seq, _)| seq)
            .collect()
    }

    /// The ledger identities of P-04a, and no share sold to us twice.
    fn check_ledger(sim: &Sim, budget: f64, at: &str) {
        let (cash, reserved) = (sim.paper.cash, sim.reserved());
        assert!(cash >= 0.0 && reserved >= 0.0 && reserved <= cash + 1e-6, "{at}: {cash} {reserved}");
        let settled: f64 = sim.windows.values().map(|w| w.paid - w.paid_cost).sum();
        assert!((cash + sim.paper.open_cost() - budget - settled).abs() < 1e-5, "{at}");
        assert!(sim.resting.iter().all(|r| r.remaining > 0 && r.ahead >= 0 && r.counted >= 0), "{at}");
    }

    /// AC10: many orders at once. The same order is compared at every event,
    /// until the two runs have bought different offered shares from its book:
    /// from then on they are not looking at the same history. Also: events
    /// that carry no news change nothing.
    #[test]
    fn random_sessions_back_is_never_ahead_of_front() {
        let (mut compared, mut behind, mut orders) = (0, 0, 0);
        for seed in 0..80 {
            let mut pair = Pair::new(seed, true);
            let (mut front, mut back, mut split) = (pair.build("front"), pair.build("back"), pair.build("back"));
            let mut x = Rng(seed ^ 0x1234);
            let mut differs = std::collections::BTreeSet::new();
            let mut books = BTreeMap::new();
            let mut previous: Option<u64> = None;
            for step in 0..1500 {
                let e = pair.next();
                let at = format!("seed {seed} step {step}");
                // Timers and pongs in the gap, within one evaluation slot.
                if let Some(from) = previous {
                    let limit = e.ts.min((from / NS + 1) * NS);
                    if limit > from && x.below(2) == 0 {
                        let (conn, kind) = [(21, Kind::Timer), (POLY_WS_CONN, Kind::WsIn("PONG".into()))]
                            [x.below(2) as usize].clone();
                        split.update(&Event { ts: from + x.below(limit - from), conn, kind }).unwrap();
                    }
                }
                previous = Some(e.ts);
                for sim in [&mut front, &mut back, &mut split] {
                    sim.update(&e).unwrap();
                }
                assert_eq!(back.maker_log, split.maker_log, "{at}");
                for sim in [&front, &back] {
                    check_ledger(sim, 1e9, &at);
                }
                // Each order's book, noted while it rests.
                for r in front.resting.iter().chain(&back.resting) {
                    books.insert(r.seq, (r.window, r.outcome));
                }
                let (f, b) = (filled_by_order(&front), filled_by_order(&back));
                for (&seq, book) in &books {
                    if !differs.contains(book) {
                        let (f, b) = (f.get(&seq).copied().unwrap_or(0.0), b.get(&seq).copied().unwrap_or(0.0));
                        assert!(b <= f + 1e-6, "{at} order {seq}: back {b}, front {f}");
                        compared += 1;
                        behind += usize::from(b + 1e-6 < f);
                    }
                }
                for (&start, w) in &front.windows {
                    for (o, a, b) in [(Outcome::Up, &w.up, &back.windows[&start].up),
                                      (Outcome::Down, &w.down, &back.windows[&start].down)] {
                        if !a.available_asks().eq(b.available_asks()) {
                            differs.insert((start, o));
                        }
                    }
                }
            }
            orders += filled_by_order(&back).len();
        }
        assert!(compared > 10_000 && behind > 100 && orders > 100, "{compared} {behind} {orders}");
    }

    /// Why the comparison above stops once the books differ. The first quote
    /// fills completely in front, so only the back one is left to buy the next
    /// offer. The front replacement then finds that offer still for sale and is
    /// refused (post-only); the back one rests, and later fills.
    #[test]
    fn after_the_books_differ_a_back_quote_can_rest_where_a_front_one_cannot() {
        let run = |queue: &str| {
            let quote = || vec![bid(10.0, 0.42)];
            let mut sim = queued(queue, &[("0.40", "5")], vec![quote(), quote()]);
            send(&mut sim, 1000.3, sale("U", "SELL", "0.42", "10"));
            send(&mut sim, 1000.4, change("U", "SELL", "0.41", "5"));
            sim.update(&ticker(1001.0, 70_000.0)).unwrap(); // quote again
            sim.update(&ticker(1001.2, 70_000.0)).unwrap();
            send(&mut sim, 1001.3, change("U", "SELL", "0.41", "20"));
            sim.maker_log
        };
        assert_eq!(run("front"), [(1, 10.0)]);
        assert_eq!(run("back"), [(1, 5.0), (1, 5.0), (2, 10.0)]);
    }

    /// AC10, with no exceptions: one order in each market, never replaced, so
    /// only that order buys from its book. Trades and crossing offers.
    #[test]
    fn a_single_order_is_never_ahead_in_the_back_queue() {
        let (mut by_cross, mut by_trade, mut behind, mut partial) = (0, 0, 0, 0);
        for seed in 0..600u64 {
            let mut r = Rng(seed);
            let outcome = if seed % 2 == 0 { Outcome::Up } else { Outcome::Down };
            let order = Intent { outcome, shares: (100 + r.below(5000)) as f64 / 97.0,
                                 limit: (39 + r.below(7)) as f64 / 100.0, maker: true };
            let token = if outcome == Outcome::Up { "U" } else { "D" };
            let build = |queue: &str| {
                let bids = [("0.38", "12"), ("0.36", "9")];
                let mut sim = queued(queue, &bids, vec![vec![order.clone()]]);
                sim.next_eval = u64::MAX;
                sim.cfg.max_spot_age_ms = 1_000_000;
                sim.update(&ticker(1000.2, 70_000.0)).unwrap();
                sim
            };
            let (mut front, mut back) = (build("front"), build("back"));
            for step in 0..300u64 {
                let e = poly(1001.0 + step as f64 * 0.1, activity(&mut r, token));
                let is_trade = matches!(&e.kind, Kind::WsIn(t) if t.contains("last_trade_price"));
                let seen = back.maker_log.len();
                front.update(&e).unwrap();
                back.update(&e).unwrap();
                if back.maker_log.len() > seen {
                    *(if is_trade { &mut by_trade } else { &mut by_cross }) += 1;
                }
                assert_eq!(back_beyond_front(&front, &back), [0u64; 0], "seed {seed} step {step}");
                let (f, b) = (front.maker_log.iter().map(|l| l.1).sum::<f64>(),
                              back.maker_log.iter().map(|l| l.1).sum::<f64>());
                behind += usize::from(b + 1e-6 < f);
                partial += usize::from(!is_trade && b > 0.0 && !back.resting.is_empty());
            }
        }
        assert!(by_cross > 100 && by_trade > 100 && behind > 1000 && partial > 100,
                "{by_cross} {by_trade} {behind} {partial}");
    }

    // P-13t: the record of every order (trace.rs).

    const MS: u64 = 1_000_000;

    /// An event at a whole millisecond.
    fn at(ms: u64, e: Event) -> Event {
        Event { ts: ms * MS, ..e }
    }

    fn tick(ms: u64) -> Event {
        at(ms, ticker(0.0, 70_000.0))
    }

    /// Stop asking the strategy, so nothing is canceled, and keep spot fresh.
    fn left_alone(mut sim: Sim) -> Sim {
        sim.next_eval = u64::MAX;
        sim.cfg.max_spot_age_ms = 1_000_000;
        sim
    }

    /// (order, nanoseconds, what happened) up to the end of the data. Money is
    /// rounded to 1e-9, and P(Up) must be the 0.5 of an unmoved price.
    fn history(sim: Sim) -> Vec<(u64, u64, Did)> {
        let nano = |x: f64| (x * 1e9).round() / 1e9;
        sim.finish_with_orders().unwrap().1.into_iter().map(|e| {
            let kind = match e.kind {
                Did::Decided { hundredths, p_up } => {
                    close(p_up, 0.5);
                    Did::Decided { hundredths, p_up: 0.5 }
                }
                Did::Fill { hundredths, price, fee, cause } =>
                    Did::Fill { hundredths, price: nano(price), fee: nano(fee), cause },
                kind => kind,
            };
            (e.order, e.ts_ns, kind)
        }).collect()
    }

    fn decided(order: u64, hundredths: i64) -> (u64, u64, Did) {
        (order, 1_000_000 * MS, Did::Decided { hundredths, p_up: 0.5 })
    }

    fn ended(order: u64, ns: u64, reason: EndReason, left: i64) -> (u64, u64, Did) {
        (order, ns, Did::Ended { reason, left })
    }

    /// Check 1. Up is offered at 40c, 4 shares. Decided at 1000.0 s, arriving
    /// at 1000.1 s.
    #[test]
    fn every_ending_has_its_reason_and_its_own_time() {
        const DECIDED: u64 = 1_000_000 * MS;
        const DUE: u64 = 1_000_100 * MS;
        let live = (1, DUE, Did::Live { ahead: 0 });
        let four = |cause| Did::Fill { hundredths: 400, price: 0.40, fee: 0.048, cause };
        let resting = || scripted(vec![vec![up(10.0, 0.30, true)]], 1000.0);

        // Filled: a taker for just what is offered. The fee is 5% * 4 * 0.4 * 0.6.
        let mut sim = scripted(vec![vec![up(4.0, 0.5, false)]], 1000.0);
        sim.update(&tick(1_000_200)).unwrap();
        assert_eq!(history(sim), [decided(1, 400), (1, DUE, four(Cause::Offer)), ended(1, DUE, EndReason::Filled, 0)]);

        // Cancelled: a taker gets 4 of 10, or nothing if its limit is under 40c.
        for (limit, expected) in [
            (0.5, vec![(1, DUE, four(Cause::Offer)), ended(1, DUE, EndReason::Cancelled, 600)]),
            (0.3995, vec![ended(1, DUE, EndReason::Cancelled, 1000)]),
        ] {
            let mut sim = scripted(vec![vec![up(10.0, limit, false)]], 1000.0);
            sim.update(&tick(1_000_200)).unwrap();
            assert_eq!(history(sim), [vec![decided(1, 1000)], expected].concat());
        }

        // Cancelled: a bid, replaced by nothing at 1001.0 s.
        let mut sim = resting();
        for ms in [1_001_000, 1_002_000] {
            sim.update(&tick(ms)).unwrap();
        }
        assert_eq!(history(sim), [decided(1, 1000), live, (1, 1_001_000 * MS, Did::CancelSent { due_ns: 1_001_100 * MS }),
                                  ended(1, 1_001_100 * MS, EndReason::Cancelled, 1000)]);

        // Rejected: post-only at the offer.
        let mut sim = scripted(vec![vec![up(10.0, 0.40, true)]], 1000.0);
        sim.update(&tick(1_000_200)).unwrap();
        assert_eq!(history(sim), [decided(1, 1000), (1, DUE, Did::Rejected { reason: RejectReason::WouldTrade }),
                                  ended(1, DUE, EndReason::Rejected, 1000)]);

        // Market closed at 1300 s, though the next event is a second later.
        let mut sim = left_alone(resting());
        sim.update(&tick(1_301_000)).unwrap();
        assert_eq!(history(sim), [decided(1, 1000), live, ended(1, 1_300_000 * MS, EndReason::MarketClosed, 1000)]);

        // Late: a bid and a taker that would need ten minutes to arrive.
        let mut sim = scripted(vec![], 1000.0);
        (sim.cfg.latency_ms, sim.cfg.max_spot_age_ms) = (600_000, 1_000_000);
        sim.strat = Box::new(Scripted(std::rc::Rc::new(std::cell::RefCell::new(
            vec![vec![up(4.0, 0.30, true), up(5.0, 0.5, false)]].into()))));
        sim.update(&tick(1_001_000)).unwrap();
        sim.update(&tick(1_301_000)).unwrap();
        assert_eq!(history(sim)[2..], [ended(1, 1_300_000 * MS, EndReason::Late, 400),
                                       ended(2, 1_300_000 * MS, EndReason::Late, 500)]);

        // Data gap: a lost connection; a skipped update number; and spot, last
        // seen at 1000.0 s, one nanosecond past its five seconds.
        let numbered = |seq: u64| {
            let mut c = change("D", "BUY", "0.50", "1");
            (c["price_changes"][0]["epoch"], c["price_changes"][0]["seq"]) = (json!("e"), json!(seq));
            at(1_000_500 + seq, poly(0.0, c))
        };
        for (events, end) in [
            (vec![at(1_000_500, ev(0.0, POLY_WS_CONN, Kind::WsClose))], 1_000_500 * MS),
            (vec![numbered(10), numbered(12)], 1_000_512 * MS),
            (vec![at(1_010_000, ev(0.0, 21, Kind::Timer))], 1_005_000 * MS + 1),
        ] {
            let mut sim = resting();
            sim.next_eval = u64::MAX;
            for e in events {
                sim.update(&e).unwrap();
            }
            assert_eq!(history(sim), [decided(1, 1000), live, ended(1, end, EndReason::DataGap, 1000)]);
        }

        // Crossed book, on the other outcome.
        let mut sim = resting();
        sim.update(&at(1_000_500, poly(0.0, snapshot("D", "0.70", "0.62")))).unwrap();
        assert_eq!(history(sim), [decided(1, 1000), live, ended(1, 1_000_500 * MS, EndReason::CrossedBook, 1000)]);

        // A bid and a taker due at the instant of a loss recorded behind
        // another event of that instant.
        let mut sim = scripted(vec![vec![up(4.0, 0.30, true), up(5.0, 0.5, false)]], 1000.0);
        sim.boundary_ahead(DUE, POLY_WS_CONN);
        sim.update(&at(1_000_100, ev(0.0, 21, Kind::Timer))).unwrap();
        sim.update(&at(1_000_100, ev(0.0, POLY_WS_CONN, Kind::WsClose))).unwrap();
        assert_eq!(history(sim)[2..], [ended(2, DUE, EndReason::DataGap, 500), ended(1, DUE, EndReason::DataGap, 400)]);

        // Filled, then the book crosses in the same message: it ended once.
        let mut sim = resting();
        let both = json!([sale("U", "SELL", "0.30", "10"), snapshot("D", "0.70", "0.62")]);
        sim.update(&at(1_000_500, poly(0.0, both))).unwrap();
        let bought = Did::Fill { hundredths: 1000, price: 0.30, fee: 0.0, cause: Cause::Trade };
        assert_eq!(history(sim), [decided(1, 1000), live, (1, 1_000_500 * MS, bought),
                                  ended(1, 1_000_500 * MS, EndReason::Filled, 0)]);

        // End of data: before the bid arrives, and after.
        assert_eq!(history(resting()), [decided(1, 1000), ended(1, DECIDED, EndReason::EndOfData, 1000)]);
        let mut sim = resting();
        sim.update(&tick(1_000_900)).unwrap();
        assert_eq!(history(sim), [decided(1, 1000), live, ended(1, 1_000_900 * MS, EndReason::EndOfData, 1000)]);

        // Out of cash: $1 pays for 2.5 of the 5 shares sold at 40c.
        let mut sim = left_alone(queued("front", &[], vec![vec![bid(10.0, 0.40)]]));
        sim.update(&tick(1_000_200)).unwrap();
        sim.paper.cash = 1.0;
        sim.update(&at(1_000_300, poly(0.0, sale("U", "SELL", "0.40", "5")))).unwrap();
        let bought = Did::Fill { hundredths: 250, price: 0.40, fee: 0.0, cause: Cause::Trade };
        assert_eq!(history(sim), [decided(1, 1000), live, (1, 1_000_300 * MS, bought),
                                  ended(1, 1_000_300 * MS, EndReason::OutOfCash, 750)]);
    }

    /// Orders that never leave, or leave smaller than asked.
    #[test]
    fn refused_and_trimmed_orders_are_recorded() {
        let now = 1_000_000 * MS;
        let trimmed = |order, hundredths, reason| (order, now, Did::Trimmed { hundredths, reason });
        let refused = |order, wanted, reason| {
            [decided(order, wanted), (order, now, Did::Rejected { reason }), ended(order, now, EndReason::Rejected, wanted)]
        };
        // max_shares is 10.
        let sim = scripted(vec![vec![up(1000.0, 0.5, false), up(7.0, 0.3, true)]], 1000.0);
        assert_eq!(history(sim)[..5], [vec![decided(1, 100_000), trimmed(1, 1000, TrimReason::ShareLimit)],
                                       refused(2, 700, RejectReason::ShareLimit).to_vec()].concat());
        // $5 buys 9.75 at a worst cost of 0.5125 each. That leaves $0.003.
        let sim = scripted(vec![vec![up(9.9, 0.5, false), up(0.1, 0.5, false)]], 5.0);
        assert_eq!(history(sim)[..5], [vec![decided(1, 990), trimmed(1, 975, TrimReason::Cash)],
                                       refused(2, 10, RejectReason::Cash).to_vec()].concat());
        let sim = scripted(vec![vec![up(5.0, 1.5, true), up(0.005, 0.3, true)]], 1000.0);
        assert_eq!(history(sim), [refused(1, 500, RejectReason::Invalid), refused(2, 0, RejectReason::TooSmall)].concat());
    }

    /// The parts that name an order, and a taker's limit between two ticks.
    #[test]
    fn events_name_their_order() {
        let down = Intent { outcome: Outcome::Down, ..up(2.0, 0.4538, false) };
        let events = scripted(vec![vec![up(1.0, 0.3, true), down]], 1000.0).finish_with_orders().unwrap().1;
        let names: Vec<_> = events.iter().map(|e| (e.order, e.window, e.outcome, e.maker, e.price_ticks)).collect();
        let (a, b) = ((1, 1000, Outcome::Up, true, 300), (2, 1000, Outcome::Down, false, 453));
        assert_eq!(names, [a, b, b, a]); // both decided, then takers and bids end with the data
    }

    /// Check 2: 3 of 10 from a trade, 4 from an offer, then the rest.
    #[test]
    fn partial_fills_name_their_cause_and_add_up() {
        let mut sim = left_alone(queued("front", &[], vec![vec![bid(10.0, 0.40)]]));
        for (ms, msg) in [(1_000_300, sale("U", "SELL", "0.40", "3")), (1_000_400, change("U", "SELL", "0.39", "4")),
                          (1_000_500, sale("D", "BUY", "0.60", "9"))] {
            sim.update(&at(ms, poly(0.0, msg))).unwrap();
        }
        let fill = |ms: u64, hundredths, cause| (1, ms * MS, Did::Fill { hundredths, price: 0.40, fee: 0.0, cause });
        assert_eq!(history(sim), [
            decided(1, 1000), (1, 1_000_100 * MS, Did::Live { ahead: 0 }),
            fill(1_000_300, 300, Cause::Trade), fill(1_000_400, 400, Cause::Offer), fill(1_000_500, 300, Cause::Trade),
            ended(1, 1_000_500 * MS, EndReason::Filled, 0),
        ]);
    }

    /// Check 3: 50 bid at 40c when our 30 arrive at 42c, so 50 are ahead.
    #[test]
    fn a_queue_is_recorded_step_by_step() {
        let mut sim = left_alone(queued("back", &[("0.40", "50")], vec![vec![bid(30.0, 0.42)]]));
        for (ms, msg) in [
            (1_000_300, change("U", "SELL", "0.41", "30")), // 50 - 30 = 20 ahead
            (1_000_400, change("U", "SELL", "0.41", "30")), // the same 30: no step
            (1_000_500, change("U", "BUY", "0.40", "5")),   // others cancel: no step
            (1_000_600, sale("U", "SELL", "0.42", "5")),    // 20 - 5 = 15 ahead
            (1_000_700, change("U", "SELL", "0.41", "70")), // 40 new: 15 to them, 25 to us
            (1_000_800, sale("U", "SELL", "0.42", "50")),   // our last 5
        ] {
            sim.update(&at(ms, poly(0.0, msg))).unwrap();
        }
        let queue = |ms: u64, ahead, cause| (1, ms * MS, Did::Queue { ahead, cause });
        let fill = |ms: u64, hundredths, cause| (1, ms * MS, Did::Fill { hundredths, price: 0.42, fee: 0.0, cause });
        assert_eq!(history(sim), [
            decided(1, 3000), (1, 1_000_100 * MS, Did::Live { ahead: 5000 }),
            queue(1_000_300, 2000, Cause::Offer), queue(1_000_600, 1500, Cause::Trade), queue(1_000_700, 0, Cause::Offer),
            fill(1_000_700, 2500, Cause::Offer), fill(1_000_800, 500, Cause::Trade),
            ended(1, 1_000_800 * MS, EndReason::Filled, 0),
        ]);
    }

    /// Everything a complete record must satisfy, against the ledger and the
    /// report. Counts endings and refusals in `seen`.
    fn check_record(events: &[OrderEvent], fills: &[crate::lab::paper::Fill], r: &Report, name: &str,
                    seen: &mut BTreeMap<String, u64>) {
        // The ledger's fills, in its order and to the last bit.
        let recorded: Vec<_> = events.iter().filter_map(|e| match e.kind {
            Did::Fill { hundredths, price, fee, .. } => Some((e.ts_ns, e.window, e.outcome, hundredths, price, fee)),
            _ => None,
        }).collect();
        let ledger: Vec<_> = fills.iter().map(|f| (f.ts, f.window, f.outcome, to_cents(f.shares), f.avg_price, f.fee)).collect();
        assert!(recorded == ledger, "{name}: {} recorded fills, {} in the ledger", recorded.len(), ledger.len());
        assert_eq!(recorded.len(), r.fills as usize, "{name}");

        let mut orders: BTreeMap<u64, Vec<&OrderEvent>> = BTreeMap::new();
        for e in events {
            orders.entry(e.order).or_default().push(e);
        }
        assert!(orders.keys().copied().eq(1..=orders.len() as u64), "{name}: numbers skipped");
        let (mut dropped, mut late) = (0, 0);
        for (order, es) in orders {
            let at = format!("{name} order {order}: {es:?}");
            let id = |e: &OrderEvent| (e.window, e.outcome, e.maker, e.price_ticks);
            assert!(es.windows(2).all(|p| p[0].ts_ns <= p[1].ts_ns && id(p[0]) == id(p[1])), "{at}");
            let Did::Decided { hundredths: mut size, .. } = es[0].kind else { panic!("{at}") };
            let (mut filled, mut line, mut live, mut cancel, mut refused) = (0, 0, !es[0].maker, u64::MAX, false);
            for (i, e) in es[1..].iter().enumerate() {
                let last = i + 2 == es.len();
                assert_eq!(last, matches!(e.kind, Did::Ended { .. }), "{at}");
                match e.kind {
                    Did::Decided { .. } => panic!("{at}"),
                    Did::Trimmed { hundredths, .. } => {
                        assert!(0 < hundredths && hundredths < size && filled == 0, "{at}");
                        size = hundredths;
                    }
                    Did::Live { ahead } => (live, line) = (true, ahead),
                    Did::Queue { ahead, .. } => {
                        assert!(live && 0 <= ahead && ahead < line && e.ts_ns < cancel, "{at}");
                        line = ahead;
                    }
                    Did::Fill { hundredths, .. } => {
                        assert!(live && line == 0 && hundredths > 0 && e.ts_ns < cancel, "{at}");
                        filled += hundredths;
                    }
                    Did::CancelSent { due_ns } => {
                        assert!(e.maker && cancel == u64::MAX, "{at}");
                        cancel = due_ns;
                    }
                    Did::Rejected { reason } => {
                        refused = true;
                        *seen.entry(format!("{reason:?}")).or_default() += 1;
                    }
                    Did::Ended { reason, left } => {
                        assert_eq!(filled + left, size, "{at}");
                        assert_eq!(refused, reason == EndReason::Rejected, "{at}");
                        assert_eq!(left == 0 && filled > 0, reason == EndReason::Filled, "{at}");
                        dropped += u64::from(matches!(reason, EndReason::DataGap | EndReason::CrossedBook));
                        late += u64::from(!e.maker && matches!(reason, EndReason::Late | EndReason::EndOfData));
                        *seen.entry(format!("{reason:?}")).or_default() += 1;
                    }
                }
            }
        }
        assert_eq!((dropped, late), (r.exclusions.dropped_orders, r.late_orders), "{name}");
    }

    /// A random session with every kind of trouble. Even seeds are short of
    /// cash and shares.
    fn troubled(seed: u64, queue: &str, record: bool) -> Sim {
        let mut pair = Pair::new(seed, true);
        let mut x = Rng(seed ^ 0x5678);
        let mut sim = pair.build(queue);
        if seed % 2 == 0 {
            (sim.cfg.max_shares, sim.paper.cash, sim.fees.maker) = (25.0, 40.0, 0.02);
        }
        // Asked less often, bids rest for longer.
        if seed % 4 > 1 { sim.cfg.eval_ms = 4000; }
        if record { sim.record_orders(); }
        sim.strat = Box::new(Random(Rng(seed ^ 0xabcd)));
        for _ in 0..1500 {
            // Now and then quiet for longer than a spot price lasts.
            if x.below(200) == 0 { pair.ms += 6000; }
            // Markets are long; skip to the last seconds of some.
            if x.below(200) == 0 { pair.ms = pair.ms.max(pair.ms / 300_000 * 300_000 + 297_000); }
            let e = pair.next();
            if is_boundary(&e) && x.below(2) == 0 {
                // The connection was lost behind another event of its instant.
                sim.boundary_ahead(e.ts, e.conn);
                sim.update(&Event { ts: e.ts, conn: 21, kind: Kind::Timer }).unwrap();
            }
            sim.update(&e).unwrap();
        }
        sim.advance(sim.now); // as `finish` will, so that the ledger is final
        sim
    }

    /// Checks 4 and 5.
    #[test]
    fn random_sessions_record_every_order_and_change_nothing() {
        let mut seen = BTreeMap::new();
        for seed in 0..32 {
            for queue in ["front", "back"] {
                let name = format!("seed {seed} {queue}");
                let (off, on) = (troubled(seed, queue, false), troubled(seed, queue, true));
                let fills = on.paper.fills.clone();
                let ((plain, none), (report, events)) = (off.finish_with_orders().unwrap(), on.finish_with_orders().unwrap());
                assert_eq!((format!("{plain:?}"), none), (format!("{report:?}"), vec![]), "{name}");
                println!("REPORT {name} {report:?}"); // to compare with another build
                check_record(&events, &fills, &report, &name, &mut seen);
            }
        }
        for reason in ["Filled", "Rejected", "Cancelled", "MarketClosed", "Late", "DataGap", "CrossedBook", "EndOfData",
                       "ShareLimit", "Cash", "WouldTrade"] {
            assert!(seen.get(reason).is_some_and(|&n| n > 3), "{reason}: {seen:?}");
        }
    }

    /// Check 5 on a real recording, which is not in the repository:
    ///
    ///   LAB_RECORDING=dir LAB_CONFIGS=dir cargo test --release --bin hft \
    ///       record_changes_nothing_on_a_recording -- --ignored --nocapture
    #[test]
    #[ignore = "needs a recording"]
    fn record_changes_nothing_on_a_recording() {
        use crate::lab::merge::MergedReader;
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let mut paths: Vec<_> = std::fs::read_dir(var("LAB_CONFIGS")).unwrap()
            .map(|e| e.unwrap().path().to_str().unwrap().to_string()).collect();
        paths.sort();
        // Off and on take turns, so both see the very same events.
        let mut sims: Vec<Sim> = paths.iter().flat_map(|p| [false, true].map(|on| {
            let mut sim = Sim::new(Config::load(p).unwrap()).unwrap();
            if on { sim.record_orders(); }
            sim
        })).collect();
        assert!(!sims.is_empty());
        MergedReader::open_dir(&var("LAB_RECORDING"), false).unwrap().replay(&mut sims).unwrap();
        let (mut seen, mut sims) = (BTreeMap::new(), sims.into_iter());
        while let (Some(off), Some(mut on)) = (sims.next(), sims.next()) {
            on.advance(on.now);
            let fills = on.paper.fills.clone();
            let ((plain, none), (report, events)) = (off.finish_with_orders().unwrap(), on.finish_with_orders().unwrap());
            assert_eq!((format!("{plain:?}"), none), (format!("{report:?}"), vec![]));
            println!("ROW {}", report.row());
            check_record(&events, &fills, &report, &report.name, &mut seen);
        }
        println!("{seen:?}");
    }
}

//! `hft lab explain`: one market of one config, in plain sentences.
//!
//!   hft lab explain [--allow-incomplete] DIR CONFIG --market START
//!                   [--order N] [--predict]
//!
//! It replays the recording with trading limited to that market and writes out
//! the order record (trace.rs) and the report. Every order rule stays in the
//! simulator: nothing here works out what should have happened.
//!
//! `--predict` shows one order up to the moment it reaches the book, then
//! stops, and prints nothing that would give away what came next.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use super::config::Config;
use super::merge::MergedReader;
use super::sim::{Exclusions, Report, Sim, Status};
use super::trace::{Cause, EndReason, OrderEvent, OrderEventKind as Did, RejectReason, TrimReason};
use crate::Error;

const NS: u64 = 1_000_000_000;

struct Args {
    dir: String,
    config: String,
    market: u64,
    order: Option<u64>,
    predict: bool,
    allow_incomplete: bool,
}

fn parse(args: &[String]) -> Result<Args, Error> {
    let (mut market, mut order) = (None, None);
    let (mut predict, mut allow_incomplete) = (false, false);
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut number = || -> Result<u64, Error> {
            let v = it.next().ok_or(super::USAGE)?;
            v.parse().map_err(|_| format!("{a} needs a whole number, not {v}").into())
        };
        match a.as_str() {
            "--market" if market.is_none() => market = Some(number()?),
            "--order" if order.is_none() => order = Some(number()?),
            "--predict" if !predict => predict = true,
            "--allow-incomplete" if !allow_incomplete => allow_incomplete = true,
            a if !a.starts_with('-') => rest.push(a.to_string()),
            _ => return Err(super::USAGE.into()),
        }
    }
    let ([dir, config], Some(market)) = (rest.as_slice(), market) else { return Err(super::USAGE.into()) };
    Ok(Args { dir: dir.clone(), config: config.clone(), market, order, predict, allow_incomplete })
}

pub(super) fn cli(args: &[String]) -> Result<(), Error> {
    let args = parse(args)?;
    // Built whole before printing, so a failed run prints nothing.
    let text = explain(&args)?;
    let out = &mut std::io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(())
}

fn explain(args: &Args) -> Result<String, Error> {
    let mut cfg = super::resolved(&args.config)?;
    cfg.verbose = false;
    let start = args.market;
    let outside = start < cfg.first_window || (cfg.last_window != 0 && start > cfg.last_window);
    // A start that cannot be a range matches no market and is reported below.
    if (1..=u64::MAX / NS).contains(&start) {
        (cfg.first_window, cfg.last_window) = (start, start);
    }
    let mut sim = Sim::new(cfg.clone())?;
    sim.record_orders();
    let mut events = MergedReader::open_dir(&args.dir, args.allow_incomplete)?;
    events.replay(std::slice::from_mut(&mut sim))?;
    let markets = sim.markets();
    let (report, record) = sim.finish_with_orders()?;

    let Some(&(_, end, status)) = markets.iter().find(|m| m.0 == start) else {
        let list: Vec<String> = markets.iter().map(|m| format!("{} ({})", m.0, date_time(m.0))).collect();
        let list = if list.is_empty() { "none".into() } else { list.join(", ") };
        return Err(format!("no market starts at {start}; markets in this recording: {list}").into());
    };

    let mut orders: BTreeMap<u64, Vec<&OrderEvent>> = BTreeMap::new();
    for e in record.iter().filter(|e| e.window == start) {
        orders.entry(e.order).or_default().push(e);
    }
    let chosen = match args.order {
        Some(n) => {
            let Some(events) = orders.get(&n) else {
                return Err(format!("no order {n} in market {start}; {}", existing(&orders)).into());
            };
            Some((n, events.as_slice()))
        }
        // With no number, predict the first order that reached the exchange.
        None if args.predict => orders.iter()
            .find(|(_, e)| went_live(e))
            .or_else(|| orders.iter().find(|(_, e)| !never_sent(e)))
            .or_else(|| orders.iter().next())
            .map(|(&n, e)| (n, e.as_slice())),
        None => None,
    };

    let mut out = String::new();
    heading(&mut out, start, end, &cfg)?;
    if outside {
        writeln!(out, "The config's first_window/last_window leaves this market out; it is replayed anyway.")?;
    }
    if let Some(ns) = events.cutoff_ns {
        writeln!(out, "INCOMPLETE: the recording is cut off; replay stopped at {} UTC.", date_time(ns / NS))?;
    }
    if args.predict {
        match chosen {
            Some((n, events)) => predict(&mut out, n, events, cfg.latency_ms)?,
            None => writeln!(out, "\nNo orders: the strategy never asked for one in this market.")?,
        }
        return Ok(out);
    }
    writeln!(out, "\n{}", settled(status))?;
    left_out(&mut out, &report)?;
    writeln!(out, "\nOrders")?;
    match chosen {
        Some((n, events)) => paragraph(&mut out, n, events)?,
        None if orders.is_empty() => writeln!(out, "No orders: the strategy never asked for one in this market.")?,
        None => all_orders(&mut out, &orders)?,
    }
    totals(&mut out, &report)?;
    Ok(out)
}

fn heading(out: &mut String, start: u64, end: u64, cfg: &Config) -> std::fmt::Result {
    writeln!(out, "Market {start}: {} to {} UTC", date_time(start), date_time(end))?;
    writeln!(out, "Config {}: strategy {}, an order takes {} ms to arrive, maker_queue {}.",
             cfg.name, cfg.strategy, cfg.latency_ms, cfg.maker_queue)?;
    writeln!(out, "Only this market is traded, starting with the full budget of ${:.2}, so orders can differ \
                   from a run over the whole recording, where cash is shared between markets.", cfg.budget)?;
    if cfg.strategy == "fair_value_maker" && cfg.maker_queue == "front" {
        writeln!(out, "Note: {}", super::FRONT_QUEUE_NOTE)?;
    }
    writeln!(out, "\nA bid waits in the book for a seller. A taker buys at once from what sellers offer and \
                   gives up on the rest.\n\"Ahead\" is how many shares other buyers get before our bid does. \
                   All times are UTC.")
}

fn settled(status: Status) -> &'static str {
    match status {
        Status::Official(true) => "Settled: Up won (official result). Each Up share pays $1, each Down share nothing.",
        Status::Official(false) => "Settled: Down won (official result). Each Down share pays $1, each Up share nothing.",
        Status::Conflicting => "Not settled: official results disagree, so we do not pick one.",
        Status::Estimated(true) => "No official result. Our BTC prices suggest Up won; money from that guess is listed apart.",
        Status::Estimated(false) => "No official result. Our BTC prices suggest Down won; money from that guess is listed apart.",
        Status::Unknown => "Not settled: there is no result, and too little price data to guess one.",
    }
}

/// What the run skipped or removed, one line for each count above zero.
fn left_out(out: &mut String, r: &Report) -> std::fmt::Result {
    // Named one by one, so a new counter cannot be left unexplained.
    let Exclusions {
        missing_spot, stale_spot, missing_book, missing_reference, ignored_deltas, dropped_orders,
        crossed_books, outdated_updates, sequence_gaps, unsequenced_updates, order_drops: _,
    } = r.exclusions;
    let market = [
        (missing_spot, "decision times skipped, no BTC price yet"),
        (stale_spot, "decision times skipped, BTC price too old"),
        (missing_book, "decision times skipped, order book not available"),
        (missing_reference, "decision times skipped, starting BTC price not recorded"),
        (dropped_orders, "orders removed because the data could not be trusted"),
        (r.late_orders, "taker orders that never arrived in time"),
        (r.fee_mismatch as u64, "markets whose recorded fee differs from the fee charged"),
    ];
    let session = [
        (ignored_deltas, "book changes ignored: there was no trusted book to apply them to"),
        (crossed_books, "times a book looked crossed (a bid at or above an offer) and was thrown away"),
        (outdated_updates, "book updates ignored: the book was already newer"),
        (sequence_gaps, "times a book update went missing and the book was set aside"),
        (unsequenced_updates, "book changes used without an update number to check them"),
    ];
    let shares = [
        (r.trimmed_shares, "shares asked for beyond max_shares and not ordered"),
        (r.depth_blocked, "shares takers missed because we had already bought them"),
    ];
    writeln!(out, "\nLeft out")?;
    let mut any = false;
    for (n, what) in market.into_iter().filter(|c| c.0 > 0) {
        writeln!(out, "  {what}: {n}")?;
        any = true;
    }
    for (n, what) in shares.into_iter().filter(|c| c.0 > 0.0) {
        writeln!(out, "  {what}: {n:.2}")?;
        any = true;
    }
    if !any {
        writeln!(out, "  Nothing in this market.")?;
    }
    if session.iter().any(|c| c.0 > 0) {
        writeln!(out, "Over the whole recording, not only this market:")?;
        for (n, what) in session.into_iter().filter(|c| c.0 > 0) {
            writeln!(out, "  {what}: {n}")?;
        }
    }
    Ok(())
}

fn totals(out: &mut String, r: &Report) -> std::fmt::Result {
    writeln!(out, "\nTotals for this market")?;
    writeln!(out, "  fills {}, fees {}", r.fills, dollars(r.fees))?;
    writeln!(out, "  profit on an official result {}", dollars(r.pnl))?;
    writeln!(out, "  profit on a guessed result {}", dollars(r.est_pnl))?;
    writeln!(out, "  paid for shares still not settled {}", dollars(r.open_cost))?;
    writeln!(out, "  paid out on a result later disputed {}", dollars(r.conflict_paid))?;
    writeln!(out, "  cash {} at the start, {} at the end", dollars(r.start_cash), dollars(r.end_cash))
}

/// The reason an order was refused, if it was.
fn refusal(events: &[&OrderEvent]) -> Option<RejectReason> {
    events.iter().find_map(|e| match e.kind {
        Did::Rejected { reason } => Some(reason),
        _ => None,
    })
}

/// Refused before it left us.
fn never_sent(events: &[&OrderEvent]) -> bool {
    refusal(events).is_some_and(|r| match r {
        RejectReason::Invalid | RejectReason::ShareLimit | RejectReason::Cash | RejectReason::TooSmall => true,
        RejectReason::WouldTrade => false,
    })
}

fn went_live(events: &[&OrderEvent]) -> bool {
    events.iter().any(|e| matches!(e.kind, Did::Live { .. }))
}

fn rejected(reason: RejectReason) -> &'static str {
    match reason {
        RejectReason::Invalid => "refused, never sent: the price or size was not usable",
        RejectReason::ShareLimit => "refused, never sent: no room left under max_shares, which counts shares held and on order",
        RejectReason::Cash => "refused, never sent: no cash left that other orders had not set aside",
        RejectReason::TooSmall => "refused, never sent: a bid must be for at least 0.01 shares",
        RejectReason::WouldTrade => "refused on arrival: a seller was already offering at or below our price, and this bid may only wait",
    }
}

fn trimmed(reason: TrimReason) -> &'static str {
    match reason {
        TrimReason::ShareLimit => "to stay within max_shares",
        TrimReason::Cash => "because the free cash paid for no more",
    }
}

fn ended(reason: EndReason, maker: bool, left: i64) -> String {
    let left = shares(left);
    match reason {
        EndReason::Filled => "done: filled completely".into(),
        EndReason::Rejected => "ended: refused, so it bought nothing".into(),
        EndReason::Cancelled if maker => format!("cancelled with {left} unfilled"),
        EndReason::Cancelled => format!("done: a taker does not wait, so the other {left} was given up"),
        EndReason::MarketClosed => format!("the market closed while the bid was still waiting; {left} unfilled"),
        EndReason::Late => format!("the market closed before the order arrived; {left} unfilled"),
        EndReason::DataGap => format!(
            "removed: data was lost (a disconnect, a skipped update or an old BTC price), so what happened next \
             is unknown; {left} unfilled"),
        EndReason::CrossedBook => format!(
            "removed: the book looked crossed (a bid at or above an offer), so it was not trusted; {left} unfilled"),
        EndReason::EndOfData => format!("the recording stopped here; {left} unfilled"),
        EndReason::OutOfCash => format!("stopped: the cash ran out partway through a fill; {left} unfilled"),
    }
}

fn title(n: u64, events: &[&OrderEvent]) -> String {
    let Some(e) = events.first() else { return format!("Order {n}") };
    let wanted = events.iter().find_map(|e| match e.kind {
        Did::Decided { hundredths, .. } => Some(shares(hundredths)),
        _ => None,
    }).unwrap_or_default();
    let price = ticks(e.price_ticks);
    if e.maker {
        format!("Order {n}  bid: {wanted} {:?} at {price}", e.outcome)
    } else {
        format!("Order {n}  taker: buy {wanted} {:?} at up to {price}", e.outcome)
    }
}

/// One line for each event, in the order the simulator recorded them.
fn lines(out: &mut String, events: &[&OrderEvent]) -> std::fmt::Result {
    // Shares ahead at the last event that said, to show what each step used.
    let mut queue = 0;
    for e in events {
        let text = match e.kind {
            Did::Decided { p_up, .. } => format!("decided (the model's chance of Up: {:.1}%)", p_up * 100.0),
            Did::Trimmed { hundredths, reason } =>
                format!("cut to {} before sending, {}", shares(hundredths), trimmed(reason)),
            Did::Live { ahead } => {
                queue = ahead;
                format!("reached the book with {} ahead", shares(ahead))
            }
            Did::Rejected { reason } => rejected(reason).into(),
            Did::Queue { ahead, cause } => {
                let used = shares(queue - ahead);
                queue = ahead;
                let what = match cause {
                    Cause::Trade => format!("a trade: {used} of it went to buyers ahead of us"),
                    Cause::Offer => format!("shares offered at our price or lower: {used} went to buyers ahead of us"),
                };
                format!("{what}; {} still ahead", shares(ahead))
            }
            Did::Fill { hundredths, price, fee, cause } => {
                let from = match cause {
                    Cause::Trade => "from a trade",
                    Cause::Offer => "from shares on offer",
                };
                format!("filled {} at {} {from}, fee {}", shares(hundredths), average(price), dollars(fee))
            }
            Did::CancelSent { due_ns } => format!(
                "cancel sent, as a new decision replaces old bids; it arrives at {}, and the bid can fill until then",
                clock(due_ns)),
            Did::Ended { reason, left } => ended(reason, e.maker, left),
        };
        writeln!(out, "  {}  {text}", clock(e.ts_ns))?;
    }
    Ok(())
}

fn paragraph(out: &mut String, n: u64, events: &[&OrderEvent]) -> std::fmt::Result {
    writeln!(out, "{}", title(n, events))?;
    lines(out, events)
}

/// Every order in number order, which is the order they were decided. A run
/// of orders refused for one reason shares a line.
fn all_orders(out: &mut String, orders: &BTreeMap<u64, Vec<&OrderEvent>>) -> std::fmt::Result {
    let orders: Vec<_> = orders.iter().collect();
    for run in orders.chunk_by(|a, b| refusal(a.1).is_some() && refusal(a.1) == refusal(b.1)) {
        match (run, refusal(run[0].1)) {
            ([first, .., last], Some(reason)) => {
                let at = |events: &[&OrderEvent]| events.first().map_or_else(String::new, |e| clock(e.ts_ns));
                writeln!(out, "Orders {} to {} ({} orders), decided {} to {}\n  each {}",
                         first.0, last.0, run.len(), at(first.1), at(last.1), rejected(reason))?;
            }
            _ => paragraph(out, *run[0].0, run[0].1)?,
        }
    }
    Ok(())
}

/// One order up to the moment it reaches the book (a bid) or is sent (a
/// taker, which acts the instant it arrives). Nothing later is shown.
fn predict(out: &mut String, n: u64, events: &[&OrderEvent], latency_ms: u64) -> std::fmt::Result {
    let live = events.iter().position(|e| matches!(e.kind, Did::Live { .. }));
    let shown: Vec<&OrderEvent> = match live {
        Some(i) => events[..=i].to_vec(),
        None => events.iter().copied()
            .take_while(|e| matches!(e.kind, Did::Decided { .. } | Did::Trimmed { .. } | Did::CancelSent { .. }))
            .collect(),
    };
    writeln!(out, "\n{}", title(n, events))?;
    lines(out, &shown)?;
    let question = if live.is_some() {
        "The bid is now waiting. Will it fill? How much, and what ends it?".into()
    } else if never_sent(events) {
        "This order never reached the book. Why not?".into()
    } else if events.first().is_some_and(|e| e.maker) {
        format!("The bid takes {latency_ms} ms to arrive. What happens to it?")
    } else {
        format!("The order takes {latency_ms} ms to arrive. What does it buy?")
    };
    writeln!(out, "\n{question}\nRun again without --predict to see.")
}

/// Which order numbers exist, as ranges.
fn existing(orders: &BTreeMap<u64, Vec<&OrderEvent>>) -> String {
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for &n in orders.keys() {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == n => *last = n,
            _ => ranges.push((n, n)),
        }
    }
    let list: Vec<String> = ranges.iter()
        .map(|&(a, b)| if a == b { a.to_string() } else { format!("{a} to {b}") })
        .collect();
    if list.is_empty() { "it has no orders".into() } else { format!("its orders are {}", list.join(", ")) }
}

/// Hundredths of a share, to two decimals.
fn shares(hundredths: i64) -> String {
    let sign = if hundredths < 0 { "-" } else { "" };
    let n = hundredths.unsigned_abs();
    format!("{sign}{}.{:02}", n / 100, n % 100)
}

/// A price in ticks of $0.001: two decimals unless it needs the third.
fn ticks(t: i64) -> String {
    let sign = if t < 0 { "-" } else { "" };
    let n = t.unsigned_abs();
    if n % 10 == 0 {
        format!("{sign}{}.{:02}", n / 1000, n % 1000 / 10)
    } else {
        format!("{sign}{}.{:03}", n / 1000, n % 1000)
    }
}

/// A taker's average price need not be a whole tick: up to four decimals.
fn average(price: f64) -> String {
    let mut s = format!("{price:.4}");
    while s.ends_with('0') && s.find('.').is_some_and(|dot| s.len() - dot > 3) {
        s.pop();
    }
    s
}

/// Dollars to four decimals, without a "-0.0000".
fn dollars(x: f64) -> String {
    let x = if x.abs() < 0.00005 { 0.0 } else { x };
    format!("{}${:.4}", if x < 0.0 { "-" } else { "" }, x.abs())
}

/// The UTC time of day of a nanosecond timestamp, to the millisecond.
fn clock(ns: u64) -> String {
    let ms = ns / 1_000_000;
    let s = ms / 1000 % 86_400;
    format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, ms % 1000)
}

/// Unix seconds as a UTC date and time.
fn date_time(secs: u64) -> String {
    // Days since 1970 to a calendar date, by Howard Hinnant's civil_from_days.
    let z = secs / 86_400 + 719_468;
    let (era, day_of_era) = (z / 146_097, z % 146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let s = secs % 86_400;
    format!("{year}-{month:02}-{day:02} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab::strategy::Outcome;

    fn event(order: u64, kind: Did) -> OrderEvent {
        OrderEvent { ts_ns: 0, order, window: 0, outcome: Outcome::Up, maker: true, price_ticks: 405, kind }
    }

    fn text(kinds: &[Did]) -> String {
        let events: Vec<OrderEvent> = kinds.iter().map(|&k| event(1, k)).collect();
        let mut out = String::new();
        paragraph(&mut out, 1, &events.iter().collect::<Vec<_>>()).unwrap();
        out
    }

    /// Every reason, including those no replay here can reach.
    #[test]
    fn every_reason_has_its_own_sentence() {
        use EndReason::*;
        let ends = [Filled, Rejected, Cancelled, MarketClosed, Late, DataGap, CrossedBook, EndOfData, OutOfCash];
        let mut seen = std::collections::BTreeSet::new();
        for reason in ends {
            assert!(seen.insert(text(&[Did::Ended { reason, left: 150 }])), "{reason:?}");
        }
        assert!(seen.iter().any(|s| s.contains("the cash ran out partway through a fill; 1.50 unfilled")));
        for reason in [RejectReason::Invalid, RejectReason::ShareLimit, RejectReason::Cash,
                       RejectReason::TooSmall, RejectReason::WouldTrade] {
            assert!(seen.insert(text(&[Did::Rejected { reason }])), "{reason:?}");
        }
        for reason in [TrimReason::ShareLimit, TrimReason::Cash] {
            assert!(seen.insert(text(&[Did::Trimmed { hundredths: 1, reason }])), "{reason:?}");
        }
    }

    #[test]
    fn queue_steps_show_what_each_took() {
        let out = text(&[
            Did::Live { ahead: 900 },
            Did::Queue { ahead: 700, cause: Cause::Offer },
            Did::Queue { ahead: 100, cause: Cause::Trade },
        ]);
        assert!(out.contains("bid:  Up at 0.405"), "{out}");
        assert!(out.contains("offered at our price or lower: 2.00 went to buyers ahead of us; 7.00 still ahead"), "{out}");
        assert!(out.contains("a trade: 6.00 of it went to buyers ahead of us; 1.00 still ahead"), "{out}");
    }

    #[test]
    fn only_runs_of_one_reason_are_joined() {
        let refused = |n, reason| [event(n, Did::Rejected { reason }), event(n, Did::Ended { reason: EndReason::Rejected, left: 1 })];
        let events: Vec<OrderEvent> = [
            (1, RejectReason::Cash), (2, RejectReason::Cash), (3, RejectReason::ShareLimit), (4, RejectReason::Cash),
        ].into_iter().flat_map(|(n, r)| refused(n, r)).collect();
        let mut orders: BTreeMap<u64, Vec<&OrderEvent>> = BTreeMap::new();
        for e in &events {
            orders.entry(e.order).or_default().push(e);
        }
        let mut out = String::new();
        all_orders(&mut out, &orders).unwrap();
        assert!(out.starts_with("Orders 1 to 2 (2 orders)"), "{out}");
        assert!(out.contains("\nOrder 3 ") && out.contains("\nOrder 4 "), "{out}");
        orders.remove(&2);
        assert_eq!(existing(&orders), "its orders are 1, 3 to 4");
    }

    #[test]
    fn numbers_read_exactly() {
        assert_eq!((shares(5), shares(1234), ticks(400), ticks(5)), ("0.05".into(), "12.34".into(), "0.40".into(), "0.005".into()));
        assert_eq!((average(0.5), average(0.40625), dollars(-1e-12)), ("0.50".into(), "0.4062".into(), "$0.0000".into()));
        assert_eq!(date_time(1_798_588_800), "2026-12-30 00:00:00");
        assert_eq!(date_time(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(clock(86_399_999_999_999), "23:59:59.999");
    }
}

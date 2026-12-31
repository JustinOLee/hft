//! What happened to every simulated order, for "why didn't this bid fill?"
//!
//! An optional list, off by default. The simulator writes to it and never
//! reads it, so a run gives the same report with it on or off. Each order gets
//! one `Decided`, then whatever happened to it, then exactly one `Ended`.
//!
//! The events add up. An order's size is `Decided` or, if there is one, the
//! last `Trimmed`. Its fills plus what `Ended` says was left equal that size.
//!
//! Turn it on with `Sim::record_orders`, read it from `Sim::finish_with_orders`.
#![allow(dead_code)] // `hft lab explain` (P-13a) will be the first command to read it

use crate::lab::strategy::Outcome;

/// Sizes are whole hundredths of a share, prices ticks of $0.001.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderEvent {
    /// The simulator's own time. An arrival or a market closing has its own
    /// instant, which is usually between two recorded events.
    pub ts_ns: u64,
    /// Counts up from 1 in the order the strategy asked, refused ones included.
    pub order: u64,
    /// Start of its market, unix seconds.
    pub window: u64,
    pub outcome: Outcome,
    /// A resting post-only bid; otherwise immediate-or-cancel.
    pub maker: bool,
    /// A bid's price, or the highest price a taker accepts.
    pub price_ticks: i64,
    pub kind: OrderEventKind,
}

/// The fields that are the same in all of an order's events.
#[derive(Clone, Copy)]
pub(super) struct OrderId {
    pub order: u64,
    pub window: u64,
    pub outcome: Outcome,
    pub maker: bool,
    pub price_ticks: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OrderEventKind {
    /// The strategy asked for it. `p_up` is the model's probability of Up.
    Decided { hundredths: i64, p_up: f64 },
    /// Cut to this size before it was sent.
    Trimmed { hundredths: i64, reason: TrimReason },
    /// A bid reached the book, behind this many hundredths. Always 0 when
    /// `maker_queue` is "front".
    Live { ahead: i64 },
    /// Refused. `Ended` follows at the same instant.
    Rejected { reason: RejectReason },
    /// The queue in front of a bid shrank to this.
    Queue { ahead: i64, cause: Cause },
    /// One fill of the paper ledger: average price and total fee in dollars. A
    /// taker can buy at several prices at once, so the average need not be a
    /// whole tick.
    Fill { hundredths: i64, price: f64, fee: f64, cause: Cause },
    /// We asked to cancel; the bid can still fill until `due_ns`.
    CancelSent { due_ns: u64 },
    /// Always an order's last event.
    Ended { reason: EndReason, left: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrimReason {
    /// `max_shares`, counting shares held and shares on order.
    ShareLimit,
    /// Cash not reserved for other orders.
    Cash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RejectReason {
    /// Not a usable price or size. Never sent.
    Invalid,
    /// Nothing left under `max_shares`. Never sent.
    ShareLimit,
    /// No unreserved cash for even a hundredth of a share. Never sent.
    Cash,
    /// A bid for less than a hundredth of a share. Never sent.
    TooSmall,
    /// Post-only, and on arrival an offer was at or below its price.
    WouldTrade,
}

/// What moved a queue or filled an order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    /// Shares offered in the book.
    Offer,
    /// A trade message.
    Trade,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndReason {
    Filled,
    Rejected,
    /// A bid's cancel arrived; or a taker bought what it could at once, which
    /// may be nothing, and the rest was canceled.
    Cancelled,
    /// A bid in the book when its market closed.
    MarketClosed,
    /// Still on its way when its market closed. The report's `late_orders`
    /// counts takers only, including those that end with `EndOfData`.
    Late,
    /// A lost connection, a skipped update or a stale spot price: the replay
    /// cannot say what happened next. The exchange may well have kept the
    /// order. With `CrossedBook`, these are the report's `dropped_orders`.
    DataGap,
    CrossedBook,
    /// The recording stopped first.
    EndOfData,
    /// A live bid's fill was cut short because the cash ran out. Reserving
    /// cash for every order should prevent it.
    OutOfCash,
}

/// The list while a simulator runs. Off, it stores nothing.
#[derive(Default)]
pub(super) struct Trace(Option<Vec<OrderEvent>>);

impl Trace {
    pub(super) fn start(&mut self) {
        self.0.get_or_insert_default();
    }

    pub(super) fn add(&mut self, ts_ns: u64, id: OrderId, kind: OrderEventKind) {
        if let Some(events) = &mut self.0 {
            let OrderId { order, window, outcome, maker, price_ticks } = id;
            events.push(OrderEvent { ts_ns, order, window, outcome, maker, price_ticks, kind });
        }
    }

    pub(super) fn events(self) -> Vec<OrderEvent> {
        self.0.unwrap_or_default()
    }
}

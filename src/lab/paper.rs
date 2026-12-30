//! The paper account: fake money, real prices.
//!
//! Orders fill against the RECORDED order book, as a taker: we buy from the
//! cheapest sellers first, up to our limit price, and only as many shares as
//! were really offered and that we have not already bought (see pmbook.rs).
//! When a window settles, each winning share pays $1.
//! `Sim` settles as soon as an official result arrives, and keeps the cash that
//! unfilled orders may need out of reach of new ones.
//!
//! What this simple fill model gets wrong (to improve later, plan step 14):
//!   - Our orders don't change anyone else's behaviour.
//!   - Our real place in line is unknown. Resting (maker) orders assume we are
//!     first or last, as `maker_queue` says (see sim.rs).

use std::collections::BTreeMap;

use crate::lab::pmbook::{to_cents, to_price, PmBook, Ticks};
use crate::lab::strategy::Outcome;

#[derive(Debug, Clone)]
#[allow(dead_code)] // kept for reports and debugging
pub struct Fill {
    pub ts: u64,
    pub window: u64,
    pub outcome: Outcome,
    pub shares: f64,
    pub avg_price: f64,
    pub fee: f64,
}

/// The result of walking the asks: hundredths bought, what they cost, and how
/// many came from each price.
struct Walk {
    got: i64,
    spent: f64,
    fees: f64,
    takes: Vec<(Ticks, i64)>,
}

#[derive(Default, Debug, Clone)]
struct Holding {
    shares: f64,
    /// Dollars spent on these shares, fees included.
    cost: f64,
}

pub struct Paper {
    pub cash: f64,
    pub fee_rate: f64,
    holdings: BTreeMap<(u64, Outcome), Holding>,
    /// Shares already paid out (or found worthless). They still count against
    /// the market's share limit: settling must not make room to buy again.
    settled: BTreeMap<(u64, Outcome), f64>,
    pub fills: Vec<Fill>,
    pub fees: f64,
    /// Hundredths of a share that taker orders missed only because we had
    /// already bought them.
    depth_blocked: i64,
}

impl Paper {
    pub fn new(budget: f64, fee_rate: f64) -> Paper {
        Paper { cash: budget, fee_rate, holdings: BTreeMap::new(), settled: BTreeMap::new(), fills: Vec::new(), fees: 0.0, depth_blocked: 0 }
    }

    /// Shares bought in this market, settled or not.
    pub fn held(&self, window: u64, outcome: Outcome) -> f64 {
        let key = (window, outcome);
        self.holdings.get(&key).map_or(0.0, |h| h.shares) + self.settled.get(&key).copied().unwrap_or(0.0)
    }

    fn fee(&self, shares: f64, price: f64) -> f64 {
        self.fee_rate * shares * price * (1.0 - price)
    }

    /// Shares taker orders missed only because we had already bought them.
    pub fn depth_blocked(&self) -> f64 {
        self.depth_blocked as f64 / 100.0
    }

    /// What an order would get from `levels` (price, hundredths of a share),
    /// cheapest first: stops when out of shares, out of cash, or past the limit.
    fn walk(&self, levels: impl Iterator<Item = (Ticks, i64)>, shares: f64, limit: f64) -> Walk {
        let mut want = to_cents(shares);
        let (mut got, mut spent, mut fees) = (0, 0.0, 0.0);
        let mut takes = Vec::new();
        for (t, size) in levels {
            let price = to_price(t);
            if price > limit + 1e-9 || want <= 0 {
                break;
            }
            let per_share = price + self.fee(1.0, price);
            let affordable = ((self.cash - spent - fees) / per_share).max(0.0);
            // No float allowance for cash: rounding up could overdraw.
            let n = want.min(size).min((affordable * 100.0).floor() as i64);
            if n <= 0 {
                break;
            }
            let shares = n as f64 / 100.0;
            got += n;
            spent += shares * price;
            fees += self.fee(shares, price);
            want -= n;
            takes.push((t, n));
        }
        Walk { got, spent, fees, takes }
    }

    /// Buy up to `shares` at up to `limit`, walking the asks we have not
    /// already bought from the cheapest, and use up what we buy.
    pub fn buy(&mut self, ts: u64, window: u64, outcome: Outcome, book: &mut PmBook, shares: f64, limit: f64) -> Option<Fill> {
        // The same order, with the same cash, against the book as recorded.
        // The difference is what our earlier purchases cost this one.
        let recorded = self.walk(book.asks.iter().map(|(&t, &s)| (t, to_cents(s))).filter(|l| l.1 > 0), shares, limit);
        let Walk { got, spent, fees, takes } = self.walk(book.available_asks(), shares, limit);
        self.depth_blocked += (recorded.got - got).max(0);
        if got <= 0 {
            return None;
        }
        for (t, n) in takes {
            book.take(t, n);
        }
        let got = got as f64 / 100.0;
        self.cash -= spent + fees;
        self.fees += fees;
        let h = self.holdings.entry((window, outcome)).or_default();
        h.shares += got;
        h.cost += spent + fees;
        let fill = Fill { ts, window, outcome, shares: got, avg_price: spent / got, fee: fees };
        self.fills.push(fill.clone());
        Some(fill)
    }

    /// A resting (maker) order got `cents` hundredths of a share filled at
    /// exactly `price`. Makers pay `maker_fee_rate` (0 on Polymarket).
    /// Limited by cash, so the fill may be smaller than asked.
    pub fn fill_maker(&mut self, ts: u64, window: u64, outcome: Outcome, price: f64, cents: i64, maker_fee_rate: f64) -> Option<Fill> {
        let per_share = price + maker_fee_rate * price * (1.0 - price);
        // No float allowance for cash: rounding up could overdraw.
        let n = cents.min((self.cash / per_share * 100.0).floor() as i64);
        if n <= 0 {
            return None;
        }
        let n = n as f64 / 100.0;
        let fee = maker_fee_rate * n * price * (1.0 - price);
        self.cash -= n * price + fee;
        self.fees += fee;
        let h = self.holdings.entry((window, outcome)).or_default();
        h.shares += n;
        h.cost += n * price + fee;
        let fill = Fill { ts, window, outcome, shares: n, avg_price: price, fee };
        self.fills.push(fill.clone());
        Some(fill)
    }

    /// The result is in: pay $1 per winning share not yet settled. Returns
    /// (cash paid, what those shares cost with fees).
    pub fn settle(&mut self, window: u64, up_won: bool) -> (f64, f64) {
        let (mut paid, mut cost) = (0.0, 0.0);
        for outcome in [Outcome::Up, Outcome::Down] {
            if let Some(h) = self.holdings.remove(&(window, outcome)) {
                let won = (outcome == Outcome::Up) == up_won;
                let payout = if won { h.shares } else { 0.0 };
                self.cash += payout;
                paid += payout;
                cost += h.cost;
                *self.settled.entry((window, outcome)).or_default() += h.shares;
            }
        }
        (paid, cost)
    }

    /// What was paid, fees included, for shares not yet settled.
    pub fn open_cost(&self) -> f64 {
        self.holdings.values().fold(0.0, |sum, h| sum + h.cost)
    }

    /// Windows we still hold shares in.
    pub fn open_windows(&self) -> Vec<u64> {
        let mut w: Vec<u64> = self.holdings.keys().map(|(w, _)| *w).collect();
        w.dedup();
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn book() -> PmBook {
        let mut b = PmBook::default();
        b.apply_snapshot(&json!({ "bids": [], "asks": [
            {"price": "0.50", "size": "5"}, {"price": "0.55", "size": "10"}, {"price": "0.70", "size": "100"} ] }));
        b
    }

    #[test]
    fn walks_the_book_up_to_the_limit() {
        let mut p = Paper::new(100.0, 0.0);
        let f = p.buy(1, 0, Outcome::Up, &mut book(), 20.0, 0.60).unwrap();
        assert_eq!(f.shares, 15.0); // 5 @ 0.50 + 10 @ 0.55; 0.70 is over the limit
        assert!((f.avg_price - (2.5 + 5.5) / 15.0).abs() < 1e-9);
        assert!((p.cash - 92.0).abs() < 1e-9);
    }

    #[test]
    fn cash_limits_size_and_settlement_pays() {
        let mut p = Paper::new(2.0, 0.0);
        let f = p.buy(1, 0, Outcome::Up, &mut book(), 100.0, 0.99).unwrap();
        assert_eq!(f.shares, 4.0); // $2 buys 4 shares at 50c
        let (paid, cost) = p.settle(0, true);
        assert!((paid - cost - 2.0).abs() < 1e-9 && (p.cash - 4.0).abs() < 1e-9);
    }

    #[test]
    fn fees_follow_price_times_one_minus_price() {
        let mut p = Paper::new(100.0, 0.07);
        let f = p.buy(1, 0, Outcome::Up, &mut book(), 5.0, 0.50).unwrap();
        assert!((f.fee - 0.07 * 5.0 * 0.25).abs() < 1e-9);
        let (paid, cost) = p.settle(0, false);
        assert!(paid == 0.0 && (cost - 2.5 - f.fee).abs() < 1e-9); // lost it all
        assert_eq!(p.held(0, Outcome::Up), 5.0);
    }

    #[test]
    fn counts_only_what_earlier_purchases_cost() {
        let mut b = book();
        let mut p = Paper::new(100.0, 0.0);
        p.buy(1, 0, Outcome::Up, &mut b, 5.0, 0.50).unwrap();
        // Wants 8 within 55c: gets them at 55c, so nothing was missed.
        assert_eq!(p.buy(2, 0, Outcome::Up, &mut b, 8.0, 0.55).unwrap().avg_price, 0.55);
        assert_eq!(p.depth_blocked(), 0.0);
        // 2 are left at 55c. Recorded depth within the limit would have given 12.
        assert_eq!(p.buy(3, 0, Outcome::Up, &mut b, 12.0, 0.55).unwrap().shares, 2.0);
        assert_eq!(p.depth_blocked(), 10.0);
        // Out of cash: $1 buys 2 shares at 50c whether or not we took any, so
        // the rest were not missed because of depth.
        let (mut b, mut p) = (book(), Paper::new(100.0, 0.0));
        b.take(500, 300);
        p.cash = 1.0;
        let f = p.buy(1, 0, Outcome::Up, &mut b, 5.0, 0.50).unwrap();
        assert_eq!((f.shares, p.depth_blocked()), (2.0, 0.0));
    }
}

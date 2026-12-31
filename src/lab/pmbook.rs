//! A Polymarket order book for one outcome token (say "Up").
//!
//! Unlike Kalshi, Polymarket sends both sides directly: bids (people
//! wanting to buy) and asks (people wanting to sell). Prices are dollars
//! from 0.00 to 1.00, sizes are shares. We store prices as integers in
//! thousandths of a dollar so they can be exact map keys.
//!
//! `bids` and `asks` are the RECORDED book: what the venue showed. Our paper
//! purchases never change it. Instead we remember how much we have `taken`
//! from each ask level, and the "available" methods subtract that, so the
//! same shares cannot be bought twice.
//!
//! The venue numbers its updates: `epoch` names a run of numbers and `seq`
//! counts up by one per change of a token within it. An update that is not
//! newer than the book is outdated and must not touch it. A skipped number
//! means we missed something, so the book is wrong until the next snapshot.
//! Recordings from before mid-December 2026 have no numbers, and there
//! neither can be noticed.

use std::collections::BTreeMap;

use serde_json::Value;

pub type Ticks = i64; // 1 tick = $0.001

pub fn to_ticks(price: f64) -> Ticks {
    (price * 1000.0).round() as Ticks
}

pub fn to_price(t: Ticks) -> f64 {
    t as f64 / 1000.0
}

/// A size in whole hundredths of a share, the unit we trade in, rounded down.
/// The small allowance forgives float error: 0.29 * 100 is 28.999999999999996.
pub fn to_cents(shares: f64) -> i64 {
    (shares * 100.0 + 1e-6).floor() as i64
}

#[derive(Default, Debug, Clone)]
pub struct PmBook {
    pub initialized: bool,
    pub bids: BTreeMap<Ticks, f64>,
    pub asks: BTreeMap<Ticks, f64>,
    /// Hundredths of a share we have bought at each ask price. Whole numbers,
    /// so no float residue can leave a sliver to buy.
    taken: BTreeMap<Ticks, i64>,
    /// The venue's (epoch, seq) of the newest update in this book. None if it
    /// is not known, and then the next numbered change sets it.
    last: Option<(String, u64)>,
}

/// What a snapshot or change did to the book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Applied, and its number (if any was due) fits.
    Yes,
    /// A change applied without a number to check it by or against.
    Unchecked,
    /// Not newer than the book: ignored.
    Outdated,
    /// A change that does not follow the book, which has been reset.
    Gap,
    /// A change with no trusted book to apply it to: ignored.
    NoBook,
}

/// The (epoch, seq) of a "book" message or one "price_change" entry. None if
/// it has neither; half a pair or a malformed one is an error.
pub fn position(v: &Value) -> Result<Option<(&str, u64)>, &'static str> {
    let (epoch, seq) = match (v.get("epoch"), v.get("seq")) {
        (None, None) => return Ok(None),
        (Some(e), Some(s)) => (e, s),
        _ => return Err("epoch without seq, or seq without epoch"),
    };
    let epoch = epoch.as_str().filter(|e| !e.is_empty()).ok_or("invalid epoch")?;
    // The venue sends an integer; a string of digits means the same.
    let seq = match seq {
        Value::String(s) if s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
        other => other.as_u64(),
    };
    Ok(Some((epoch, seq.ok_or("invalid seq")?)))
}

fn num(v: &Value) -> Option<f64> {
    v.as_str()?.parse().ok()
}

impl PmBook {
    /// Replace everything with a "book" snapshot message, unless a trusted
    /// book is already newer. (`last` is only set on a trusted book.)
    pub fn apply_snapshot(&mut self, msg: &Value) -> Applied {
        let new = position(msg).expect("validated position");
        if let (Some((epoch, seq)), Some((e, s))) = (new, &self.last) {
            if epoch == e && seq < *s {
                return Applied::Outdated;
            }
        }
        self.last = new.map(|(e, s)| (e.to_string(), s));
        self.initialized = true;
        self.bids.clear();
        self.asks.clear();
        for (side, key) in [(&mut self.bids, "bids"), (&mut self.asks, "asks")] {
            for level in msg[key].as_array().into_iter().flatten() {
                if let (Some(p), Some(s)) = (num(&level["price"]), num(&level["size"])) {
                    if s > 0.0 {
                        side.insert(to_ticks(p), s);
                    }
                }
            }
        }
        Applied::Yes
    }

    /// One entry of a "price_change" message: the new TOTAL size at a price
    /// (0 = that level is gone). side BUY = bids, SELL = asks.
    ///
    /// A numbered change must be exactly the next one. One without a number
    /// leaves `last` alone: if the venue did count it, the next numbered
    /// change shows a gap, which is the safe way to be wrong.
    pub fn apply_change(&mut self, change: &Value) -> Applied {
        if !self.initialized { return Applied::NoBook; }
        let result = match (position(change).expect("validated position"), &mut self.last) {
            (Some((epoch, seq)), Some((e, s))) => {
                if epoch == e && seq <= *s {
                    return Applied::Outdated;
                }
                if epoch != e || seq - *s > 1 {
                    self.reset();
                    return Applied::Gap;
                }
                *s = seq;
                Applied::Yes
            }
            (Some((epoch, seq)), last) => {
                *last = Some((epoch.to_string(), seq));
                Applied::Unchecked
            }
            (None, _) => Applied::Unchecked,
        };
        let (Some(p), Some(s)) = (num(&change["price"]), num(&change["size"])) else { return result };
        let side = match change["side"].as_str() {
            Some("BUY") => &mut self.bids,
            Some("SELL") => &mut self.asks,
            _ => return result,
        };
        if s > 0.0 {
            side.insert(to_ticks(p), s);
        } else {
            side.remove(&to_ticks(p));
        }
        result
    }

    pub fn best_bid(&self) -> Option<f64> {
        self.bids.keys().next_back().map(|&t| to_price(t))
    }

    pub fn best_ask(&self) -> Option<f64> {
        self.asks.keys().next().map(|&t| to_price(t))
    }

    /// The cheapest ask we can still buy from, and how many shares of it.
    /// This is what a strategy sees: after a real purchase the shares would be
    /// gone. `best_ask`, `mid` and `is_crossed` stay on the recorded book.
    pub fn best_available_ask(&self) -> Option<(f64, f64)> {
        self.available_asks().next().map(|(t, n)| (to_price(t), n as f64 / 100.0))
    }

    /// Forget the recorded book (after a gap or a crossed book) and its place
    /// in the numbering until the next snapshot, which is accepted whatever its
    /// number. What we have taken stays: a gap must not hand it back.
    pub fn reset(&mut self) {
        self.initialized = false;
        self.last = None;
        self.bids.clear();
        self.asks.clear();
    }

    /// Hundredths of a share still for sale to us at one ask price.
    fn available_cents(&self, t: Ticks, recorded: f64) -> i64 {
        (to_cents(recorded) - self.taken.get(&t).copied().unwrap_or(0)).max(0)
    }

    /// Ask levels we can still buy from, cheapest first: (price, hundredths of
    /// a share). Used-up levels (and ones under a hundredth) are left out.
    pub fn available_asks(&self) -> impl Iterator<Item = (Ticks, i64)> + '_ {
        self.asks.iter()
            .map(|(&t, &size)| (t, self.available_cents(t, size)))
            .filter(|&(_, n)| n > 0)
    }

    /// Remember that we bought `cents` hundredths of a share at `t`.
    pub fn take(&mut self, t: Ticks, cents: i64) {
        if cents > 0 {
            *self.taken.entry(t).or_default() += cents;
        }
    }

    /// Apply the refresh rule after a message that left the book valid: we
    /// can't have taken more than a level now shows, and a level that is gone
    /// is forgotten. So growth adds only the new shares, and a shrinking level
    /// is assumed to have lost other people's shares first.
    ///
    /// Not part of `apply_*`, so that a book about to be rejected as crossed
    /// changes nothing, and nor does a level removed and restored within one
    /// message.
    pub fn refresh_taken(&mut self) {
        if !self.initialized {
            return;
        }
        let asks = &self.asks;
        self.taken.retain(|t, taken| {
            let Some(&size) = asks.get(t) else { return false };
            *taken = (*taken).min(to_cents(size));
            *taken > 0
        });
    }

    /// Best bid at or above best ask. A real exchange would have matched
    /// those orders, so our copy of the book is wrong.
    pub fn is_crossed(&self) -> bool {
        matches!((self.bids.keys().next_back(), self.asks.keys().next()), (Some(b), Some(a)) if b >= a)
    }

    pub fn mid(&self) -> Option<f64> {
        Some((self.best_bid()? + self.best_ask()?) / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn snapshot_then_changes() {
        let mut b = PmBook::default();
        b.apply_snapshot(&json!({
            "bids": [{"price": "0.48", "size": "10"}, {"price": "0.47", "size": "5"}],
            "asks": [{"price": "0.52", "size": "7"}],
        }));
        assert_eq!((b.best_bid(), b.best_ask(), b.best_available_ask()), (Some(0.48), Some(0.52), Some((0.52, 7.0))));
        b.apply_change(&json!({"price": "0.50", "size": "3", "side": "SELL"}));
        b.apply_change(&json!({"price": "0.48", "size": "0", "side": "BUY"}));
        assert_eq!((b.best_bid(), b.best_ask()), (Some(0.47), Some(0.50)));
        assert_eq!(b.mid(), Some(0.485));
    }

    fn asks(levels: &[(&str, &str)]) -> Value {
        let asks: Vec<_> = levels.iter().map(|(p, s)| json!({"price": p, "size": s})).collect();
        json!({"bids": [], "asks": asks})
    }

    /// P-05a AC2, AC3, AC4: how `taken` follows the recorded size.
    #[test]
    fn taken_follows_the_recorded_size() {
        let mut b = PmBook::default();
        let set = |b: &mut PmBook, size: &str| {
            b.apply_change(&json!({"price": "0.40", "size": size, "side": "SELL"}));
            b.refresh_taken();
            b.best_available_ask().map_or(0.0, |(_, n)| n)
        };
        b.apply_snapshot(&asks(&[("0.40", "10")]));
        b.take(400, 1000);
        assert_eq!(b.best_available_ask(), None);
        assert_eq!(b.best_ask(), Some(0.40)); // the recorded book is untouched
        assert_eq!(set(&mut b, "25"), 15.0); // grows: only the new shares

        b = PmBook::default();
        b.apply_snapshot(&asks(&[("0.40", "100")]));
        b.take(400, 3000);
        assert_eq!(set(&mut b, "50"), 20.0); // shrinks: others' shares went first
        assert_eq!(set(&mut b, "20"), 0.0); // below what we took: taken = 20
        assert_eq!(set(&mut b, "25"), 5.0);
        assert_eq!(set(&mut b, "0"), 0.0); // disappears
        assert_eq!(set(&mut b, "10"), 10.0); // and returns as new

        // The same through snapshots, one without the level.
        b.take(400, 1000);
        for (levels, left) in [(&[("0.50", "1")][..], 1.0), (&[("0.40", "10")][..], 10.0)] {
            b.apply_snapshot(&asks(levels));
            b.refresh_taken();
            assert_eq!(b.best_available_ask().unwrap().1, left);
        }
    }

    #[test]
    fn float_residue_leaves_nothing_to_buy() {
        let mut b = PmBook::default();
        // 0.29 * 100 is just under 29 in floating point.
        b.apply_snapshot(&asks(&[("0.40", "0.29"), ("0.41", "0.005"), ("0.42", "0.3")]));
        assert_eq!(b.best_available_ask(), Some((0.40, 0.29)));
        b.take(400, 29);
        assert_eq!(b.best_available_ask(), Some((0.42, 0.3))); // dust is skipped
    }
}

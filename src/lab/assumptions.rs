//! What a result takes for granted: whose fees, on which contract, paid how.
//!
//! Profit depends on the fee, so a fee is never just a number here: it comes
//! from a named schedule that says where it was read and when. A venue that
//! changes its fee gets a NEW entry. Never edit an old one: results already
//! name it.
//!
//! The recording is evidence too. The recorder keeps what the venue said about
//! fees for each market, and a replay compares that with what the run charges.
//! It only reports a disagreement; it never changes the fee.

use serde::Serialize;
use serde_json::Value;

use crate::Error;

/// The only contract the lab supports. Its markets' slugs start like this and
/// last `feeds::WINDOW_S` seconds.
pub const SLUG_PREFIX: &str = "btc-updown-5m-";
pub const CONTRACT: &str = "btc-updown-5m";
/// Dollars a winning share pays (see paper.rs).
pub const PAYOUT_PER_SHARE: f64 = 1.0;

pub const DEFAULT_SCHEDULE: &str = "polymarket-btc-updown-2026-12-30";

/// The fee for a fill is `rate * shares * price * (1 - price)`, in USDC.
/// The venue rounds it to 5 decimals; the lab does not.
#[derive(Serialize, Debug)]
pub struct FeeSchedule {
    pub id: &'static str,
    pub venue: &'static str,
    pub contract: &'static str,
    pub taker_rate: f64,
    pub maker_rate: f64,
    pub source: &'static str,
    /// When the source was read. It shows no date from which the fee applies.
    pub checked: &'static str,
}

const SCHEDULES: &[FeeSchedule] = &[
    FeeSchedule {
        id: DEFAULT_SCHEDULE,
        venue: "Polymarket",
        contract: "BTC 5- and 15-minute Up/Down",
        taker_rate: 0.05,
        maker_rate: 0.0,
        source: "docs.polymarket.com/trading/fees",
        checked: "2026-12-30",
    },
    // A made-up later fee, to test that a result follows the entry it names.
    #[cfg(test)]
    FeeSchedule {
        id: "test-only-changed-fee",
        venue: "none",
        contract: "synthetic",
        taker_rate: 0.10,
        maker_rate: 0.02,
        source: "made up for tests",
        checked: "never",
    },
];

pub fn schedule(id: &str) -> Result<&'static FeeSchedule, Error> {
    SCHEDULES.iter().find(|s| s.id == id).ok_or_else(|| {
        let known: Vec<_> = SCHEDULES.iter().map(|s| s.id).collect();
        format!("unknown fee_schedule {id:?} (known: {})", known.join(", ")).into()
    })
}

/// The rates one run charges, and where they came from.
#[derive(Debug, Clone, Copy)]
pub struct Fees {
    pub schedule: &'static FeeSchedule,
    pub taker: f64,
    pub maker: f64,
    /// The config gave a rate itself, even one equal to the schedule's.
    pub overridden: bool,
}

impl Fees {
    pub fn new(id: &str, taker: Option<f64>, maker: Option<f64>) -> Result<Fees, Error> {
        let schedule = schedule(id)?;
        Ok(Fees {
            schedule,
            taker: taker.unwrap_or(schedule.taker_rate),
            maker: maker.unwrap_or(schedule.maker_rate),
            overridden: taker.is_some() || maker.is_some(),
        })
    }

    /// What a result calls these fees.
    pub fn label(&self) -> &'static str {
        if self.overridden { "custom" } else { self.schedule.id }
    }

    /// Whether a `market` record's fee fields agree with these rates. None:
    /// the record says nothing about the rate. Anything we cannot read is a
    /// disagreement, not silence.
    pub fn recorded_agrees(&self, market: &Value) -> Option<bool> {
        let field = |name: &str| market.get(name).filter(|v| !v.is_null());
        let same = |a: f64, b: f64| (a - b).abs() < 1e-12;
        let enabled = match field("fees_enabled").map(Value::as_bool) {
            Some(None) => return Some(false),
            enabled => enabled.flatten(),
        };
        if enabled == Some(false) {
            return Some(same(self.taker, 0.0) && same(self.maker, 0.0));
        }
        let s = field("fee_schedule")?;
        let (Some(rate), Some(exponent), Some(taker_only)) =
            (s["rate"].as_f64(), s["exponent"].as_f64(), s["takerOnly"].as_bool())
        else {
            return Some(false);
        };
        let maker = if taker_only { 0.0 } else { rate };
        Some(exponent == 1.0 && same(self.taker, rate) && same(self.maker, maker))
    }

    /// The audit's `assumptions` object.
    pub fn describe(&self, settlement_model: &str) -> Value {
        serde_json::json!({
            "fees": self.label(),
            "fee_schedule": self.schedule,
            "rates": {"taker": self.taker, "maker": self.maker},
            "overridden": self.overridden,
            "contract": CONTRACT,
            "settlement_model": settlement_model,
            "payout_per_share": PAYOUT_PER_SHARE,
        })
    }
}

/// The error for a `market` record of a contract the lab does not support.
/// A record with no slug (older and synthetic data) is judged on its length.
pub fn check_contract(market: &Value) -> Result<(), String> {
    let slug = market.get("slug").filter(|v| !v.is_null());
    let (start, end) = (market["start"].as_u64(), market["end"].as_u64());
    let wrong_length = matches!((start, end), (Some(s), Some(e)) if e.checked_sub(s) != Some(super::feeds::WINDOW_S));
    let wrong_name = slug.is_some_and(|s| !s.as_str().is_some_and(|s| s.starts_with(SLUG_PREFIX)));
    if !wrong_length && !wrong_name {
        return Ok(());
    }
    let name = match (slug, start) {
        (Some(slug), _) => slug.as_str().map_or_else(|| slug.to_string(), str::to_string),
        (None, Some(start)) => format!("starting at {start}"),
        (None, None) => "with no start".into(),
    };
    Err(format!("market {name}: the lab supports only five-minute BTC Up/Down ({SLUG_PREFIX}*, 300 s)"))
}

//! The levers: every setting a backtest uses, loaded from a JSON file.
//!
//! Anything left out of the file keeps its default. A misspelled setting
//! is an error (`deny_unknown_fields`), so a typo can't silently do nothing.

use serde::Deserialize;

use super::assumptions::Fees;
use crate::Error;

#[derive(serde::Serialize, Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Label for the results table.
    pub name: String,
    /// Which strategy to run: "fair_value_taker", "fair_value_maker",
    /// "always_up", "none".
    pub strategy: String,

    // ---- Money ----
    /// Paper dollars to start with.
    pub budget: f64,
    /// Which named fee schedule to charge (see assumptions.rs).
    pub fee_schedule: String,
    /// Override the schedule's fee for taking liquidity:
    /// `fee_rate * shares * price * (1 - price)`. A run that sets this or
    /// `maker_fee_rate` is labelled `custom`.
    pub fee_rate: Option<f64>,
    /// Same formula for resting (maker) orders. (Polymarket pays rebates to
    /// makers; we ignore those, to be conservative.)
    pub maker_fee_rate: Option<f64>,

    // ---- Strategy ----
    /// Only buy when fair value beats the price by at least this much ($).
    pub edge: f64,
    /// Shares per order.
    pub shares: f64,
    /// Most shares to hold of each side in one window.
    pub max_shares: f64,
    /// Don't trade in the last N seconds of a window.
    pub no_trade_last_s: f64,

    // ---- Model ----
    /// Which exchange(s) give the BTC price: "coinbase", "kraken", or
    /// "mean" (their average; needs a recording with both feeds).
    pub spot_source: String,
    /// Settlement rule the fair value assumes: "avg60" (last-minute average
    /// vs the minute-before-start average: what the market really uses) or
    /// "point" (end price vs start price: the first, simpler guess).
    pub model: String,
    /// Volatility estimate's half-life, seconds (see vol.rs). 30 min tested
    /// best on 30 days of history (RESEARCH.md, E5), though it matters little.
    pub vol_halflife_s: f64,
    /// Starting volatility guess, per sqrt(second). 1e-4 is about 50%/year.
    pub vol_prior: f64,

    // ---- Simulation ----
    /// Where a resting order stands among buyers at its price: "front" (the
    /// hopeful case: we fill first) or "back" (the cautious case: every bid we
    /// can see at our price or better fills before us). See sim.rs.
    pub maker_queue: String,
    /// Only trade and score windows starting in [first_window, last_window]
    /// (unix seconds; 0 = no limit). Lets you tune on one part of a
    /// recording and test on another.
    pub first_window: u64,
    pub last_window: u64,
    /// Pretend each order takes this long to reach the exchange. Fills use
    /// the book as it was then, not when we decided.
    pub latency_ms: u64,
    /// Don't trade if the BTC price is older than this (dead feed guard).
    pub max_spot_age_ms: u64,
    /// Ask the strategy what to do this often (event time).
    pub eval_ms: u64,
    /// Print every decision and fill.
    pub verbose: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            name: "default".into(),
            strategy: "fair_value_taker".into(),
            budget: 1000.0,
            fee_schedule: super::assumptions::DEFAULT_SCHEDULE.into(),
            fee_rate: None,
            maker_fee_rate: None,
            edge: 0.05,
            shares: 10.0,
            max_shares: 100.0,
            no_trade_last_s: 10.0,
            model: "avg60".into(),
            spot_source: "coinbase".into(),
            vol_halflife_s: 1800.0,
            vol_prior: 1e-4,
            first_window: 0,
            last_window: 0,
            maker_queue: "front".into(),
            latency_ms: 100,
            eval_ms: 1000,
            max_spot_age_ms: 5000,
            verbose: false,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), Error> {
        for (name, value) in [
            ("budget", self.budget), ("shares", self.shares), ("max_shares", self.max_shares),
            ("vol_prior", self.vol_prior), ("vol_halflife_s", self.vol_halflife_s),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("{name} must be finite and positive").into());
            }
        }
        if !self.vol_prior.powi(2).is_normal() {
            return Err("vol_prior squared is outside the supported range".into());
        }
        let fees = self.fees()?;
        for (name, value, max) in [
            ("edge", self.edge, 1.0), ("fee_rate", fees.taker, 1.0),
            ("maker_fee_rate", fees.maker, 1.0),
            ("no_trade_last_s", self.no_trade_last_s, super::feeds::WINDOW_S as f64),
        ] {
            if !(0.0..=max).contains(&value) {
                return Err(format!("{name} must be in 0..={max}").into());
            }
        }
        if !["front", "back"].contains(&self.maker_queue.as_str()) {
            return Err(format!("maker_queue must be \"front\" or \"back\", not {:?}", self.maker_queue).into());
        }
        if self.eval_ms == 0 || self.max_spot_age_ms == 0 {
            return Err("eval_ms and max_spot_age_ms must be positive".into());
        }
        for (name, ms) in [("eval_ms", self.eval_ms), ("max_spot_age_ms", self.max_spot_age_ms),
                           ("latency_ms", self.latency_ms)] {
            if ms.checked_mul(1_000_000).is_none() {
                return Err(format!("{name} overflows nanoseconds").into());
            }
        }
        if self.first_window.max(self.last_window) > u64::MAX / 1_000_000_000
            || (self.last_window != 0 && self.last_window < self.first_window)
        {
            return Err("invalid first_window / last_window range in seconds".into());
        }
        Ok(())
    }

    /// The rates this config charges. An unknown `fee_schedule` is an error.
    pub fn fees(&self) -> Result<Fees, Error> {
        Fees::new(&self.fee_schedule, self.fee_rate, self.maker_fee_rate)
    }

    pub fn load(path: &str) -> Result<Config, Error> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let mut cfg: Config = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        if cfg.name == "default" {
            // Use the file name as the label if none was given.
            cfg.name = std::path::Path::new(path).file_stem().map_or(path.into(), |s| s.to_string_lossy().into_owned());
        }
        cfg.validate().map_err(|e| format!("{path}: {e}"))?;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_bad_ranges_before_replay() {
        let cfg = Config::default();
        for bad in [
            Config { eval_ms: 0, ..cfg.clone() },
            Config { latency_ms: u64::MAX, ..cfg.clone() },
            Config { max_spot_age_ms: 0, ..cfg.clone() },
            Config { edge: f64::NAN, ..cfg.clone() },
            Config { maker_fee_rate: Some(-0.1), ..cfg.clone() },
            Config { shares: f64::INFINITY, ..cfg.clone() },
            Config { maker_queue: "Back".into(), ..cfg.clone() },
            Config { vol_halflife_s: 0.0, ..cfg.clone() },
            Config { first_window: 9, last_window: 8, ..cfg.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(Config { latency_ms: 0, ..cfg }.validate().is_ok());
    }
}

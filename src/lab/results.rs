//! The one JSON object `hft lab backtest --json` prints, for programs to read.
//! Schema version 1. `research/sweep.py` (P-08b) is the first consumer.
//!
//!   hft lab backtest --json [--allow-incomplete] DIR CONFIG...
//!
//! Stdout holds this object and a newline, nothing else; warnings go to
//! stderr. A nonzero exit means the run is unusable, whatever stdout holds.
//! `-v` and repeated flags are refused. A config's `verbose` is ignored.
//! Later versions of schema 1 may ADD fields, so ignore unknown ones.
//!
//! # Root
//!
//! | field              | type          | meaning |
//! |--------------------|---------------|---------|
//! | `schema_version`   | integer       | 1 |
//! | `integrity`        | string        | `sequenced`, `legacy_unverified` or `incomplete`, as in audit |
//! | `replay_cutoff_ns` | integer, null | local ns where an incomplete replay stopped; null otherwise |
//! | `results`          | array         | one element per CONFIG argument, in argument order |
//!
//! # Each element of `results`
//!
//! Money is in USD and sizes are in shares unless the name says otherwise.
//! Money is not rounded; round only to display.
//!
//! The "scope" column says which markets a number covers. `range`: only
//! markets starting within `first_window..=last_window`, because nothing is
//! traded or forecast outside it. `session`: every market in the recording,
//! whatever the range, so two halves of a split report the same count.
//!
//! | field            | type         | scope   | meaning |
//! |------------------|--------------|---------|---------|
//! | `config_index`   | integer      |         | position of the CONFIG argument, from 0. Names may repeat |
//! | `name`           | string       |         | resolved config name |
//! | `first_window`   | integer      |         | Unix s, after `LAB_FIRST_WINDOW`; 0 = no limit |
//! | `last_window`    | integer      |         | Unix s, after `LAB_LAST_WINDOW`; 0 = no limit |
//! | `config`         | object       |         | every setting after defaults and overrides, with the fee rates charged, as audit shows it |
//! | `maker_queue`    | string       |         | `front` or `back` |
//! | `fees_label`     | string       |         | fee schedule id, or `custom` |
//! | `fee_mismatch`   | integer      | range   | markets whose recorded fee differs from the fee charged |
//! | `exclusions`     | object       | mixed   | see below |
//! | `pnl`            | number       | range   | payout minus cost and fees, official results only |
//! | `est_pnl`        | number       | range   | the same for estimated results; a guess, never part of `pnl` |
//! | `open_cost`      | number       | range   | paid for shares whose result is conflicting or unknown |
//! | `conflict_paid`  | number       | range   | paid out on a result that a later one disputed |
//! | `fees`           | number       | range   | fees on every fill |
//! | `fills`          | integer      | range   | every fill, whatever its market's status |
//! | `start_cash`     | number       |         | the budget |
//! | `end_cash`       | number       | range   | `start_cash + pnl + est_pnl - open_cost + conflict_paid` |
//! | `traded_windows` | integer      | range   | official markets with a fill |
//! | `windows`        | integer      | session | markets with an official or estimated result |
//! | `official`       | integer      | session | markets with an official result |
//! | `estimated`      | integer      | session | markets settled by the price proxy |
//! | `conflicting`    | integer      | session | markets whose results disagree |
//! | `unknown`        | integer      | session | markets with no result and no estimate |
//! | `unmatched`      | integer      | session | results for markets never announced |
//! | `unsettled`      | integer      | range   | markets with money in `open_cost` |
//! | `late_orders`    | integer      | range   | taker orders that did not arrive in time |
//! | `trimmed_shares` | number       | range   | shares asked for beyond `max_shares` |
//! | `depth_blocked`  | number       | range   | shares missed because we had already bought them |
//! | `forecasts`      | integer      | range   | forecasts scored (official markets only) |
//! | `brier_model`    | number, null | range   | our Brier score (0 is perfect); null exactly when `forecasts` is 0 |
//! | `brier_market`   | number, null | range   | the Up mid price's score; null likewise |
//!
//! # `exclusions`: integer counts
//!
//! Decisions skipped (range): `missing_spot`, `stale_spot`, `missing_book`,
//! `missing_reference`.
//!
//! Book updates (session): `ignored_deltas`, `crossed_books`,
//! `outdated_updates`, `sequence_gaps`, and `unsequenced_updates` (applied,
//! but with no number to check).
//!
//! Orders removed by a data gap (range): `dropped_orders`, split by
//! `order_drops.taker_pending`, `.maker_pending`, `.maker_live` and, in
//! HUNDREDTHS of a share, `.maker_live_hundredths`.

use std::io::Write;

use serde::Serialize;

use super::config::Config;
use super::sim::{Exclusions, Report};
use crate::Error;

#[derive(Serialize)]
struct Document<'a> {
    schema_version: u32,
    integrity: &'static str,
    replay_cutoff_ns: Option<u64>,
    results: Vec<Entry<'a>>,
}

#[derive(Serialize)]
struct Entry<'a> {
    config_index: usize,
    name: &'a str,
    first_window: u64,
    last_window: u64,
    config: Config,
    maker_queue: &'a str,
    fees_label: &'static str,
    fee_mismatch: u32,
    exclusions: &'a Exclusions,
    pnl: f64,
    est_pnl: f64,
    open_cost: f64,
    conflict_paid: f64,
    fees: f64,
    fills: u32,
    start_cash: f64,
    end_cash: f64,
    traded_windows: u32,
    windows: u32,
    official: u32,
    estimated: u32,
    conflicting: u32,
    unknown: u32,
    unmatched: u32,
    unsettled: u32,
    late_orders: u64,
    trimmed_shares: f64,
    depth_blocked: f64,
    forecasts: u32,
    brier_model: Option<f64>,
    brier_market: Option<f64>,
}

fn entry<'a>(config_index: usize, cfg: &Config, r: &'a Report) -> Result<Entry<'a>, Error> {
    // serde_json would write NaN and infinity as null, which reads as "no value".
    for (name, value) in [
        ("pnl", r.pnl), ("est_pnl", r.est_pnl), ("open_cost", r.open_cost),
        ("conflict_paid", r.conflict_paid), ("fees", r.fees), ("start_cash", r.start_cash),
        ("end_cash", r.end_cash), ("trimmed_shares", r.trimmed_shares),
        ("depth_blocked", r.depth_blocked), ("brier_model", r.brier_model),
        ("brier_market", r.brier_market),
    ] {
        if !value.is_finite() {
            return Err(format!("config {config_index} ({}): {name} is not finite", r.name).into());
        }
    }
    // Show the numbers charged, whoever supplied them, as audit does.
    let fees = cfg.fees()?;
    let mut config = cfg.clone();
    (config.fee_rate, config.maker_fee_rate) = (Some(fees.taker), Some(fees.maker));
    let score = |x: f64| (r.forecasts > 0).then_some(x);
    Ok(Entry {
        config_index,
        name: &r.name,
        first_window: cfg.first_window,
        last_window: cfg.last_window,
        config,
        maker_queue: &r.maker_queue,
        fees_label: r.fees_label,
        fee_mismatch: r.fee_mismatch,
        exclusions: &r.exclusions,
        pnl: r.pnl,
        est_pnl: r.est_pnl,
        open_cost: r.open_cost,
        conflict_paid: r.conflict_paid,
        fees: r.fees,
        fills: r.fills,
        start_cash: r.start_cash,
        end_cash: r.end_cash,
        traded_windows: r.traded_windows,
        windows: r.windows,
        official: r.official,
        estimated: r.estimated,
        conflicting: r.conflicting,
        unknown: r.unknown,
        unmatched: r.unmatched,
        unsettled: r.unsettled,
        late_orders: r.late_orders,
        trimmed_shares: r.trimmed_shares,
        depth_blocked: r.depth_blocked,
        forecasts: r.forecasts,
        brier_model: score(r.brier_model),
        brier_market: score(r.brier_market),
    })
}

/// Write the whole document, or return an error. `configs[i]` is the resolved
/// config that produced `reports[i]`.
pub(super) fn write(
    out: &mut impl Write,
    integrity: &'static str,
    replay_cutoff_ns: Option<u64>,
    configs: &[Config],
    reports: &[Report],
) -> Result<(), Error> {
    let results = configs.iter().zip(reports).enumerate()
        .map(|(i, (cfg, report))| entry(i, cfg, report))
        .collect::<Result<_, _>>()?;
    let document = Document { schema_version: 1, integrity, replay_cutoff_ns, results };
    // Built in memory first, so a serialization error emits nothing.
    let mut bytes = serde_json::to_vec(&document)?;
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sink that takes the bytes and then fails to deliver them.
    struct FailsOnFlush;

    impl Write for FailsOnFlush {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("flush failed"))
        }
    }

    #[test]
    fn flush_failures_are_errors() {
        let err = write(&mut FailsOnFlush, "sequenced", None, &[], &[]).unwrap_err();
        assert!(err.to_string().contains("flush failed"), "{err}");
    }

    #[test]
    fn non_finite_amounts_are_refused_not_written_as_null() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let report = Report { pnl: bad, ..Report::default() };
            let mut out = Vec::new();
            let err = write(&mut out, "sequenced", None, &[Config::default()], &[report]).unwrap_err();
            assert!(err.to_string().contains("pnl is not finite"), "{err}");
            assert!(out.is_empty());
        }
    }
}

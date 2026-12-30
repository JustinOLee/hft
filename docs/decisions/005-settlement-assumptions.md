# 005: Settlement rules are tested assumptions

**Status:** Accepted. The exact sampling, rounding, and tie rules remain open.

## Problem

Models need to know what decides the outcome. Our first guess, "end price against
start price", matched only 88% of Polymarket results.

## Decision

Treat each venue's settlement rule as a stated assumption with evidence attached,
and never carry it over to another venue.

| Market | Working assumption | Evidence |
| --- | --- | --- |
| Polymarket BTC five-minute | Average of the last minute against the average of the minute before the start | 95.0% of about 8,600 results, using Coinbase prices as a stand-in |
| Kalshi KXBTC15M final value | Mean of 60 whole-second BRTI values in `[close − 60 s, close)` | To the cent: 7 of 7, 33 more in PR #2, then 423 of 423 (KL-01) |

Use official results where they exist. A result estimated from other prices must be
labelled and kept out of headline profit. The lab does this since P-03a. If official
results disagree, it settles on neither.

## Why

Correcting this rule improved the Polymarket model more than any other change
tried. A small timing error also matters: counting one sample wrongly can move a
projection to the other side of the strike.

## Alternatives

- **End price against start price.** Kept as `model: "point"` for comparison.
- **Kalshi window `(close − 60 s, close]`.** It did not match the historical data.
  The *live* running average does use that window, so never substitute one for the
  other.
- **Coinbase instead of BRTI for Kalshi.** It matched about 97% of outcomes. Use
  BRTI now that it is available.

## Consequences

- Use only index values received before the decision. A correct settlement
  calculation can still leak future data into a forecast.
- Matching cents does not reveal every rule. Flag results that change with rounding
  or tie handling.
- Fees need the same care: they are assumptions with a venue and a date. Since P-03b
  each lab result names its fee schedule.

## Revisit when

A calculated value differs from an official one, a venue changes its terms, or
QR-001 reports on the open rules.

**Sources:** [RESEARCH.md](../RESEARCH.md) E2 and K1,
[E-01a results](../../experiments/kalshi-binary-feed/E-01a-results.md),
[backlog](../PLATFORM_BACKLOG.md) P-03, PR #2, QR-001 on `codex/qr-001`.

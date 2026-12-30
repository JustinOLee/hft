# KL-01 — Does Kalshi's KXBTC15M price react slowly to the Bitcoin index?

Manager: Platform Engineering Manager, acting for Quantitative Research at the user's
request. Started 2026-12-30 from `main` at `71742fc`. Integration branch:
`claude/sprint-lag`. Quantitative Research reviewed the original analysis on 2026-12-30.
The sections through Clarifications preserve the original plan. See the
[review corrections](#deviations-and-review-corrections-2026-12-30) for limits
on the planned execution and timing interpretations.

**This plan was written before any trade was compared with the index.** Changes after
that point go under "Deviations" with a reason.

## Question

When the index that settles the market (BRTI) moves, is there enough time to buy at the
old price, and does that pay after fees?

## Why history can answer it

- Kalshi's API returns every trade with a microsecond exchange timestamp.
- BRTI history has a value every 200 ms.
- A 20-second live check on 2026-12-30 measured the delays we need. Index label to
  Kalshi's receipt: 59 ms median, 79 ms p95. Receipt to send: 4 ms. Send to this VM:
  about 1 ms. Book messages: 1.3 ms median, 11 ms p99. VM clock error: microseconds.

So an index value labelled `t` can be known here at about `t + 65 ms`. An order cannot
arrive before roughly `t + 100 ms`. History shows the label, not when anyone received it.

## Sample (fixed in advance)

- Days: 2026-11-24 to 2026-12-29 UTC, 36 days. All inside Kalshi's live data tier.
- Each day, 4 UTC hours drawn with `random.Random("KL-01")`, days in order,
  `sorted(rng.sample(range(24), 4))`.
- Each hour, the markets closing at hh:30, hh:45 and (hh+1):00. The hh:15 close is left
  out so that one index hour covers each market with volatility warm-up.
- 432 scheduled markets. Missing or odd ones are listed, never replaced.
- Trades: the last 180 s before close. Block trades are excluded from prices.
- **Train:** 2026-11-24 to 2026-12-11. **Test:** 2026-12-12 to 2026-12-29. Look at the
  test half once, after the code and rules are frozen in a commit.

## Definitions

- `S(t)`: latest BRTI value with label ≤ `t`.
- `q(t)`: chance of YES. Let `m` be the expected final average: known whole-second
  values in `[close − 60 s, close)` with label ≤ `t`, plus `S(t)` for every one still to
  come. BRTI is treated as a random walk with one-second standard deviation `sigma`, so
  each value to come has a known weight in the average. `q = Phi((m − strike) / sd)`,
  where `sd` is the exact standard deviation of the average's unknown part. If nothing
  is unknown, `q` is 0 or 1.
- `sigma`: root mean square of one-second changes over the 900 s ending at `t`.
- YES price of a trade: `yes_price`. A YES taker paid the ask. A NO taker paid
  `1 − yes_price`.
- Fee per contract: `0.07 × p × (1 − p)`, unrounded, on entry only. Unverified; also
  report results before fees.
- **Event:** `|q(t) − q(t − 1 s)| ≥ 0.03`, `t` on the 200 ms grid, 175 s to 5 s before
  close, at least 2 s after the previous event in that market. Direction is the sign.

## Measurements

**M1, timing.** Around each event, the average signed trade price from 5 s before to
10 s after, in 100 ms steps, using the last trade at or before each step. Report the
share of the total move (−5 s to +10 s) already done at −1 s, −0.5 s, 0, +65 ms, +100,
+250, +500 ms, +1, +2 and +5 s. Also correlate 200 ms changes in `q` with price changes
at lags from −3 s to +3 s.

**M2, tradeable profit.** For each delay `d` in 0.1, 0.25, 0.5, 1 and 2 s, buy in the
event's direction at the price paid by the first same-direction taker at or after
`t + d`, within 1 s. Count events with no such trade. Profit per contract:

- *markout*: average trade price from 9 to 11 s after entry (or the last trades before
  close if sooner), minus price paid, minus fee;
- *settlement*: official payout, minus price paid, minus fee.

**M3, price level.** At one random moment per 10 s per market, regress the next 10 s
price change on `q − price`. Also buy whenever the gap exceeds 0.05 and score as in M2.

**M4, last minute.** M1–M3 separately for the final 60 s, where part of the settlement
average is already known, and for the 120 s before it.

Confidence intervals: 95%, from a bootstrap over whole UTC days, 2,000 draws, fixed seed.
Trades in one market, and markets in one day, are not independent.

**Placebo.** Repeat M2 with each market's index taken from the wrong time: shifted 7 s
later. It should lose its advantage. If not, the method is broken.

## Decision rule

**Primary test:** M2 markout after fees, `d` = 0.25 s, all events, test half.

| Result on the test half | Conclusion |
| --- | --- |
| Lower bound > 0 and settlement profit not negative | Promising. Next: check with live books, sizes and competition |
| Upper bound < 0.5 cents | Not worth pursuing at our speed |
| Anything else | Inconclusive. Double the sample once, then decide |

M1, M3, M4 and other delays explain the result; they cannot overturn it. If a slice looks
good, it becomes a new question for new data, because many slices will be examined.

## Known limits

- Trades show prices someone got, not that we would have been first in line. A profit
  here is therefore an upper bound.
- Entering only when a same-direction trade follows may favour moments with stock left.
- Large traders watch the exchanges behind the index and may move before it does.
- Regular changes in who trades here can make December unlike January.

## Clarifications made before any real result was seen, 2026-12-30

From the review of the analysis code (`e2cae88`), which had run on synthetic data only.

1. **Overlapping rules.** An interval such as [0.1, 0.4] cents is above zero and below
   0.5. That counts as *not worth pursuing*: a real effect, too small to matter.
2. **Bid and ask mix.** The average later price is flattered if most later trades are on
   our side. "Promising" therefore also needs the side-balanced markout to have a lower
   bound above zero.
3. **M3's slope is not evidence.** Prices bouncing between bid and ask produce a positive
   slope with no lag at all. It is reported, not interpreted.
4. **M1 shares before the event** are distorted by how events are picked. Negative or
   small shares are not a finding. The correlation by lag is the main timing measure.
5. **Shared clock.** An error of a few hundred milliseconds between index labels and
   trade times would look like an edge, and the 7 s placebo would miss it. The live
   recordings test this: they carry index label, Kalshi receipt time, book time, and our
   own receipt time together.
6. **Ties.** An average equal to the strike settles YES (`greater_or_equal` in the market
   data), with the average rounded to cents.

## Outcome, 2026-12-30

Shelve the tested rule at the assumed fee. Primary held-out markout was
−0.82 cents [−1.45, −0.31]. Gross markout was inconclusive. See the
[results and input hashes](../../experiments/kalshi-index-lag/RESULTS.md).

## Deviations and review corrections, 2026-12-30

- Responses contained 423 scheduled markets. Nine were absent for unknown
  reasons. They were not replaced.
- Quant reproduced the test JSON and identified a mismatch between the
  frozen implementation and clarifications 1 and 2 at `e1ec935`. KL-01c
  gives priority to an upper bound below 0.5 cents and requires a positive
  side-balanced lower bound for a promising result. This post-analysis code
  correction preserves the pre-study thresholds, sample and measured values.
- The planned claim of a profit upper bound in Known limits is withdrawn.
  A same-direction trade is a conditional price proxy. It establishes
  neither executable fills nor an upper bound. The delay is a minimum.
- The −100 ms correlation peak is relative to the modeled probability grid.
  The seven-second shift reselects events and cannot verify clock alignment.
  The separate live-book timing analysis remains unverified.

# KL-01 — Shelve the tested BRTI taker rule under the assumed fee

The [plan](../../docs/tickets/KL-01-index-lag.md) fixed the sample and rule before
analysis. The original run used `359b9cf`. On 2026-12-30 Quant Research reproduced
the held-out output and identified two decision branches that missed the
pre-study clarifications. Correcting them leaves this result unchanged.

## Primary result

The held-out estimate was **−0.815 cents per contract** after an assumed
1.112-cent average entry fee. Its upper confidence bound of −0.309 falls below
the planned 0.5-cent cutoff. **The fee assumption matters.** Before fees the
estimate was +0.296 [−0.349, +0.783], inconclusive under the same thresholds.
The unrounded entry fee of `0.07 × p × (1 − p)` dollars remains unverified.

| M2, 250 ms minimum delay, cents per contract | First 18 days | Last 18 days |
| --- | ---: | ---: |
| Events | 2,329 | 2,600 |
| Markout before fees | −0.17 [−0.67, +0.29] | +0.30 [−0.35, +0.78] |
| Markout after fees | −1.29 [−1.80, −0.84] | −0.82 [−1.45, −0.31] |
| Settlement after fees | −0.62 [−1.71, +0.46] | −0.96 [−2.08, +0.16] |

Intervals use 2,000 bootstrap draws of whole UTC days. The entry proxy is the
first same-direction trade at least 250 ms after an event and within the
following second. Quant found all 2,600 test events had such a trade, with a
median delay of 276 ms and a 95th percentile of 425 ms. Conditioning on
someone else's trade can select unusual liquidity. It guarantees neither a
fill nor a bound on achievable profit. Markout compares that entry with
average trade prices 9–11 seconds later. For 13 test events near close,
the scoring window shifted to the last two seconds before close. The side-balanced check used 2,591 test entries with both sides
present and returned −0.827 [−1.454, −0.311] cents after fees.

## Timing and placebo

On a 100 ms lag grid, the strongest correlation paired changes in trade prices
with changes in the **modeled YES probability** `q` 100 ms later (0.575 train,
0.585 test). This compares 200 ms changes using exchange timestamps and index
labels. Clock offsets, the sampling grid and trade arrival times limit what
we can infer. Adding an observed feed delay to the peak cannot establish
a 160 ms trading advantage. The separate three-market live-book timing
analysis lacks reproducible code in this PR and remains unverified.

Shifting the index seven seconds later selects a different set of events.
The held-out placebo had 2,647 signals and 2,646 entry proxies, with a net
markout of −0.877 cents versus −0.815 for the primary run. It cannot validate
clock alignment. The final-minute subset was imprecise at −0.25 [−2.49, +1.47]
for 513 test entries. Its placebo averaged +0.84 cents for 500 entries.

## Coverage and settlement

- The sample covers 2026-11-24 through 2026-12-29, with 144 complete 5 Hz hours
  and 6,257,479 trades. Responses contained 423 of 432 scheduled markets.
  Why nine were absent is unknown. The original JSON field `not_listed`
  means absent from the response. The design excluded closes at minute 15.
- Quant independently checked all 567 normalized input hashes. The 60
  whole-second samples in `[close − 60 s, close)` matched 423 closing values
  to the cent with half-up rounding. Opening strikes and YES/NO results also
  matched. None of the nine exact half-cent cases distinguished half-up from
  half-even. There were no ties at the published strike.
- For the shifted close window, 121 markets lacked the boundary sample.
  Of the remaining 302, only four matched cents, yet all 302 matched the
  outcome against the published strike. Outcomes alone cannot choose the grid.
- Quant confirmed 924 of 924 aligned live and historical index values. This
  separate sample has no overlap with the eight hours originally planned for
  QR-001. Missing rule versions, revisions, receipt histories and a verified
  restore keep that study open.

## Decision and limits

Stop pursuing this specific taker signal under the tested delay and fee model.
Resting orders and signals from the underlying exchanges were outside scope.
No orders were placed. A new hypothesis needs a separate evaluation.

## Reproduce offline

Use the retained normalized history directory containing `sample.json`,
`markets.json`, `index/` and `trades/`. Write to a fresh output directory.
Keep private files out of Git. The original collection is described in the
[fetch ticket](../../docs/tickets/KL-01a-fetch.md).

```sh
python3 -B research/kl01_lag.py "$HISTORY" --half train --json "$OUT/train.json"
python3 -B research/kl01_lag.py "$HISTORY" --half test --json "$OUT/test.json"
```

| File | SHA-256 |
| --- | --- |
| manifest.json | `3bf8e7888df178cae17e10ea67533f287954f6fb121398cba63c369f51718bc0` |
| sample.json | `bb1614310efc8901d35a78f5e4a66cbbf1821d9c0cee1ab5ebdaf380ee9cac31` |
| markets.json | `9014d7493b09a40dc4481a129418e2760012f38676d449436e535f9e3c5199d1` |
| train.json | `d731ef2c4870bc2c7bccd4d6a558336f4c74ec294cd0f1a7c21ae15e2b986aef` |
| test.json | `ad4108bffc0f3ee80786efec2660c8b924adb5aeed063ca3d81ef3866dc9e8c7` |

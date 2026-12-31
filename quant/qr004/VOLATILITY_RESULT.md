# QR-004c Stage B: the volatility score on the retained index hours

## Disposition: shelve

The upper end of the 95% interval for the gain, 0.00020, is below the mark of 0.0005.
By the rule fixed in [VOLATILITY.md](VOLATILITY.md), a gain of 0.0005 or more from
using the last 60 one-second changes instead of the last 900 is unlikely.

**This is exploratory.** These hours were examined before. It was one run, with no
setting changed and no other window, time or subset tried.

## Numbers

| Quantity | Value |
| --- | --- |
| Markets, days | 423, 36 |
| Mean gain G (900 s minus 60 s) | 0.000053 |
| 95% interval, whole days resampled (2,000 draws, seed 4005) | -0.000088 to 0.000195 |
| `equal_day_gain`, each day weighted equally | 0.000053 |
| Mean `loss_900` | 0.009391 |
| Mean `loss_60` | 0.009338 |
| Mean QLIKE gain (900 s minus 60 s) | -0.142 |
| Markets that needed the variance floor | 0 |

All values are in [volscore_result.json](volscore_result.json).

## What this means

- **The gain is about a tenth of the mark.** 0.000053 is 0.6% of the 900 s score. The
  interval includes zero, so these data do not show that the 60 s estimate is better
  at all. Even the top of the interval is only 39% of the mark.
- **The two scores point opposite ways.** QLIKE is worse for 60 s. It punishes a
  forecast that turns out far too narrow much harder than CRPS does. A negative value
  would have blocked a pass, but it played no part in the shelve.
- **A few busy days do not explain it.** `equal_day_gain` and `gain` agree.
- **`loss_900` is 21% below the expected 0.0119.** The expected figure assumes that
  the 900 s volatility is exactly right and moves are normal. VOLATILITY.md says to
  suspect a smoothed or bouncing index if the two are far apart. Fat tails, or both
  estimates running wide, could also lower it. This run cannot tell these apart, and
  nothing further was tried. If the forecasts are too wide, a narrower one can score
  better on CRPS just by being narrow, so even the small positive G is not evidence
  that 60 s volatility reacts better.

A shelve does not say that 60 s is the wrong window. The 60 s estimate may be slightly
better or slightly worse. It says the gain at T−30 s is too small to pursue. Under the
[sprint plan](../../docs/SPRINT_VISION.md), QR-004 confirmation and QR-006 reopen only
if this study shows a useful gain. It did not.

## Coverage

| | Count |
| --- | --- |
| Scheduled closes (:30, :45 and the next :00 of four hours a day) | 432 |
| Absent from the market list | 9 (three each on Nov 26, Dec 3 and Dec 24) |
| Excluded as duplicate, unfinished or malformed markets | 0 |
| Missing inputs or later prices | 0 |
| Scored | 423 on 36 days, Nov 24 to Dec 29, 2026 UTC |
| Index hours hash-checked | 144, no defects found |
| Markets whose 15 minutes of history starts before the sampled hour | 0 |

The schedule leaves out the :15 closes, whose history would reach into the hour
before. So no market here was short of history, and the window was not shortened.

A count without scores came first: 423 eligible markets on 36 days, against minimums
of 340 and 30.

## Review

The PM recalculated the result from the raw files with separate code: gain 0.000053, interval −0.000094 to 0.000189 with a different
random seed, QLIKE gain −0.142. Two further observations, made after seeing the result and so only leads:

- Squared errors averaged 0.64 of what the 900 s forecast expected and 1.15 of what the 60 s forecast expected. So the 900 s forecast is too
  wide on average.
- One-second index changes may overstate slower moves. That would be a scaling fix, not a reason to reopen this question.

## Limits

- **Examined before.** Nothing here confirms anything on new data.
- **Strikes are assumed, not checked.** G spreads strikes around the average 15
  minutes earlier. No real strike or outcome was used.
- **The interval is probably somewhat narrow.** Volatility lasts for days, and Stage A
  says to read 95% as 91% to 95%. The upper bound is far enough below the mark that a
  modest widening would not reach it.
- **The sample is four hours a day**, about five weeks, one asset and one time before
  the close.
- **Calculation times only.** The export has no receipt times, so this says nothing
  about what was available live. The 900 s and 60 s inputs both end at T−30 s exactly.
- **Nine markets are absent for unknown reasons**, and may not be typical.
- **No trading claim.** The score compares two of our forecasts, not either with the
  market price, and includes no fee or spread.

## Command and inputs

Code revision `e57e8ca46488ba5f778da1ff95e438d9f9b7009b`, clean worktree, Python
3.12.3, clock `source`. `KL01_HISTORY` is the private, read-only dataset.

```sh
python3 -B -m quant.qr004.run_volscore --history "$KL01_HISTORY" --count-only
python3 -B -m quant.qr004.run_volscore --history "$KL01_HISTORY" \
    --out quant/qr004/volscore_result.json
```

The count ran on the runner before it was committed (same file hash). The runner
refuses to overwrite `--out`.

Each index row is a calculation time in epoch milliseconds and a USD price. Only
whole-second rows are used, as exact integer cents with no rounding. A second that is absent, duplicated or unreadable is given to the scorer as
missing; the run had none in any window.

| Input | SHA-256 |
| --- | --- |
| manifest.json | `3bf8e7888df178cae17e10ea67533f287954f6fb121398cba63c369f51718bc0` |
| markets.json | `9014d7493b09a40dc4481a129418e2760012f38676d449436e535f9e3c5199d1` |
| sample.json | `bb1614310efc8901d35a78f5e4a66cbbf1821d9c0cee1ab5ebdaf380ee9cac31` |
| 144 index files (digest of their names and manifest hashes) | `0f479eb844e0464fd58577238132bf9a22b928282acb6db3f61f06e482339bc8` |

The three metadata digests equal Quant's pins. Before the run,
`research/kl01_inventory.py inventory` accepted the dataset (inventory digest
`5e37279822e31f86752daa685016df7f4411b50b6700ba79051af89467fa0024`; the inventory
itself is not committed). Source file hashes are in the JSON.

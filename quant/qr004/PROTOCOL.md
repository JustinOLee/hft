# QR-004 protocol: does faster volatility improve the settlement forecast?

**Version 1, proposed 2026-12-31.** Codex Quant reviews and pins it before any
scoring. Written from synthetic work only: no KL-01 prices, labels or scores were
opened. The author did see the KL-01 trading headline and sample counts quoted in
[the sprint plan](../BACKLOG.md). A change after scoring starts needs a new version,
and results from both versions must be reported.

Nothing here is evidence about real markets. It checks arithmetic and fixes choices.

## 1. The calculation

[baseline.py](baseline.py) gives the chance that the average of the 60 whole seconds
in [T−60 s, T) is at or above the strike. The window is a tested historical
assumption ([decision 005](../../docs/decisions/005-settlement-assumptions.md)).

Let S be the sum of the observed prices, x the current price, K the strike (all in
cents), n the samples left, f the seconds to the next one, and sigma the volatility
in cents per square-root second. Each future price is x plus a driftless random walk,
so the expected average is (S + n x)/60.

The future samples share one path. The move in the first f seconds shifts all n of
them, the next second's move shifts n−1, and the last shifts one. A move counted m
times in the sum adds m² times its variance:

    Var(sum)     = sigma² × [n² f + (n−1)² + … + 1²]
                 = sigma² × [n² f + n(n−1)(2n−1)/6]
    Var(average) = Var(sum) / 3600

The independent check adds min(h_i, h_j) over all pairs of sample delays h, because
two points on one random walk have covariance sigma² × the earlier time.

- **Example.** Two samples at 0.5 and 1.5 s: 4 × 0.5 + 1 = 3. By pairs:
  0.5 + 0.5 + 0.5 + 1.5 = 3.
- **At T−30 s.** n = 29, f = 1: 29² + … + 1² = 8555, so the average has standard
  deviation 1.5416 sigma. Treating the 29 samples as independent gives 0.3476 sigma,
  4.4 times too confident.

| Comparison | Yes when | Threshold for the average |
| --- | --- | --- |
| `raw` | average ≥ K | K |
| `half_up` | average rounded half up to a cent ≥ K | K − 0.5 cent |

Half-up is a working assumption; the venue's rounding order is unverified. With
nothing left to observe, or sigma = 0, the answer is an exact integer comparison and a
tie is Yes. With any sigma above zero, a raw forecast exactly at the strike is 0.5, so
the two cases do not meet smoothly.

**Exact:** prices, S, the margin 60 × (mean − threshold), and the time weights.
**Approximate:** Gaussian continuous prices (they could even go below zero), constant
sigma, no drift, and the last floating-point steps.

**The caller must** supply only prices available at the cutoff. The function sees no
timestamps. It can detect one missing sample only through first_ms above 1000 with a
nonempty prefix, which it refuses. When first_ms is exactly 1000 and a prefix exists,
the cutoff is on a sample, so spot should be the last prefix price. This is not enforced.

### Existing calculations

| | Agreement | Difference |
| --- | --- | --- |
| `research/kl01_lag.py`, `q_value` | Same variance and raw probability for n = 1…60, tested to 10 decimals | Compares raw while samples remain, then half-up once all are known, so its threshold jumps half a cent at the end. Uses dollars in floats with small tolerances. `Model.q` returns no forecast at zero volatility. It accepts index values up to 1 s old and as few as 810 of 900 changes; this study accepts neither. |
| `src/lab/model.rs`, `prob_up_avg` | Same idea | Averages a continuous path. At T−30 s its variance factor is 30³/3 = 9000 against 8555 (standard deviation 2.6% larger), and it weights the known part 30/60, not 31/60. It uses log returns before the final minute and a constant sigma throughout. |

This calculation is therefore not a new signal.

## 2. Simulation check

These settings were fixed, and sent to the coordinator, before the first run.

- Seed 4004, one generator for the cases in order. 40,000 paths per case. Each path
  adds one Gaussian move per sample, then averages 60 prices. No variance formula.
- Pass if |simulated − analytical| ≤ 4 standard errors, sqrt(p(1−p)/40000). A correct
  model fails any of the six checks less than 0.04% of the time.
- Control: a forecast that treats samples as independent must fail the same limit.

| Case | Known | first_ms | Sigma | Spot − strike |
| --- | --- | --- | --- | --- |
| Pre-window, T−90 s | 0 | 30000 | 500 | −3000 |
| Partial, T−30 s | 31, rising 40 a second | 1000 | 300 | +700 |
| Partial, T−29.6 s | 31, flat, 3 below spot | 600 | 2 | 0 |

Result of the first run. No run failed, and no setting was changed.

| Case | Comparison | Analytical | Simulated | Standard error | Deviation | Independent (wrong) |
| --- | --- | --- | --- | --- | --- | --- |
| T−90 s | raw | 0.19689 | 0.19575 | 0.00199 | −0.57 | 0.00000 |
| T−90 s | half_up | 0.19693 | 0.19580 | 0.00199 | −0.57 | 0.00000 |
| T−30 s | raw | 0.80047 | 0.80410 | 0.00200 | +1.82 | 0.99991 |
| T−30 s | half_up | 0.80077 | 0.80432 | 0.00200 | +1.78 | 0.99991 |
| T−29.6 s | raw | 0.30400 | 0.30555 | 0.00230 | +0.67 | 0.01192 |
| T−29.6 s | half_up | 0.36412 | 0.36473 | 0.00241 | +0.25 | 0.06290 |

Raw and half_up use the same paths, so there are three independent checks, not six.
Agreement shows the formula matches its own assumptions, not that BTC follows them.

## 3. Forecasts and contrasts

One forecast time per market: d = T−30 s inclusive. 31 samples known, 29 left,
first_ms = 1000, spot = the price at d. No other times, windows or tuning.

| | Baseline | Challenger |
| --- | --- | --- |
| Sigma | RMS of the last 900 one-second changes | RMS of the last 60 |
| Data | the same 901 whole-second prices, T−930 s to T−30 s | same |

A shorter window adapts sooner after volatility changes, but is noisier: even with
steady Gaussian moves it is off by about 9% (1/√120), against 2.4% for 900.

1. **Primary.** Paired Brier improvement on identical markets:
   (p_base − y)² − (p_fast − y)², with half_up. Null: improvement ≤ 0.
2. **Sensitivities.** The same with raw, and with every day weighted equally. These
   can only block a favorable result, never rescue an unfavorable one. Raw is a weak
   check, because half a cent is tiny next to normal BTC moves.
3. **Added value over the market.** Loss of m minus loss of 0.75 m + 0.25 p_fast, m being
   the quote midpoint. Null: improvement ≤ 0. The weight is fixed, never fitted. It is
   small because m is expected to be the better forecast. The blend helps only if a
   regression of (y − m) on (p_fast − m) through zero has slope above 0.125. Run this
   only on confirmation data, and only if the primary test there passes.

## 4. Eligibility

- **Market.** Finalized KXBTC15M with a valid published strike and official Yes/No.
  The label is the official result, never one computed from index prices. Exact ties
  keep the official label and are counted.
- **Prices.** All 901 whole seconds must be present, unique and valid. A price must be
  calculated exactly at its second: maximum age zero, no carrying, interpolation or
  nearest match. Statuses and their order come from [QR-002a](../tickets/QR-002a.md).
- **Pairs.** An exclusion drops both forecasts. Zero volatility is valid: keep 0 and 1
  forecasts without clipping, and count them.
- **Accounting.** Scheduled, absent, excluded by first reason, and scored, overall and
  by day. Absent never means No.

**Exploratory run ([QR-004b](../tickets/QR-004b.md)).** Source mode: calculation time
alone decides eligibility. It cannot show a forecast was possible at the time. The
published strike is a historical input that may include revisions.

**Later receipt-time run.** A price also needs a receipt time by the decision time, on
clocks with a measured offset. Quotes are the last valid book state received by then:

- both sides present with positive size, and 0 < bid < ask < 1;
- no unresolved sequence gap or disconnect since the last snapshot;
- a message or heartbeat on that connection received within 1000 ms.

The midpoint is a benchmark, not a tradeable price. A last trade never replaces a
missing quote. Report quote coverage, reasons for loss, spread and quote age, plus the
primary result on markets with and without quotes, since quotes may vanish in fast markets.

> **Open problem for Quant.** QR-002a's receipt mode needs the price *calculated* at d to
> be *received* by d. Any positive delivery delay makes that `late`, so real data would
> yield almost no forecasts. Proposed fix, needing a contract change before confirmation:
> keep d as the last calculation time and add a later decision time d + L, with L fixed
> from delay measurements that use no labels. Forecast from prices through d; take quotes
> at d + L. This favors the market slightly, so it is conservative.
> The exploratory run is unaffected.

## 5. Scoring and uncertainty

- [QR-003a](../tickets/QR-003a.md) scores: resample whole sampled-hour UTC days, 2,000
  draws, seed 4003, 95% percentile interval. A market closing at midnight stays with
  its sampled hour's day. One day gives no interval.
- Calibration: bins [0,.2), [.2,.4), [.4,.6), [.6,.8), [.8,1] for each forecast, with
  count, mean forecast and Yes share. Descriptive only.
- Limits: volatility regimes last for days, so neighboring days are not independent, and
  percentile intervals run narrow with few days. Read 95% as optimistic.

### What this sample can detect

An improvement is small here because most markets are nearly decided by T−30 s. Suppose
prices follow the model and the strike was set about 14 minutes earlier. The expected
average then sits about 19 standard deviations from the strike in a typical market, and
only about 10% of markets have a true chance between 1% and 99%. If the baseline's sigma
is wrong by a constant factor and the challenger's is right apart from 9% noise:

| Baseline sigma ÷ true | Expected improvement | Standard error, 423 markets | Markets for 80% power |
| --- | --- | --- | --- |
| 0.7 | 0.00029 | 0.00067 | 18,000 |
| 1.0 | −0.00002 | 0.00017 | none: challenger is worse |
| 1.5 | 0.00056 | 0.00075 | 5,900 |
| 2.0 | 0.00190 | 0.00122 | 1,400 |

The 1.5 row lets the forecast be wrong but not the spread of strikes. When both move together the improvement is
about 0.0004 ([VOLATILITY.md](VOLATILITY.md)).

A perfect forecast would score about 0.012 in this setting. **So the exploratory run will
probably be inconclusive**, even if the challenger helps moderately. An inconclusive
result there is not evidence against it. The table treats markets as independent;
clustering within days makes things worse. The numbers come from:

```python
from math import erfc, exp, pi, sqrt
phi = lambda x: exp(-x*x/2) / sqrt(2*pi)
Phi = lambda x: erfc(-x/sqrt(2)) / 2
S = sqrt(850) / (sqrt(8555)/60)                 # spread of margins in standard deviations
grid = [i/100 for i in range(-1000, 1001)]
noise = [(j/4, phi(j/4)/4) for j in range(-16, 17)]
print(S, 1 - 2*Phi(-2.33/S), sum(phi(z/S)/S * Phi(z)*Phi(-z) for z in grid)/100)
for r in (.7, 1, 1.5, 2):                       # baseline sigma / true sigma
    mean = square = 0
    for z in grid:
        p, b = Phi(z), Phi(z/r)
        for e, w in noise:
            f, w = Phi(z/(1 + e/sqrt(120))), w*phi(z/S)/S/100
            yes, no = (b-1)**2 - (f-1)**2, b*b - f*f
            mean += w*(p*yes + (1-p)*no)
            square += w*(p*yes**2 + (1-p)*no**2)
    sd = sqrt(square - mean**2)
    print(r, mean, sd/sqrt(423), (2.8*sd/mean)**2)
```

**Smallest improvement worth having: 0.0005**, about 4% of that 0.012 and roughly what a
1.5× volatility error costs. This is a judgment about forecasts, not about profit.

## 6. Exploratory decision

All KL-01 markets, both halves, are exploratory: both have been examined. No split of
them can confirm anything. Apply the first rule that matches.

| Condition | Disposition |
| --- | --- |
| Hash, schedule or code-revision check fails | No scores. Return to Quant. |
| No eligible pair, or no interval | Inconclusive. |
| Upper bound ≤ 0 | Shelve the challenger for this sample. |
| Lower bound > 0, both sensitivities > 0, at least 340 pairs on at least 30 days | Propose confirmation on untouched markets. Nothing more. |
| Anything else | Inconclusive. Keep the finding; do not search for a better cutoff or window. |

The minimums are about 80% of the 423 known markets and of the 36 sampled days.
For an inconclusive result, add one description: upper bound below 0.0005, "no
worthwhile improvement seen"; otherwise "too imprecise to tell".

Record every run, including failed ones. There is one primary test, so no correction for
multiple tests. Any extra analysis is labeled post hoc and cannot change the disposition.

## 7. Confirmation, if ever proposed

Needs its own ticket, a resolved receipt contract and QR-001b's settlement assumptions.

- **Split by time.** Use only markets opening at least one full UTC day after the final
  protocol, code and sample size are pinned. Never return exploratory days to the sample.
- **Size, set once.** Days D = max(60, ceil((2.8 s / 0.0005)²)), where s is the
  exploratory standard error × √(exploratory days), adjusted for the planned markets
  per day. This gives about 80% power. Above 180 days, defer the study as infeasible.
- **One look** at the end. No interim scores, extensions or dropped days.
- **Two tests in order.** Primary first; added value over the market only if it passes.
  Each passes with a 95% interval wholly above 0. The fixed order keeps the chance of any
  false pass at about 2.5%, with no further correction.
- **Coverage.** At least 80% of scheduled markets scored for the primary, and quotes on at
  least 80% of those for the second. Below that, inconclusive.
- **Dependence.** Repeat the interval with 7-day blocks. If it includes 0, inconclusive.
  QR-003a has no such option, so this needs a reviewed addition.
- **Outcomes, first match.** Lower bound > 0 with sensitivities > 0: supported at this cutoff only.
  Upper bound < 0.0005: reject as not worthwhile. Otherwise inconclusive, and closed.
  An estimate below 0.0005 that passes is reported as real but too small to pursue.

Passing says nothing about profit. Fees, spread, fills and speed need a separate study.

## 8. Reproduce

From the repository root, with Python 3.12 and no other packages:

```sh
python3 -B -m unittest -v quant.qr004.test_baseline
git diff --check
```

First run: Python 3.12.3, ARM64 Linux, about 7 seconds, on uncommitted files over
`a8774cb`. The suite prints the simulation table above on every run.

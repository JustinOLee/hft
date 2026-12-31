# QR-004c: scoring the volatility forecast directly

**Stage A, method only. Everything here is made-up data;** no retained price or result was opened.
Stage B has since run once: [shelve](VOLATILITY_RESULT.md).
Ticket: [QR-004c](../tickets/QR-004c.md). Code: [volscore.py](volscore.py).

## Main finding: there is little to win

At T−30 s most markets are already decided, so better volatility helps few of them. In nine invented settings,
most with changing volatility or jumps, even a forecast that **knew the true volatility** beat the 900 s estimate by 0.0005 Brier
in only one, the most extreme. The 60 s estimate never averaged that much.

So Stage B is a **cheap way to shelve the idea**, not a likely discovery. With 423 markets on 36 days it shelves in 96% or
more of repeats in seven of the nine settings. The question does not justify a long study.

This rests on invented volatility patterns. Only Stage B can show how the real index behaves.

## The conversion, checked

1. The Yes chance depends on whether A, the unknown part of the average, beats a distance t (strike minus expected average).
   The Brier score at t is (forecast chance − result)². Adding that up over every t is exactly the CRPS.
2. A real market has one t. If t is spread with density g, the expected Brier score is the sum of g(t) × Brier(t).
3. The score is nonzero only near t = 0, within a few times 1.54 sigma. If g is normal with a standard deviation of
   √850 sigma = 29 sigma, it is nearly flat there. So expected Brier = g(0) × CRPS, with g(0) = 0.3989 / (√850 sigma).

**The formula in the ticket is right.** Numerical integration over strikes agrees within 0.5% in the tested example. A
separate simulation used 60,000 one-second price paths, real strike averages and Yes/No results, with sigma900 twice too high:
the Brier gain was 0.00092 ± 0.00002 and G was 0.00095 ± 0.00001 (standard errors).

**G is computed per market, then averaged.** The past 15 minutes set both sigma900 and how far the price has moved from the
strike, so each market has its own density. Dividing by an average sigma would let volatile markets dominate.

What it assumes about strikes:

| Assumption | If wrong |
| --- | --- |
| The strike is about the average price 15 minutes earlier, and price moves have no preferred direction | Strikes near or far from the price make G too low or too high |
| The spread is √850 sigma | Counting both averaging windows gives √877.6, so G is 1.6% too high. Kept, to match the protocol |
| Moves add up to a normal distance | In the simulations with a real gain, G was between 15% below and 4% above it |

The protocol values a 1.5× volatility error at 0.00056. It let the forecast be wrong but not the strike spread. When sigma900
is high because the past really was more volatile, strikes are wider too, and the same error costs about 0.0004.

## The mark: keep 0.0005

If the 60 s forecast is exactly right, the Brier gain is the mean squared gap between the two forecasts. If it is noisy, the
gap overstates the gain. From `gaps`, with the baseline wrong by a constant factor:

| Brier gain | Typical (rms) gap, all markets | Same, contested 10% | Average fee there | Profit per market at the baseline's price |
| --- | --- | --- | --- | --- |
| 0.0002 | 1.4 cents | 4.6 cents | 0.84 cents | 0.33 cents |
| 0.0005 | 2.3 cents | 7.2 cents | 0.84 cents | 0.54 cents |

Contested means the baseline says 1% to 99%. The fee is the unverified 0.07 × p × (1 − p), before any rounding up.

- **The fee argument alone does not support 0.0005.** Averaged over all markets the gaps look like the 1.75-cent maximum fee.
  But they sit in the contested tenth, where even a gain of 0.0002 means gaps several times the fee.
- **That profit is imaginary.** It needs someone trading at the 900 s forecast's price, with no spread. The real rival is the market.
- **Catching the market supports it better.** In [one outside study](https://github.com/Sadat246/Kalshi-Quote-Control), at one
  minute before close, the market scored 0.0295 and a 900 s model 0.0308: 4% better. Here 4% of the expected 0.0119 is
  0.0005. A smaller gain would probably still leave us behind the price. This is one unreviewed study at another time.

So 0.0005 stays. It is a judgment about usefulness, and nothing found here supports a better number.

## Rule for Stage B

Fixed before any real score. Two changes from the ticket: the minimum sample now applies to shelving too, and "pass" is defined.

| Result | Rule, first match |
| --- | --- |
| **Inconclusive** | Under 340 markets or 30 days, or over 1% of markets needed the variance floor |
| **Shelve** | Upper bound of G below 0.0005 |
| **Pass** | Lower bound of G above 0, mean G at least 0.0005, mean QLIKE gain above 0 |
| **Inconclusive** | Anything else |

**A pass claims two things:** the 60 s estimate is better, and our best estimate of the gain reaches 0.0005. It does **not**
claim the true gain is that large. A true gain of exactly 0.0005 passes about half the time, however much data there is. For
an 80% chance the true gain must exceed the mark by about 0.84 standard errors: roughly 0.00055 to 0.0006 here.

**A shelve claims** that a gain of 0.0005 or more is unlikely. The 60 s estimate may still be slightly better.

## How often each result happens

423 markets on 36 days, 300 repeats each (200 in the second group, 400 for the wild days). Percentages are good to about
±3 points near 0 or 100 and ±7 in the middle (two standard errors). G values are in units of 0.0001, so the mark is 5.
"Real" means the lower bound is above 0. "Best" is the gain from knowing the true volatility.

| Volatility pattern | G | True Brier gain | Best | Real % | Pass % | Shelve % | Inconclusive % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| steady | -0.23 | -0.23 | 0.02 | 0 | 0 | 100 | 0 |
| steady, jumps | -0.92 | -0.91 | 0.16 | 0 | 0 | 100 | 0 |
| mild, jumps | -0.15 | -0.15 | 1.07 | 1 | 0 | 100 | 0 |
| medium, slow | 0.37 | 0.42 | 0.81 | 14 | 0 | 100 | 0 |
| medium | 1.59 | 1.66 | 2.44 | 74 | 0 | 97 | 3 |
| medium, jumps | 0.93 | 0.97 | 2.49 | 25 | 0 | 99 | 1 |
| medium, fast | 2.79 | 2.82 | 4.47 | 93 | 0 | 63 | 36 |
| strong, jumps | 1.45 | 1.70 | 3.36 | 44 | 0 | 96 | 4 |
| strong, fast | 4.43 | 4.80 | 6.90 | 100 | 29 | 12 | 60 |
| baseline 0.7x | 4.17 | 4.12 | 4.52 | 97 | 25 | 15 | 60 |
| baseline 1.5x | 3.76 | 3.70 | 3.93 | 100 | 2 | 52 | 46 |
| baseline 2x | 9.53 | 9.34 | 9.65 | 100 | 100 | 0 | 0 |
| both 30% low | -0.32 | -0.31 | 0.04 | 0 | 0 | 100 | 0 |
| both 30% high | -0.13 | -0.13 | 0.00 | 0 | 0 | 100 | 0 |
| baseline 0.85x, jumps | -0.57 | -0.58 | 0.62 | 0 | 0 | 100 | 0 |
| rare huge jumps | 1.03 | 0.99 | 2.69 | 24 | 0 | 97 | 3 |
| baseline 1.62x | 5.16 | 5.07 | 5.31 | 100 | 58 | 1 | 40 |
| calm, a few wild days | -0.04 | 0.00 | 1.44 | 1 | 0 | 99 | 1 |

- **False passes:** none were seen in the seven settings where the 60 s estimate was no better.
- **Fat tails** make the 60 s estimate worse, because one jump distorts it more.
- **Few days are dangerous.** With uneven days, the 95% interval held the true value 65% of the time for 5 days, 82% for 10
  and 91% for 36. Ignoring the 30-day minimum, 5 days would pass 13% of the time against 2% for 36. Read 95% as 91% to 95%.

Pattern settings (size, half-life and jumps) are in [test_volscore.py](test_volscore.py).

## What would make the result misleading

- **Strikes not spread as assumed.** Stage B does not check this. QR-004b's Yes/No scores would.
- **A few volatile days dominate.** Compare `equal_day_gain` with `gain`; a sign change is a warning.
- **A smoothed or bouncing index** makes one-second changes misstate later moves, for both estimates. If `loss_900` is far
  from 0.0119, suspect this. A 30% error in both did not create a pass.
- **A narrower forecast can win by being narrow.** Under fat tails, CRPS can prefer a width below the true standard
  deviation. A gain does not prove that 60 s volatility reacts better.
- **Missing seconds may not be random.** Excluded markets may be the busy ones. Read the counts by day.
- **Volatility lasts for days**, so neighboring days are not independent and the interval is somewhat narrow.
- **Reading a pass as confirmation.** These hours were examined before.
- **Reading a shelve as "60 s is the wrong window".** Only one window and one time were tried.

## Running it

```sh
python3 -B -m unittest -v quant.qr004.test_volscore
python3 -B -m quant.qr004.test_volscore gaps      # also: paths, rules, extras
```

Stage B is one call, `volscore.evaluate(markets)`, with (market ID, sampled day, close, ticks) for each scheduled market and
`None` as the ticks of an absent one. Ticks are in QR-002a's format and must run on to one second before the close. The 29
later prices are the outcome, so a missing one excludes the market and is counted separately.

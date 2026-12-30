# KL-01 result: Kalshi's price moves before the index, not after

Date: 2026-12-30. Plan: [KL-01](../../docs/tickets/KL-01-index-lag.md), written before any
trade was compared with the index. Code frozen at `359b9cf`, then the test half was run once.

## Answer

**Not worth pursuing at our speed.** When the index (BRTI) moves the odds by 3 cents or
more, KXBTC15M has already moved. Buying after an index move loses about 0.8 cents per
contract after fees. The planned decision rule needed an upper bound of at least 0.5 cents;
it was −0.31.

| Buy 0.25 s after the index's timestamp, cents per contract | First 18 days | Last 18 days (the test) |
| --- | ---: | ---: |
| Events | 2,329 | 2,600 |
| Profit before fees, scored against prices 9–11 s later | −0.17 [−0.67, +0.29] | +0.30 [−0.35, +0.78] |
| **After fees (primary test)** | −1.29 [−1.80, −0.84] | **−0.82 [−1.45, −0.31]** |
| After fees, held to settlement | −0.62 [−1.71, +0.46] | −0.96 [−2.08, +0.16] |

Brackets are 95% intervals from resampling whole days. Average fee: 1.1 cents.

## Timing

| | Trades, 423 markets | Live order book, 3 markets |
| --- | --- | --- |
| Strongest match between index and price changes | price 100 ms **earlier** | price 100 ms **earlier** |
| Correlation there (first / last 18 days) | 0.58 / 0.59 | 0.35 |
| Correlation with price 300 ms or more later | under 0.04 | under 0.03 |

About 87–95% of an event's price move is finished at the index's own timestamp. The index
then takes a further 56–58 ms to reach this VM. By the time we see it, the price is about
160 ms ahead.

The likely reason is that the index is computed from prices on several exchanges, and
traders watching those exchanges directly act first. This study did not test that.

## The final minute

Part of the settlement average is already known in the last minute, so this looked like the
best chance. After fees, 0.25 s delay: −0.41 [−1.50, +0.59] and −0.25 [−2.49, +1.47].
There is no sign of an edge, but with 385 and 513 events the range is wide. The placebo with
the index 7 s late scored *higher* on the test half (+0.84), which shows how noisy it is.

## Data and checks

- 423 of 432 planned markets, 2026-11-24 to 2026-12-29; 6,257,479 trades; 144 hours of
  index values with no gaps. The other nine were never listed: three Thursday mornings.
- The 60-second index average matched Kalshi's settlement value to the cent in **423 of 423**
  markets, and the YES/NO result in all of them. This extends the evidence in E-01a.
- Live and historical index values with the same timestamp were identical, 924 of 924.
- The analysis found a planted 1-second delay in synthetic data and no profit where none
  existed. The live-book timing used separate code.

## What this does not show

- That no edge exists in this market. It tests taking prices after index moves.
- What a faster signal could do, such as watching the underlying exchanges directly. That
  competes on speed with firms already doing it.
- Anything about resting orders. Whoever quotes here faces traders who know about 100 ms
  more than the index shows, so a maker using only the index would tend to be picked off.
- The fee formula is unverified. It does not decide the answer: before fees, the result is
  not distinguishable from zero.

## Recommendation

Stop work on index lag. Do not collect more BRTI recordings for it. Reopen only with a
signal that leads the index, and measure that signal's lead over Kalshi's *price*, not over
the index.

## Reproduce

```sh
python3 research/kl01_fetch.py --out DIR --hft PATH_TO_HFT --hft-cwd REPO
python3 research/kl01_lag.py DIR --half train --json train.json
python3 research/kl01_lag.py DIR --half test --json test.json
```

The download takes about an hour; each half takes about a minute. Raw data stays out of Git.

SHA-256: manifest `3bf8e7888df178cae17e10ea67533f287954f6fb121398cba63c369f51718bc0`,
train.json `d731ef2c4870bc2c7bccd4d6a558336f4c74ec294cd0f1a7c21ae15e2b986aef`,
test.json `ad4108bffc0f3ee80786efec2660c8b924adb5aeed063ca3d81ef3866dc9e8c7`.

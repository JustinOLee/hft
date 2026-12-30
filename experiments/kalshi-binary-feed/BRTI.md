# E-01a live follow-up

The pilot records one KXBTC15M contract and BRTI over independent authenticated
WebSockets. It sends only market-data subscriptions and WebSocket control frames.
There is no order handling. Keep raw logs and CSV under ignored data storage.
Recordings include network addresses. Never publish them without sanitization.

## Run

Use the existing Kalshi production credentials from a working directory where
the configured key path resolves. Paths below assume the repository root.
A new session directory is required. Select the active ticker, its published
floor strike and its UTC close from the GET response. Start more than a minute
before close and choose a duration that runs several seconds past it.
The example uses shell variables for the ticker, duration, close in epoch
milliseconds and strike in dollars. Captures are gzip-compressed JSONL.

```sh
cargo build --locked
mkdir -p data
target/debug/hft get '/trade-api/v2/markets?series_ticker=KXBTC15M&status=open&limit=3'
target/debug/hft brti-record "$TICKER" "$SECONDS_TO_RECORD" data/pilot
python3 research/brti_capture.py data/pilot --csv data/pilot/aligned.csv
python3 research/brti_response.py data/pilot/aligned.csv "$CLOSE_MS" "$STRIKE"
target/debug/hft get "/trade-api/v2/markets/$TICKER"
```

Offline checks use only Python 3.11 standard library and the Rust unit suite.

```sh
python3 -m unittest discover -s research -p test_brti.py
cargo test --locked
```

For the historical comparison store a settled-markets response and disjoint
hourly history responses in a separate ignored directory. Choose a settled
market page covering the hours. Repeat the history request with one new file
per completed UTC hour, respecting account limits. Each request uses the
existing signed GET command. Run sequentially since default GET log names
have one-second resolution.

```sh
mkdir -p data/history-check
target/debug/hft get '/trade-api/v2/markets?series_ticker=KXBTC15M&status=settled&limit=400' > data/history-check/settled.json
target/debug/hft get "/trade-api/v2/cfbenchmarks/history/values?id=BRTI&timespan=HOUR&timestamp=$HOUR_UTC" > "data/history-check/history-$HOUR_ID.json"
python3 research/brti_history.py data/history-check
```

Use an ISO UTC hour such as `2026-12-23T18:00:00.000Z`. Duplicate whole seconds
fail the check. The historical sample includes the start and excludes the close.
Decimal comparisons round half up to cents. A match is empirical evidence for
the selected windows. The API may return empty results for an unfinished hour.

## Measurement plan

The raw log retains each incoming JSON text, including the nested index frame,
and local wall time when logging begins. Each socket has its own sequence.
The offline analysis fails on gaps, failed/unfinished logs, regressing local
time, invalid deltas or missing BRTI seconds. A reader failure requires a new
capture. The requested duration covers both readers and includes startup time.
Initial DNS/TCP/TLS setup uses the existing client and can outlast that duration.
A completed file alone does not establish coverage of the final minute.

Kalshi sends a ping after 10 seconds without data. The recorder logs these as
`ws_ping`, and a capture fails after more than 15 seconds with neither data nor a
ping. The analysis checks the book log again and leaves quotes blank after its last
data or ping. This separates a quiet book from a dead connection, but does not show
that messages arrived on time. Captures made before this change are rejected if their
longest silence exceeds the limit.

- Separate source label to Kalshi receipt, receipt to Kalshi send timestamp,
  and local log timestamp minus send timestamp. Only the middle interval uses
  Kalshi timestamps at both ends. Clock offsets can dominate cross-host intervals.
  Report median and nearest-rank p95. No assumption of synchronized clocks.
- Reconstruct both sides with exact decimal prices and quantities. For each
  index tick take the last book observation strictly earlier in local time.
  The book timestamp lets downstream consumers exclude stale observations.
- Compare the two 60-sample windows around the close and all running averages
  using the [feed definitions](https://docs.kalshi.com/websockets/cfbenchmarks-value).
  The live running field should include the close and exclude the start.
  Keep the live and historical conventions separate until directly compared.
- For a descriptive pilot only, project the closing average by holding the
  latest price constant for remaining seconds. Sign the next midpoint change
  toward YES if the projection exceeds the strike and toward NO otherwise.
  Skip projection ties. Use counts 1 through 58 with the following pre-close
  tick, requiring observed intervals of 0.5–1.5 seconds, positive spreads and
  report results with no quote-age limit and with a one-second limit, side by side.
  The pilot below used one second only. Report exclusions through the denominator.
  A missing outcome-side bid makes the midpoint unavailable.
- This diagnostic cannot identify price lag. A directional trend, a quote near
  its payout bound, or competing information can also explain the result.
  A lag study needs many independent markets, changes in conditional forecasts,
  a same-market baseline, and separate pre/post tick response measurements.
  This pilot does not measure executable profit.

## Pilot results for the 2026-12-23 19:15 UTC close

Recorded KXBTC15M-26DEC231415-15 for 640 requested seconds on Darwin arm64,
Rust 1.100.0 debug, Python 3.11.0. Capture started with local changes on
979ed88 before the recorder and analysis commit 8e6bc12. Review at 98f8305.
The short smoke run passed replay. The full run retained brti.log and aligned.csv,
but the raw book.log was absent at final review. Book sequence integrity and
quote reconstruction for that run cannot be independently rechecked here.

All 639 live BRTI observations passed sequence and one-second spacing checks.
After the hour completed, 639/639 prices matched REST history at the identical
millisecond timestamp. Shifting one second in either direction matched only
3/639. This contradicts the tentative historical label-shift explanation in
[E-01a](E-01a-results.md) for this market.

| Interval in ms | Median | p95 |
| --- | ---: | ---: |
| Source timestamp to Kalshi receipt | 65 | 116 |
| Kalshi receipt to send timestamp | 4 | 7 |
| Local log time minus send timestamp | -80.413 | 133.577 |

The negative local median prevents inference of one-way network delay.
The final market GET reported expiration 46961.54 against strike 46869.41.
At close, avg_60s_data was 46961.54083333. The 60 whole seconds including
the start and excluding the close reproduce that result. The final running
field was 46961.79350000. All 60 running values matched the alternative
start-exclusive, close-inclusive calculation within 1e-8. Use the trailing
window for further validation. Reconstruct the partial sum from available
ticks and never import a future close tick into a prediction.

The aligned CSV had a YES bid and no YES ask in all 60 final-minute samples.
Zero of 58 pairs qualified. Price response remains unresolved. Sample multiple
closes including near-strike markets, retain compressed books and record
clock offsets before drawing latency conclusions.

Separate historical validation covered the 06 and 18 UTC hours on December
20–23, 2026. All 32 expiration values matched to cents, with 28,800 whole
seconds and zero partial windows. The live market adds a separate observation.

Reproduce with the commands above using close_ms 1798053300000, strike
46869.41 and the completed 19 UTC history hour. Compare each nested source
time and decimal value to the history entry with the same time. The local
input fingerprint is SHA-256 of concatenated files in filename order
(aligned.csv, brti.log, eight history*.json, live-hour-final.json, settled.json)
`a591c09dc593f5ab073373a08ddfb8ba7837d58ae86663fddf47e6eb4116a4a4`.
Keep the 19 UTC response separate from the eight historical sample files.

## Offline correction after QR-001 review

The original response diagnostic at `4c1f8c2` omitted the first price and
gave the current price one extra weight. For the candidate interval [T−60,T),
at second i after T−60 the corrected diagnostic sums observations 0 through i
and fills only 59−i future slots with price i. It ignores the published running
field. The next quote determines response only. The 58 cutoffs are unchanged.

Use a complete aligned minute in receipt order. Missing, duplicate or reordered
seconds and regressing receipts invalidate the run. A stale or missing quote
excludes its adjacent pairs while the index tick still contributes to later
projections. This diagnostic compares unrounded projections with the strike
and skips ties. It does not establish the exchange grid or payout rule.

The original pilot inputs were deleted. The fingerprint above documents their
provenance but cannot restore them. No corrected empirical run is claimed.
The zero eligible pairs in the pilot give no evidence of a directional response.

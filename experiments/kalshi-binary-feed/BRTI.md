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
milliseconds and strike in dollars. Allow disk space for uncompressed JSONL.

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
  both quote ages at most one second. Report exclusions through the denominator.
  A missing outcome-side bid makes the midpoint unavailable.
- This diagnostic cannot identify price lag. A directional trend, a quote near
  its payout bound, or competing information can also explain the result.
  A lag study needs many independent markets, changes in conditional forecasts,
  a same-market baseline, and separate pre/post tick response measurements.
  This pilot does not measure executable profit.

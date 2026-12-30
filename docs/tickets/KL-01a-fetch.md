# KL-01a — Download the trades and index values for the lag study

Manager and specialist: Platform Engineering Manager; historical data specialist.
Status: done 2026-12-30, see [KL-01](KL-01-index-lag.md#outcome-2026-12-30). Branch: `claude/kl01a-fetch`, integrating into `claude/sprint-lag`.
Owned files: `research/kl01_fetch.py`, `research/test_kl01_fetch.py`. Read-only: the rest.
Network scope: read-only GET requests to Kalshi market data, as below. No orders, no
WebSockets, no other hosts. The key may be used only through `hft get`.

## Read first

`KL-01-index-lag.md` ("Sample"), `research/fetch_kalshi.py`, `docs/kalshi.md` ("Rate limits").

## Sources

- Markets, no key: `GET https://external-api.kalshi.com/trade-api/v2/markets`
  `?series_ticker=KXBTC15M&min_close_ts=&max_close_ts=&limit=`, with a cursor.
- Trades, no key: `GET .../markets/trades?ticker=&min_ts=&max_ts=&limit=1000&cursor=`.
  Newest first, about 8 pages per market.
- Index, key needed: `hft get "/trade-api/v2/cfbenchmarks/history/values?id=BRTI&timespan=HOUR&timestamp=2026-12-29T20:00:00.000Z"`.
  Prints JSON with 18,000 values at `data.payload[]` (`time` in ms, `value` string).
  Run from the main checkout, where the key is configured, using the ready-made binary
  there. Calls must be at least 1.1 s apart: its log names have one-second resolution.

## Limits that matter

- Requests without a key got a 429 after about ten in a row. Start at 2 per second. On
  a 429, back off exponentially from 2 s and lower the rate. Never exceed 4 per second.
- Send a generic User-Agent with no personal or project details.
- The whole job takes tens of minutes. It must resume: skip finished files, write to a
  temporary name and rename when complete.

## Output (the contract for KL-01b)

Under an output folder given on the command line, never in Git:

- `sample.json`: the 432 scheduled closes (`close` in Unix s, `day`, `half` = train/test).
- `markets.json`: list of `ticker, open, close` (Unix s)`, strike, expiration_value,
  result, status, day, half`. Decimal values stay strings.
- `trades/<ticker>.csv.gz`: header `created_us,yes_price,count,taker_side,is_block`,
  sorted by time, then trade id; prices and counts as given; `created_us` an integer.
- `index/<YYYYMMDDTHH>.csv.gz`: header `time_ms,value`, values as given.
- `manifest.json`: per file its rows, SHA-256 and retrieval time; counts of requests and
  429s; code revision; every missing, odd or excluded market and why.

## Acceptance criteria

1. The sample matches KL-01 exactly: 144 hours, 432 closes, 216 per half. A test pins the
   first and last day's hours.
2. Trades cover `[close − 180, close)`; no duplicate trade ids; pages overlap or join
   without a gap. An interrupted or failed market leaves no finished-looking file.
3. Each index file has 18,000 values exactly 200 ms apart, or is listed as odd.
4. For every market, the mean of the 60 whole-second values in `[close − 60 s, close)`,
   rounded half up to cents, is compared with `expiration_value`. Report matches/total
   and every mismatch. This is a strong check that times line up.
5. Offline tests use a fake server: paging, 429s, resume, a cut-off page, no trades.
6. Do not compare trades with index moves. That belongs to KL-01b.

## Handoff

Run the tests, then start with one day. Check it, then fetch the rest. Return a commit, the
manifest's summary, any deviation, and the folder size. Standard library only.

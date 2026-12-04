# E-01a results: Kalshi's settlement-index feed

Date: 2026-12-04. Code: `main` after `7f1305f`, plus the new `hft get` command.
Method: read Kalshi's docs, then made signed read-only GET requests with the
existing prod API key. No orders were placed. No WebSocket capture yet.

## Answer

**Yes. Kalshi gives us the exact index that settles KXBTC15M, live and
historically, as JSON.** The binary (SBE) format isn't needed for any of it.

| Question | Finding | Evidence |
|---|---|---|
| Is there a live BRTI feed? | Yes: WebSocket channel `cfbenchmarks_value` (about 1 tick/s) and `cfbenchmarks_value_5hz` (up to 5/s), `index_ids: ["BRTI"]`, host `external-api-ws.kalshi.com`, signing path `GET /trade-api/v2/external-feeds` | Docs (hashes below) |
| JSON or binary only? | JSON is the default; SBE is optional (templates 32/33) | `binary-data.md`: "JSON is the default" |
| What's in a message? | The raw CF Benchmarks frame, Kalshi's receive time (`received_at`), a trailing 60 s average, and in the last minute before each quarter-hour close, the running settlement average (`last_60s_windowed_average_15min`) | `cfbenchmarks-value.md` |
| History? | Yes: REST passthrough `GET /trade-api/v2/cfbenchmarks/history/values?id=BRTI&timespan=HOUR&timestamp=...`; returned 18,000 ticks per hour, one every 200 ms | Live requests, 2026-12-04 21:00–23:10 UTC |
| Access and cost | Our normal API key; 50 read tokens per passthrough request (about 4 requests/s on the Basic tier) | `rest-passthrough.md` |

## The settlement rule, reproduced exactly

For the 7 KXBTC15M markets that closed 21:30–23:00 UTC, the **mean of the 60
whole-second BRTI history values in `[close − 60 s, close)`** equals Kalshi's
published `expiration_value` **to the cent, 7 of 7**. Each market's
`floor_strike` is the previous market's `expiration_value`.

Close variants miss: all 5 Hz ticks (off by $0.01–$2.51), or the window
`(close − 60 s, close]` (off by up to $1.36). The docs describe the live
feed's window as `(close − 60 s, close]`; the history labels each second by
its start, which explains the one-second shift. Check this on the live feed.

Compare with our earlier proxy: Coinbase reproduced the result 97.0% of the
time (RESEARCH.md, K1), not the value itself.

## What this changes

- E-01b–d (decoder and benchmarks) are **not needed** for this data. They
  stay optional for their own learning value.
- Research can now use the exact settlement index instead of Coinbase:
  re-run the Kalshi experiments (K1–K6) with BRTI history.
- New question worth testing: in the final minute, part of the settlement
  average is already known exactly. Does Kalshi's price keep up with that,
  or does it lag? Needs Kalshi book data finer than 1-minute candles, i.e.
  a live recording of the book plus this feed.

## Not yet verified

- The live WebSocket channel itself (message rate, `received_at` vs the
  source time, i.e. how late Kalshi relays the index). Next step: a short
  read-only capture.
- Whether the history matches on more than 7 markets, or across days.

## Sources (fetched 2026-12-04, SHA-256)

Not vendored (third-party docs); re-fetch and compare the hashes.

- `https://docs.kalshi.com/websockets/binary-data.md`: `1f127070ba85712a2914c3d331c1c0a246b8fb55b54db9ecddf59b49ea40c040`
- `https://docs.kalshi.com/websockets/cfbenchmarks-value.md`: `dbc86dbe6f41f76e909cac3d5ca802171b88db3eb9457ebed98d43d06863a0a6`
- `https://docs.kalshi.com/websockets/cfbenchmarks-value-5hz.md`: `a4375c4c1e445b1266bed367b6597193359c138b422dd547f6f2d3e568788c1e`
- `https://docs.kalshi.com/cfbenchmarks/rest-passthrough.md`: `a8925316af2028733f13ae9ccb21ef129e1ab284b3bc82e41cf6d561e80e6096`

## Reproduce

```sh
cargo build --release
./target/release/hft get "/trade-api/v2/markets?series_ticker=KXBTC15M&status=settled&limit=8"
./target/release/hft get "/trade-api/v2/cfbenchmarks/history/values?id=BRTI&timespan=HOUR&timestamp=2026-12-04T22:00:00.000Z"
# mean of values whose time is a whole second in [close-60s, close) == expiration_value
```

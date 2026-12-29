# Platform state

**As of 2026-12-29**, with PR #2 included. If you are reading this on `main`, PR #2
has merged. Owner: Platform Engineering Manager.

Update this page when a pull request merges, a correctness issue is found or fixed,
or the milestone changes. Replace old entries; Git keeps the history. If the date
above is old, check the code before trusting this page.

This page says where things stand. The [backlog](PLATFORM_BACKLOG.md) defines the
work, and [ARCHITECTURE.md](ARCHITECTURE.md) explains the code.

## Current milestone

**Trustworthy replay:** the same recording gives the same result, with gaps and
assumptions visible. [PR #2](https://github.com/JustinOLee/hft/pull/2) adds the input
checks. Next: try them on a real recording, then P-03 and P-04.

No trading strategy has shown an edge after fees. That is a valid result, not a
defect to fix ([research journal](RESEARCH.md)).

## What works

| Capability | Status | Evidence |
| --- | --- | --- |
| Kalshi connection, books, gap recovery | Works | Unit tests; live runs in November 2026 |
| Deterministic core replay | Works | `scripts/check_replay.sh` (**live**, opt-in) compared live and replay output |
| Place and cancel one order | Works | One 1-cent order in prod, 2026-11-21 |
| Market making, positions, risk limits | Not built | L-01, L-02 |
| Lab recording: Coinbase, Kraken, Polymarket | Works, with gaps | Short reconnect gap at each five-minute boundary |
| Lab backtest, export, audit, sweeps | Works, with the issues below | Unit and command-line tests; not proof of realistic fills |
| Stopping a recording with Ctrl-C | Works offline | Tests send a real interrupt to fake feeds; not yet tried on live feeds |
| Replaying a cut-off recording | Works with `--allow-incomplete` | [Recovery rules](tickets/P-06-integrity.md#prefix-recovery) |
| BRTI and Kalshi book recorder | Works; one live pilot | [Method and results](../experiments/kalshi-binary-feed/BRTI.md) |
| Offline demo | Works | [README](../README.md) |
| Live paper trading | Not built | P-10 |
| Kalshi settlement index (BRTI) | Readable with `hft get` | [E-01a results](../experiments/kalshi-binary-feed/E-01a-results.md): 7 of 7 settlements matched to the cent |
| Discovery research packets | Works offline | `discovery/scripts/test-packet.sh` |
| Automated checks on GitHub (CI) | Not built | P-07 |

On 2026-12-29, 71 Rust tests and 7 Python tests passed on ARM64 Linux with the
PR #2 changes combined. All of them are offline and use synthetic data.

## Known correctness issues

| Issue | Consequence | Fix |
| --- | --- | --- |
| A guessed result can replace a missing official one | Profit mixes official and estimated outcomes. More likely after Ctrl-C or a cut-off, which can miss the last results | P-03, open |
| Pending purchases do not count toward `max_shares` | The holding limit can be exceeded | P-04, open |
| Recorded depth can be bought repeatedly | Paper fills can look too good | P-05, open |
| Resting simulated orders are dropped during data gaps and crossed books | Real orders could still fill at bad prices, so maker results can look too good. Check `dropped_orders` and `crossed_books` | P-05, open |
| Stopping the VM or losing the terminal leaves a cut-off recording | Needs `--allow-incomplete` to replay | P-11, open |
| `research/sweep.py` hides replay errors and cannot pass `--allow-incomplete` | A rejected recording fails without a reason | P-08, open |

## What has been checked, and how far

- **Settlement value:** Kalshi's final KXBTC15M value matched the mean of 60
  whole-second BRTI values in `[close − 60 s, close)`: 7 of 7 markets,
  then 32 more plus one live market. Quantitative Research has not
  reproduced those 32, and exact rounding and tie rules are unconfirmed.
- **Whether Kalshi prices lag BRTI: unknown.** The only pilot had no usable
  two-sided quotes in its final minute (0 of 58 pairs), and its recordings were
  deleted.
- **Old backtests:** results in RESEARCH.md predate the current input checks. Rerun the
  baseline before comparing new numbers with them.
- **Not tested:** the stricter input checks on real recordings, or Ctrl-C during
  live streaming. How often real books cross is unknown.

## Unresolved dependencies

| Need | Blocks | Owner |
| --- | --- | --- |
| Retention plan for recordings | New BRTI and book collection | Platform and Quantitative Research |
| BRTI recorder compression | Longer captures | Platform |
| Quote-age rule: the diagnostic drops quotes over 1 s old, even in a quiet book | A fair lag study | Quantitative Research |
| Recordings s1–s3 are not in the repository | Reanalysis; confirm they still exist | User |

QR-001 (which index samples enter settlement) is open on `codex/qr-001`.

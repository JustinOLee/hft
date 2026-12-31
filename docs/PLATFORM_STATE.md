# Platform state

**As of 2026-12-31**, for the revision containing this file. Owner: Platform
Engineering Manager.

Update this page when a pull request merges, a correctness issue is found or fixed,
or the milestone changes. Replace old entries; Git keeps the history. If the date
above is old, check the code before trusting this page.

This page says where things stand. The [backlog](PLATFORM_BACKLOG.md) defines the
work, and [ARCHITECTURE.md](ARCHITECTURE.md) explains the code.

## Current milestone

**Trustworthy replay:** the same recording gives the same result, with gaps and
assumptions visible. Input checks, separate result types, and the paper ledger are
in place. Replay accounts for consumed depth, order arrivals, maker queue
scenarios and named fees. See the [PR #10 review](tickets/PR-10-review.md)
for the timing and quantity regressions covered.
[Next sprint](PLATFORM_SPRINT.md) targets measured gap exposure, verifiable
retained inputs and structured sweep results. KL-01 recommends shelving the tested taker rule under its fee assumption.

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
| Stopping a recording with Ctrl-C | Works | 15-minute live recording on 2026-12-30, plus tests |
| Finishing a recording when the VM stops or the terminal closes | Works offline | Tests send real signals to fake feeds; not tried on a real VM stop |
| Replaying a cut-off recording | Works with `--allow-incomplete` | [Recovery rules](tickets/P-06-integrity.md#prefix-recovery) |
| BRTI and Kalshi book recorder | Works; live five-minute captures on 2026-12-30 passed every check. The dead-connection failure itself is tested offline only | [Method and results](../experiments/kalshi-binary-feed/BRTI.md) |
| Offline demo | Works | [README](../README.md) |
| Live paper trading | Not built | P-10 |
| Kalshi settlement index (BRTI) | Readable with `hft get` | [E-01a results](../experiments/kalshi-binary-feed/E-01a-results.md): 7 of 7 settlements matched to the cent |
| Discovery research packets | Works offline | `discovery/scripts/test-packet.sh` |
| Automated checks on GitHub (CI) | Works; runs on every pull request | [First run](https://github.com/JustinOLee/hft/actions/runs/52695741258), 2026-12-30 |

On 2026-12-30, 184 Rust tests and 57 Python tests passed locally on ARM64 Linux.
The offline suites use synthetic data. GitHub checks x86-64 on each pull request.

## Known correctness issues

| Issue | Consequence | Fix |
| --- | --- | --- |
| Resting simulated orders are dropped during data gaps and crossed books | Real orders could still fill at bad prices, so maker results can look too good. Check `dropped_orders` and `crossed_books` | [P-05d](tickets/P-05d-gap-exposure.md) measures discarded exposure |
| The Kalshi fee (0.07) was never verified | After-fee Kalshi results, KL-01 included, depend on it | P-03, open |

## What has been checked, and how far

- **Settlement value:** Kalshi's final KXBTC15M value matched the mean of 60
  whole-second BRTI values in `[close − 60 s, close)`: 7 of 7 markets,
  then 32 more plus one live market. Quant independently checked 423
  further matches in KL-01. Exact rounding and tie rules remain unconfirmed.
- **KL-01 index lag.** The held-out markout for the tested 250 ms minimum
  delay was −0.82 cents per contract after the assumed fee. The gross
  result was inconclusive. Quant reproduced the test output. The observed
  correlation peak cannot establish an executable lead. See the
  [reviewed evidence and limitations](../experiments/kalshi-index-lag/RESULTS.md).
- **Old backtests:** results in RESEARCH.md predate the current input checks,
  official-only profit, and early payouts. Rerun the baseline before comparing new numbers with them.
- **Real recordings:** strict replay accepted all 360,000 events of a 15-minute
  recording. Its only crossed book was our error, not the market's: the lab applied
  updates older than the book it held. With [P-01b](tickets/P-01b-pm-sequence.md) no
  book crosses and no update is missing. One short session.

## Unresolved dependencies

| Need | Blocks | Owner |
| --- | --- | --- |
| No verified independent restore of normalized KL-01 inputs | Recovery after loss. Future captures also need a retention plan | Platform P-06b/c, Quant and storage owner |
| Core comparison accepts matching prefixes | Exact replay certification | Platform P-07c |
| No explicit Quant modules in CI | Automatic Quant coverage | Platform P-07d after #9 |
| No total lab WebSocket upgrade deadline | Bounded recorder startup | Platform P-11d |
| Recordings s1–s3 are not in the repository | Reanalysis; confirm they still exist | User |

[QR-001b](../quant/tickets/QR-001b.md) is independently reviewed on
[PR #9](https://github.com/JustinOLee/hft/pull/9), pending integration at
planning time. It covers a replacement historical sample. Rounding and tie
rules and the original eight hours remain unresolved.

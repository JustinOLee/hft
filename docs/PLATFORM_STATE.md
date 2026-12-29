# Platform state

**As of 2026-12-29.** `main` at `cbdd38e`; PR #2 at `22384f8`.
Owner: Platform Engineering Manager. Update this page when a pull request merges,
a correctness issue is found or fixed, or the milestone changes. Replace old
entries; Git keeps the history. If the commits above are far behind, check the
code before trusting this page.

This page says where things stand. The [backlog](PLATFORM_BACKLOG.md) defines the
work, and [ARCHITECTURE.md](ARCHITECTURE.md) explains the code.

## Current milestone

**Trustworthy replay:** the same recording gives the same result, with gaps and
assumptions visible. The next step is to finish and merge
[PR #2](https://github.com/JustinOLee/hft/pull/2).

No trading strategy has shown an edge after fees. That is a valid result, not a
defect to fix ([research journal](RESEARCH.md)).

## What works on `main`

| Capability | Status | Evidence |
| --- | --- | --- |
| Kalshi connection, books, gap recovery | Works | Unit tests; live runs in November 2026 |
| Deterministic core replay | Works | `scripts/check_replay.sh` (**live**, opt-in) compared live and replay output |
| Place and cancel one order | Works | One 1-cent order in prod, 2026-11-21 |
| Market making, positions, risk limits | Not built | L-01, L-02 |
| Lab recording: Coinbase, Kraken, Polymarket | Works, with gaps | Short reconnect gap at each five-minute boundary |
| Lab backtest, export, sweeps | Works, with the issues below | Unit tests; not proof of realistic fills |
| Live paper trading | Not built | P-10 |
| Kalshi settlement index (BRTI) | Readable with `hft get` | [E-01a results](../experiments/kalshi-binary-feed/E-01a-results.md): 7 of 7 settlements matched to the cent |
| Discovery research packets | Works offline | `discovery/scripts/test-packet.sh` |
| Automated checks on GitHub (CI) | Not built | P-07 |

On 2026-12-29, `cargo test --locked` passed 39 tests on ARM64 Linux at `cbdd38e`,
and both offline discovery checks passed.

## Awaiting review: PR #2

Branch `codex/platform-next`: 53 Rust and 7 Python tests passed at `22384f8`.
**Reviewed 2026-12-29: two fixes needed before merging.**

It adds the BRTI recorder and analysis, stricter freshness and book checks (P-01),
input validation (P-02), stream sequencing and `lab audit` (P-06), and an offline
demo with a root README (P-07a).

| Must fix | Effect |
| --- | --- |
| A recording stopped with Ctrl-C cannot be replayed | `main` reads up to the cutoff; the PR rejects the file |
| One crossed book (best bid at or above best ask) aborts the backtest | A single brief glitch would lose the whole run |

Fixes were started but are unfinished, uncommitted, and do not build together.
They are only in local worktrees for `codex/pr2-stop`, `codex/pr2-prefix`,
`codex/pr2-books`, and `codex/platform-next`. Ask the manager before starting
either fix again.

**When PR #2 merges:** update this page, and in ARCHITECTURE.md the module map,
event order, event fields, and commands.

## Known correctness issues on `main`

| Issue | Consequence | Fix |
| --- | --- | --- |
| Lab books survive a disconnect | Decisions and fills can use an outdated book | PR #2 (P-01) |
| Lab settings are not range-checked | For example, `eval_ms: 0` crashes | PR #2 (P-02) |
| A cut-off recording looks complete | Results may silently cover less time | PR #2 (P-06) |
| A guessed result can replace a missing official one | Profit mixes official and estimated outcomes | P-03, open |
| Pending purchases do not count toward `max_shares` | The holding limit can be exceeded | P-04, open |
| Recorded depth can be bought repeatedly | Paper fills can look too good | P-05, open |

PR #2 also drops resting simulated orders during data gaps. Real orders could
still fill at bad prices, so check its dropped-order count before trusting maker
results.

## What has been checked, and how far

- **Settlement value:** Kalshi's final KXBTC15M value matched the mean of 60
  whole-second BRTI values in `[close − 60 s, close)`: 7 of 7 markets on `main`.
  PR #2 reports 32 more plus one live market. Quantitative Research has not
  reproduced those 32, and exact rounding and tie rules are unconfirmed.
- **Whether Kalshi prices lag BRTI: unknown.** The only pilot had no usable
  two-sided quotes in its final minute (0 of 58 pairs), and its recordings were
  deleted.
- **Old backtests:** results in RESEARCH.md predate the PR #2 checks. Rerun the
  baseline before comparing new numbers with them.
- **Not tested:** PR #2's stricter checks on real recordings.

## Unresolved dependencies

| Need | Blocks | Owner |
| --- | --- | --- |
| Finish the two PR #2 fixes | Merge, and most later platform work | Platform |
| Retention plan for recordings | New BRTI and book collection | Platform and Quantitative Research |
| BRTI recorder compression | Longer captures | Platform |
| Quote-age rule: the diagnostic drops quotes over 1 s old, even in a quiet book | A fair lag study | Quantitative Research |
| Recordings s1–s3 are not in the repository | Reanalysis; confirm they still exist | User |

QR-001 (which index samples enter settlement) is open on `codex/qr-001`.

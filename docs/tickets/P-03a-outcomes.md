# P-03a — Official, estimated and unknown results are never mixed

Manager and specialist: Platform Engineering Manager; simulation accounting specialist.
Status: done 2026-12-30. Dependencies integrated: P-01, P-02, P-06 (`main` at `1f47f97`).
Branch: `claude/p03a-outcomes`, integrating into `claude/sprint-results`.
Owned files: `src/lab/{sim,paper,mod,audit}.rs`, `research/sweep.py`,
`tests/{lab_demo,recovery,outcomes}.rs`, and a new `research/test_sweep.py`.
Read-only: everything else. Offline only: no network, credentials, or recordings.
Report documentation changes in the handoff.

## Objective

`Window::result` uses the official Polymarket result, or silently falls back to an
estimate from Coinbase prices. `Sim::finish` settles both kinds, and the headline
`pnl $` and Brier scores combine them. Shares with no result at all count as a total
loss, because `pnl $` is final cash minus starting cash. Stopping a recording with
Ctrl-C often misses the last official result, so this affects ordinary sessions.

A reader must be able to see what the *official* results alone support.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Rules to preserve", "Module map / Lab".
2. Decision 005 (settlement assumptions). Decision 003 for how exclusions are reported.
3. `sim.rs`: `Window::result`, `Window::proxy`, the `resolution` arm of
   `update_parsed`, `finish`, `Report`. `paper.rs`: `settle`, `open_windows`.
4. `mod.rs` `backtest`, `audit.rs` `run`, and `research/sweep.py` `main`, which reads
   table columns by position.
5. Nearest tests: `sim.rs` `buys_cheap_up_and_settles`; `tests/lab_demo.rs`.

## Definitions

A *known market* has a `market` event. Each known market has exactly one status:

| Status | When |
| --- | --- |
| official | At least one `resolution` event, and all of them agree |
| conflicting | Two `resolution` events disagree. Never pick one |
| estimated | No `resolution`, but `Window::proxy` gives an answer |
| unknown | None of the above |

A `resolution` for a market with no `market` event is counted as unmatched and
otherwise ignored. Events may arrive in either order: classify at the end of the run.

Money, per simulator:

- `pnl $`: payout minus full cost, fees included, over **official** markets only.
- `est_pnl`: the same over estimated markets.
- `open_cost`: what was paid, fees included, for shares in conflicting or unknown
  markets. It is not a profit or a loss.

This identity must hold for every run, within 1e-9:
`final cash = budget + pnl + est_pnl − open_cost`, where final cash includes payouts
from official and estimated markets.

Brier scores and `forecasts` use official markets only.

## Constraints

- Keep the first nine table columns in their current order and meaning, except that
  `pnl $`, `traded`, both Brier scores and `forecasts` become official-only.
  `fills` and `fees $` still cover all trades. `windows` is every market with an
  official or estimated result. Add new values after them as `name=value`.
- Settlement stays at the end of the run. Settling as results arrive is P-04a.
- Do not change decisions, fills, fees, export columns, or the recording format.
- `first_window`/`last_window` limits decide which markets are traded and scored
  today. Preserve that behaviour.
- Results must not depend on map order, and replaying twice must give identical output.

## Acceptance criteria

| ID | Given / when | Observable expected result | Check |
| --- | --- | --- | --- |
| AC1 | `lab/demo` | Unchanged: `pnl` +4.88, one official market, `est_pnl` 0, `open_cost` 0 | `tests/lab_demo.rs` |
| AC2 | The same session without its `resolution` event | Status follows the proxy. No money or forecast appears in the official figures. Values worked out by hand in a comment | Command-line test |
| AC3 | Shares held with neither a result nor an estimate | Unknown; full cost in `open_cost`; `pnl` 0, not a loss | Test |
| AC4 | Two agreeing resolutions, then two that disagree | Agreeing: identical to one. Disagreeing: conflicting, counted, not settled | Test |
| AC5 | A run containing one market of each status | Every count correct and the cash identity holds, against hand-computed values | Test |
| AC6 | A resolution before its `market` event, and one with no `market` event | First is official; second is counted as unmatched and scores nothing | Test |
| AC7 | `lab audit` | Counts for all four statuses, unmatched resolutions, `est_pnl` and `open_cost`. Existing fields keep their names | Command-line test |
| AC8 | A run with only estimated or unknown results | Brier scores print as `-`, never 0.0000, which would look perfect | Test |
| AC9 | `sweep.py` on the new table | Reads official `pnl` and shows `est_pnl` separately, handles `-` | `research/test_sweep.py`, with the binary faked |
| AC10 | `sweep.py` when the backtest fails | Prints the backtest's own error and exits nonzero. A new `--allow-incomplete` option is passed through | Same |

AC2, AC3 and AC4 should each fail on `1f47f97`; say how you confirmed that.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p 'test_*.py'`,
`git diff --check`. Return one focused commit, a pass/fail line for each AC, any
decision you made that this ticket does not settle, and docs that are now wrong.

Excluded: contract and fee version records (P-03b), pending exposure and early
settlement (P-04a), fill realism (P-05).

## Outcome, 2026-12-30

Specialist commit `4f5bc1a`. All criteria pass. On a real 15-minute recording, official plus estimated minus open
cost equals the old single figure for each strategy tried. AC2's premise was wrong: the
demo without its result is *unknown*, because it has no closing price, so that test adds
one. `sweep.py` does not show `open_cost`.

# KL-01b — Measure how the market responds to the index

Manager and specialist: Platform Engineering Manager; market microstructure specialist.
Status: done 2026-12-30, see [KL-01](KL-01-index-lag.md#outcome-2026-12-30). Branch: `claude/kl01b-analysis`, integrating into `claude/sprint-lag`.
Owned files: `research/kl01_lag.py`, `research/test_kl01_lag.py`. Read-only: the rest.
Offline only. **Use synthetic data only.** Do not open the real download: the manager runs
the finished code on it, so that results cannot shape the method.

## Objective

Implement `KL-01-index-lag.md` exactly: "Definitions", "Measurements", confidence
intervals, and the placebo. That page is the specification. Report anything ambiguous
and the choice you made.

## Input

The files described under "Output" in `KL-01a-fetch.md`.

`python3 research/kl01_lag.py DIR --half train|test [--shift-ms N]` prints a readable
report and writes the same numbers as JSON to a path given with `--json`.

## Constraints

- No look-ahead: a value used for a decision at `t` must have a label ≤ `t`, and an entry
  must come from a trade at or after `t + d`. Only scoring may look later.
- Money and probabilities may be floats here. Times are integers (µs and ms).
- Standard library only. Python 3.12, 2 cores, 3 GB free. The full run is 432 markets with
  about 8,000 trades each and 144 hours of index values: it should take a few minutes.
- Deterministic: same input, same output.
- `--half test` prints a warning that this half should be examined once.

## Acceptance criteria

Use synthetic markets where BRTI is a random walk and the trade price follows `q`.

| ID | Synthetic market | Expected |
| --- | --- | --- |
| AC1 | Price follows `q` exactly 1.0 s late, no spread | M1 finds the delay within 100 ms; M2 shows profit before fees at `d` = 0.25 s and about none at 2 s |
| AC2 | Price follows `q` instantly, 1 cent spread | M2 shows a loss of about the half-spread plus fee at every delay |
| AC3 | Price moves 0.5 s *before* `q` | M1 shows the lead; M2 shows no profit |
| AC4 | Price unrelated to `q` | No event response; interval contains minus the costs |
| AC5 | AC1 with a 7 s shift | The profit disappears |
| AC6 | `q` | Matches hand-worked values before the window, inside it, and at the last second; matches a seeded Monte Carlo simulation within its error |
| AC7 | Changing any index value or trade after a decision | Cannot change that event, its direction or its entry |
| AC8 | Bootstrap | Resamples whole days; on simulated data with a day effect, its interval is wider than one treating events as independent |
| AC9 | Missing index values, no trades, no entry within 1 s, a market with no events | Counted and reported, never silently dropped |

For AC1 and AC2, work out the expected size independently of the code under test.

## Handoff

Tests, `git diff --check`, run time on a synthetic data set of full size, one commit, a
pass/fail line for each AC, choices you made, and docs that are now wrong.

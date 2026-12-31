# KL-01c — Apply Quant review to PR #6

Platform Engineering manages [this assignment](../TICKETS.md). Code base
`50eee975dabb9ffa1aa2833f987a54b244ae03be` on `claude/sprint-lag`.
The registry is on `codex/ticket-workflow`. Paths below refer to the PR base.
Quant reviewed that revision and independently reproduced the frozen test hash.
No implementation from the interrupted PR #2 worktrees applies.

## Scope and inputs

- **A, Claude Code** on `claude/kl01-review`. Own only `research/kl01_lag.py`
  and `research/test_kl01_lag.py`. Return the diff for Codex to verify and commit.
- **B, Codex** on `codex/kl01-review`. Review A, reconcile the results,
  ticket outcome, research journal, platform state, backlog and PR summary.
  Quant reviews interpretation. Update the existing PR and leave it open.
- Read AGENTS.md, the decision rule and clarifications in
  `docs/tickets/KL-01-index-lag.md` at `e1ec935`, Architecture sections
  on units and invariants, and decision 005. Trace `summarize_buys`,
  `decide`, `analyse` and the report legend. Test inputs are synthetic.
- Offline only. Preserve the original plan, thresholds, samples, event
  selection, fee calculation, bootstrap, JSON fields and raw files. No
  fetching, venue traffic, parameter tuning or publication of private data.

## Acceptance checks

| ID | Expected behavior | Evidence |
| --- | --- | --- |
| AC1 | In cents, a valid primary upper bound below 0.5 wins any overlap. [0.1, 0.4] must reject even with positive settlement and balanced bounds. Exactly 0.5 does not trigger rejection. | Direct boundary tests against `decide`. |
| AC2 | A promising result requires positive lower bounds for both net and side-balanced markouts and nonnegative settlement mean. Zero or missing balanced evidence cannot qualify. Keep missing primary evidence explicit. | Cover positive case, both zero boundaries, negative and zero settlement, insufficient inputs. Fix any contradictory legend or docstring without renaming output fields. |
| AC3 | The frozen held-out primary result is unchanged. | Codex checks original JSON and corrected decision. Run the Python suite and diff checks. |
| AC4 | Distinguish gross +0.296 [−0.349, +0.783] from net −0.815 [−1.448, −0.309] after an assumed 1.112 cent fee. Gross is inconclusive. | Reconcile the report with the retained 18-day test JSON. |
| AC5 | Explain conditional print selection, minimum delay, lag correlation, placebo reselection and unverified live-book timing. Avoid executable or causal claims. | Check all PR summaries and preserve the original plan with a dated correction. |
| AC6 | Account for 423 observed and nine absent markets, sampling limits and QR-001 replication without asserting exact venue rules. | Record Quant's independent checks, missing boundaries, unresolved rounding and tie behavior. |

## Review and handoff

From the PR checkout run `python3 -B -m unittest discover -s research -p 'test_*.py'`
and `git diff --check`. Codex checks the failing overlap case on the base,
the corrected branch and the preserved test output against the SHA-256 in
`experiments/kalshi-index-lag/RESULTS.md`. The retained data are private.
If absent, report the blocked comparison and use synthetic tests only.
Return commit IDs, evidence by AC, limits and outstanding review items.

## Handoff, 2026-12-30

Implementation `d948f41` and interpretation `1665a03` are on PR #6.
Codex reviewed the Python diff and compared the outputs on ARM64 Linux
with Python 3.12.3. No Rust files changed.

- AC1–AC2 passed. The old code returned a conflict for [0.1, 0.4] and
  accepted a negative balanced lower bound. Five new tests cover those
  cases, the exact cutoff and missing evidence. All 56 tests passed.
  Codex also checked 144 combinations of interval, balance and settlement.
  With a valid primary interval below the cutoff, rejection takes precedence
  even if settlement is absent. Otherwise missing settlement prevents a decision.
- AC3 passed. A repeat of the held-out calculation in memory matched
  `test.json` byte for byte, SHA-256
  `ad4108bffc0f3ee80786efec2660c8b924adb5aeed063ca3d81ef3866dc9e8c7`.
- AC4–AC6 addressed in the PR report, summaries and ticket corrections.
  Gross evidence remains inconclusive. The separate live-book claim and
  venue fee assumption remain unverified. QR-001 remains open.
- Quant re-reviewed `1665a03`, reproduced the five decision tests, checked
  the retained output hash and reported no remaining blockers. Platform
  clarified the near-close fallback in the report. [PR #6](https://github.com/JustinOLee/hft/pull/6)
  merged into main at `249a996`. The reported fee and live-book limitations remain.

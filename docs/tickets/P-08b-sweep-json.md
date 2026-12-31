# P-08b — Make every sweep account for every requested result

**Approved** in the [sprint plan](../SPRINT_VISION.md). The PM reviews and merges.

**Built 2026-12-31.** On the retained recording the PM matched all 82 table rows to the raw JSON, and 104 corrupted results were all refused.

P1 · Python CLI, Sonnet · Branch `claude/p08b-sweep-json` · After P-08a.

**Prior art:** none needed. This replaces our own text parsing.

The retained session has no planned end, so `sweep.py` needs `--hours` for it, and its test half has no official result.
Prove this ticket on synthetic sessions.

**Market counts are not per half.** `windows`, `official`, `estimated`, `conflicting`, `unknown`, `unmatched` and the book-update counts cover the
whole recording in both halves. Don't show them as train or test counts. The field list is at the top of `src/lab/results.rs`.

## Problem and scope

Read AGENTS.md, decisions 002 and 004, `research/sweep.py` session_span,
grids, label and main, `research/test_sweep.py`, P-08a contract and
`tests/backtest_json.rs`. Today a missing train or test row can silently
remove a configuration from the comparison. A dashed score and zero carry
different meanings. Own only `research/sweep.py` and `research/test_sweep.py`.
Use the Python 3.12 standard library. No network, retained data, Rust edits,
new model selection rules, threshold tuning or changes to grids and splits.

Use the JSON mode in a single backtest invocation. Validate the envelope
and the entire result set before printing a comparison. Match by index
and verify name, range and queue against each generated config. Reject
inherited LAB_FIRST_WINDOW or LAB_LAST_WINDOW overrides that would silently
change the split. Fail clearly on unknown versions, truncated output,
wrong types including booleans as numbers, invalid counts, nonfinite
amounts or inconsistent cutoff. Ignore additive fields. No text fallback.
Preserve command errors and warnings. Use a temporary directory that is
removed even after failure. Only round at display time.

## Acceptance checks

| ID | Synthetic case | Expected result |
| --- | --- | --- |
| 1 | Approved v1 example plus mocked train and test records with different money and scores | Preserve separate official P&L, estimate, open cost, fills and traded count. Null shows a dash. A score of zero stays numeric. |
| 2 | Maker grid, source grid and combined grid | 48 maker settings, each with train and test, front/back pairs labeled. Validate every expected result, including all-zero rows. No sorting by test performance. |
| 3 | Missing half, duplicate or unexpected index, mismatched name, range or queue, unsupported version, corrupt JSON, invalid amount | Nonzero, useful reason and no partial ranking. Reject stale table-only binary output with a rebuild hint. |
| 4 | Legacy warnings, recovered session, child process error | Preserve stderr. Recovery remains explicit and visibly labeled with the exact cutoff. A failing child cannot produce a successful table. |
| 5 | Real CLI smoke in a temporary synthetic three-window session, plus mocked failures | Exercise the built release binary outside CI mocks, compare selected rows to the raw JSON by hand and confirm cleanup. CI unit tests remain independent of release builds. |

Run `python3 -B -m unittest discover -s research -p 'test_sweep.py'`.
For the smoke run, build `cargo build --release --locked --offline`.
Use a temporary directory containing a session start at 900 s with
20 planned minutes (full windows 1200, 1500 and 1800), plus synthetic feed logs
based on `lab/demo`. Use distinct token pairs and shift successive windows
by 300 seconds, keeping each stream sorted. Check the session header
against `src/lab/merge.rs` and `source.rs`. Use a legacy header without
`feed_schema` for the legacy demo feeds. Expect train 1200 only and test
1500 through 1800. Run
`python3 -B research/sweep.py "$fixture" --grid maker`. Zero trades are valid.
Return the fixture recipe, raw sample, old silent omission, corrected
diagnostic and evidence for each AC. Full run storage, holdout policy
and per-market reporting remain separate P-08 work.

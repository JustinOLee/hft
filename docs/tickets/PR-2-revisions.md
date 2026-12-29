# PR #2 — Offline review corrections

Platform manager owns integration on `codex/platform-next`. Reviewed base
`22384f8`. All three worktrees start at the commit adding this ticket.
Read AGENTS.md, [P-01](P-01-validity.md), [P-06](P-06-integrity.md) and the
affected functions at the assigned revision. Preserve valid legacy logs and
the existing deterministic event order. No network tests, credentials, live
recording, execution, pilot reconstruction or BRTI changes. Review the real
diff and add synthetic offline regressions. No edits to shared docs by workers.

## A — Graceful interrupt, recorder specialist, codex/pr2-stop

Own src/lab/feeds.rs, src/eventlog.rs, Cargo.toml/lock and signal handling.
Trace record, keep_running, final_resolutions and finish_lab.
1. Ctrl-C during lab recording requests cooperative shutdown of all workers,
   including retry delays and resolution polling. Never do I/O in the handler.
2. Finalize each nonempty source with its sequenced end and valid gzip trailer,
   join workers and propagate failures. Preserve normal deadlines. Avoid
   altering other commands or pretending an empty recording has market data.
3. Exercise real interrupt in an isolated process with synthetic data and no
   network. Verify strict readback. Document any blocking system call limits.

## B — Prefix recovery, replay specialist, codex/pr2-prefix

Own src/lab/{source,merge,mod,audit}.rs and tests/recovery.rs. Trace Source::read,
MergedReader, CLI option parsing, audit and export.
1. Default strict. Explicit --allow-incomplete for lab backtest, export and
   audit accepts only complete valid lines from a cut-off source, including
   legacy mid-deflate gzip, missing gzip trailer, partial final JSONL and
   missing feed_end. Preserve originals. Empty prefixes, interior corruption,
   CRC errors, sequence gaps or time regression still fail.
2. Mark actual recovery conspicuously incomplete, in backtest report and
   stderr, export stderr without changing CSV columns, and audit integrity
   and per-source reason and bounds. Avoid carrying an interrupted source
   into later decisions on other feeds. Intact inputs retain their status.
3. Regress strict vs opt-in with actual truncated gzip bytes, plain tails,
   corruption, and multi-source replay. Keep option out of live commands.

## C — Crossed books, simulation specialist, codex/pr2-books

Own src/lab/{sim,pmbook,validate}.rs. Trace on_polymarket, validate::poly,
eligibility, pending and resting fills, report and Exclusions.
1. On best bid >= best ask after a complete change batch or snapshot,
   invalidate only that outcome book and count each incident once. Continue
   processing other books. Expose count in backtest and serialized exclusions.
2. Ignore deltas until a valid snapshot. No eligible decision or fill using
   the invalid state, including resting or pending orders surviving a gap.
   Preserve unaffected markets and ordinary pre-event arrival semantics.
3. Test equality, inversion, recovery, transient within-batch crosses,
   unaffected books/orders and unchanged rejection of malformed payloads.

## Review

Each specialist returns a focused commit, tests per criterion, limitations
and unresolved risks. Run cargo test --locked --offline and git diff --check.
Manager updates guidance, verifies combined CLI and regression behavior,
and pushes the reviewed branch for re-review. No merge into main.

## Outcome, 2026-12-29

Codex drafts were finished on `claude/pr2-stop` (`3456f1e`), `claude/pr2-prefix`
(`3f44a60`) and `claude/pr2-books` (`4232ea1`), then combined on `claude/pr2-fixes`.
These replace the `codex/pr2-*` branch names above.

| Stage | Result | Evidence |
| --- | --- | --- |
| A | Pass offline. Ctrl-C finalizes all feeds; a second one force-quits | Real interrupt sent to a child process with fake feeds, `lab::feeds` tests |
| B | Pass. `--allow-incomplete` for backtest, export and audit | `tests/recovery.rs`, truncation at every byte offset in `lab::source` |
| C | Pass. Crossed books excluded and counted | `lab::sim` tests |

Combined: 71 Rust and 7 Python tests passed. The manager's original failing cases
(both kinds of cut-off recording, and one crossed book) no longer lose the run.

Decisions made during the work:

- A crossed book drops simulated orders on both outcomes of that market, because
  every fill needs both books. Each crossed snapshot counts separately.
- A failed log write or a crashed worker stops the whole recording. Network errors
  still retry.
- One cut-off feed stops all feeds, and later official results are not applied.

Not verified: live streaming under interrupt, and any real recording.
SIGTERM and terminal hangup are unhandled and belong to P-11.

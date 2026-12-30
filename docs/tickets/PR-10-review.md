# PR #10 review corrections

Platform Engineering owns integration and independent review of [these stages](../TICKETS.md).
The reviewed code is `26b26ff` on `claude/sprint-fills`. All workers start at
the ticket commit directly on that revision, in separate worktrees. Read AGENTS.md,
the linked original ticket, Architecture (event lifecycle, rules and units), and
decisions 001 and 003. Keep the original acceptance checks. Use synthetic inputs
and offline tests only. No live commands, credentials, changes to recordings,
new dependencies, delegation, pushes or merges. Return focused diffs for the
manager to verify and commit, with test results, assumptions and residual risks.

## A. P-05b event ties, Opus on claude/pr10-ties

[Arrivals](P-05b-arrivals.md), AC2, AC5 and AC10. Own the replay event stream in
`src/lab/merge.rs`, arrival handling in `src/lab/sim.rs` if needed and
`tests/arrivals.rs`. Coordinate changes to any other file first. Keep queue
accounting separate. Cover backtest (including multi-config), audit and export
with one consistent rule. Keep the generic merge and recorded order deterministic.

- A taker sent at 1200.0 is due at 1200.1. A Polymarket ws_close at 1200.1
  must drop it even with one or more PONGs or a timer at that timestamp before
  the close. Today a PONG turns zero fills into ten shares and +$4.88.
  Cover both same-stream and cross-stream ties and feed errors.
- All relevant boundaries at the timestamp must beat the tied arrival. Preserve
  earlier arrivals, unrelated feeds, and the pre-event book for normal ties.
  Preserve the order of same-stream snapshots, trades and disconnects so a
  pre-disconnect snapshot cannot accidentally restore a lost book. Keep zero
  latency, evaluation cadence, EOF and cut-off handling correct. Buffer only
  what is needed at a tie. Explain any ordering decision.
- Exercise the real CLI and existing recovery and arrival tests.

## B. P-05c maker quantities, Sonnet on claude/pr10-quantity

[Queue scenarios](P-05c-queue-bounds.md). Own maker quantity handling in
`src/lab/sim.rs` (resting order, trades, crosses, fill and related unit tests)
and `src/lab/paper.rs`, plus `tests/queue.rs`. Leave replay ordering alone.
Use integer hundredths consistently for maker execution and residual quantities.
Only remove from orders what was actually filled, subject to the established
cash exhaustion rule. Avoid epsilon adjustments to persisted order sizes.
Do not relax cash, share, queue or depth limits. Preserve trade vs offer semantics.

- Ten shares bid at 40 cents with 50 ahead, then sales of 50.29 and 10,
  must fill 0.29 and 9.71, earning $6.00 on an Up win. Today it books 9.99
  total. An equivalent crossing offer followed by a sale should agree.
- Add real CLI regression coverage including a fractional partial fill,
  front and back, no phantom remainder or double counting. Keep ledger,
  randomized tests and depth sharing green.

## C. P-03b audit warning, Sonnet on claude/pr10-audit

[Assumptions](P-03b-assumptions.md), AC6 and AC7. Own `src/lab/audit.rs`
and `tests/assumptions.rs`. Reuse the existing lab warning for audit.
A market with fees_enabled false under default fees currently reports
fee_mismatch=1 without warning. Emit one fee warning on stderr per mismatched
audit, even with multiple records. Keep stdout valid JSON, mismatch counts and
rates unchanged. No warning for agreement or absent evidence. Test via CLI.

## Integration

Codex reviews A, B and C independently, checks regression failures on the
reviewed code, then integrates sequentially on `codex/pr10-review`.
Verify the combined offline Rust suite, replay cases, sweep tests and diff.
Update documentation and PR #10. Leave main unchanged pending user approval.

### Integration review follow-up

The first A draft inserted an internal event named `boundary_ahead` and
reserved that name in recordings. Preserve the ability to read unknown event
kinds and keep the generic merge output identical to its input records.
Opus may also edit the replay loops and imports in `src/lab/mod.rs` and
`src/lab/audit.rs` to share timestamp handling. C has finished and owns
only the warning and its tests. Avoid sorting or changing the recording.
Check an unknown event named `boundary_ahead` stays inert.

The user has authorized merging #10 after review and approval. The manager
will verify the combined build and CI before merging.

# P-08a — Give a sweep one versioned backtest result

**Claude handoff approval — BLOCKED**

Platform must integrate P-05d, review the exclusion fields with Quant
and supply the exact integrated revision before releasing the JSON contract.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P1 · BLOCKED by [P-05d](P-05d-gap-exposure.md) until Platform accepts the
new exclusion fields and publishes an integrated SHA. Rust reporting
specialist, Sonnet. Proposed `claude/p08a-backtest-json`, target main.
Reference `9d0052c` includes P-03b, P-05c and P-06. Codex Platform owns
[assignment](../TICKETS.md) and reviews with the Python consumer contract
in [P-08b](P-08b-sweep-json.md). Use the [handoff](../PLATFORM_SPRINT.md#worker-handoff).

## Problem and ownership

`research/sweep.py` extracts positional columns and named fragments from
a human table. It sees +4.88 where the synthetic run earned 4.875.
Preserve the text default and offer an opt-in, full-precision summary.
Own `src/lab/mod.rs`, new `src/lab/results.rs` and
`tests/backtest_json.rs`. Read AGENTS.md, decisions 001, 003 and 004,
`sim.rs` Report, row and finish, `mod.rs` resolved and backtest,
`audit.rs` assumptions, `merge.rs` replay and cutoff, `tests/assumptions.rs`
and `tests/recovery.rs`. No edits to simulation, CLI modes outside backtest,
audit manifest, Python, raw data or shared docs. No network or private inputs.

## Interface frozen for the consumer

`hft lab backtest --json [--allow-incomplete] DIR CONFIG...` emits one
JSON object and newline after successful replay. Use the existing single
parse pass. In JSON mode reject `-v` and duplicate flags, and suppress
config-driven verbose output before replay. Send diagnostics, legacy,
front-queue and fee warnings to stderr. Refuse invalid input and propagate
write and flush failures. A failed run is unusable even if bytes were emitted.

- Root fields are `schema_version` (integer 1), `integrity` (same
  sequenced, legacy_unverified or incomplete classification as audit),
  `replay_cutoff_ns` (integer only for incomplete, otherwise null) and
  `results` (one element per argument in order). Use local integer ns.
- Each element has zero-based `config_index`, resolved `name`,
  `first_window` and `last_window` (Unix seconds after overrides),
  `maker_queue`, `fees_label`, `fee_mismatch`, `exclusions` including
  P-05d, and the following fields named as in Report:
  `pnl`, `est_pnl`, `open_cost`, `conflict_paid`, `fees`, `fills`,
  `start_cash`, `end_cash`, `traded_windows`, `windows`, `official`,
  `estimated`, `conflicting`, `unknown`, `unmatched`, `unsettled`,
  `late_orders`, `trimmed_shares`, `depth_blocked`, `forecasts`,
  `brier_model` and `brier_market`. Money in USD, sizes in shares except
  explicitly labeled hundredths. Keep finite numeric values at serialization
  precision. Both scores are null exactly when forecasts is zero.
- Same names are allowed. Index identifies the argument. Preserve current
  count semantics and document whether each population is scoped to the
  configured range. Keep full provenance hashing in audit. No run store,
  execution trace, model change or new dependency.

## Acceptance checks

| ID | Case | Observable result |
| --- | --- | --- |
| 1 | lab/demo with its config | One fill, fee 0.125, official pnl 4.875 within 1e-9, no live drop, legacy label. Existing text still shows +4.88. |
| 2 | Two configs with the same name, distinct windows or queue settings | Two indexed results in argument order, matching separate runs. Check LAB_FIRST_WINDOW and LAB_LAST_WINDOW. |
| 3 | No forecasts, no fills, estimated outcome, unknown holding and conflict fixtures | Preserve zeros, null scores and separate money. Check end_cash = start_cash + pnl + est_pnl − open_cost + conflict_paid. |
| 4 | Sequenced and truncated fixtures from recovery tests | Default rejects corruption. Explicit recoverable tail matches audit cutoff and label. No partial success document on malformed input. |
| 5 | Config verbose true, warning cases, explicit -v, bad flags, broken sink | JSON alone on stdout for valid commands. Invalid combinations and write failures exit nonzero. |
| 6 | Two identical runs and a mixed sweep | Identical JSON, complete results, no new parse pass per config, fee mismatch and dropped exposure agree with audit. |

Run `cargo test --locked --offline --test backtest_json --test recovery --test assumptions`
and the shared checks. Return one synthetic JSON example, field dictionary,
command errors and before/after text comparison. Platform checks schema v1
and supplies P-08b with the exact integrated code and approved example.

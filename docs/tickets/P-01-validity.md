# P-01 — Replay eligibility

Platform Engineering, 2026-12-29. Branch `codex/p01-validity` from `f12ca6c`.
Scope and acceptance in the [backlog](../PLATFORM_BACKLOG.md#p-01--per-source-freshness-and-book-validity-m).

- Expire spot at the configured event-time age. Both inputs to a mean
  must be fresh even for reference and volatility samples. Pongs show
  connection activity only. Quiet books remain usable while connected.
- Require both outcome snapshots. Ignore and count earlier deltas. Clear
  all subscribed books on Polymarket disconnect, rollover or reconnect.
  New feed errors carry the source connection ID. Older errors with ID
  zero conservatively invalidate all inputs until refreshed.
- At each event invalidate broken inputs before simulated arrivals, discard
  pending and resting orders across gaps, and count skipped evaluations by
  first reason (missing spot, stale spot, missing book). This exclusion
  models uncertainty about execution. It cannot establish real cancellation.
  Exact scheduling between sparse events remains P-05.
- Offline ARM64 regression run with `cargo test --locked --offline` passed
  43 tests. Synthetic cases include a disconnect at arrival, one snapshot,
  pre-snapshot delta, fresh recovery, stale mean, pongs, maker and taker
  gaps. Use `cargo test --locked --offline lab::sim` for focused replay.
  Input schema unchanged. Malformed payload validation belongs to P-02.

## Crossed outcome books

A best bid equal to or higher than the best ask after a complete snapshot
or change batch increments `crossed_books` and clears that outcome's book.
Deltas cannot restore it. Skip decisions and drop outstanding simulated
orders in the affected window until both outcomes have valid snapshots.
A temporary cross resolved within the same change batch is harmless.
Malformed prices, sizes, and other schema errors still abort replay.

Check `dropped_orders` before interpreting maker results. A real order may
remain exposed and fill adversely during a gap. Replay cannot observe that
counterfactual. Rerun comparison strategies on the same recording, revision
and validity rules before comparing against historical results.

# P-05d — Measure resting bids lost during data gaps

**Claude handoff approval — PENDING APPROVAL**

The user has requested planning only. The user decides whether to hand
the measurement of lost maker exposure to Claude. First wave, independent of storage and core replay.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P0 · READY · Rust simulation specialist, Sonnet · Proposed `claude/p05d-gap-exposure`.
Platform Engineering manages the [registry](../TICKETS.md) and reviews the diff.
Quant independently checks interpretation before research use. Target main,
code baseline `9d0052c` with P-01, P-04a, P-05a–c and the PR #10 corrections.
Use the [sprint handoff](../PLATFORM_SPRINT.md#worker-handoff) and assigned isolated checkout.

## Problem and scope

A taker in flight and a partly filled bid already resting on the exchange both
increment `dropped_orders`. Only the second has known resting exposure. Ten
shares at 40 cents with 0.29 filled leave 9.71 shares potentially exposed when
the feed disappears. Removing the order from replay says nothing about the
exchange canceling it.

Own `src/lab/sim.rs`, `tests/gap_exposure.rs` and, only if necessary,
the audit serialization of exclusions in `src/lab/audit.rs`. Read AGENTS.md,
[Architecture](../ARCHITECTURE.md) on event order and units, decisions 001
and 003, [P-05c](P-05c-queue-bounds.md) and [PR #10](PR-10-review.md).
Trace `expire`, `discard_orders`, `boundary_ahead`, `invalidate`,
`exclude_if_crossed` and `Report::row`. Reuse patterns from
`tests/queue.rs`, `tests/arrivals.rs` and `tests/ledger.rs`.

## Contract

- At each existing counted drop classify the order exactly once as
  `taker_pending`, `maker_pending` or `maker_live`. Use the state just
  before removal, including a live bid whose cancellation is still pending.
  An arriving post lost at a tied boundary has never been live. A fully
  filled bid has no exposure. Keep current precedence for drops versus late
  orders, close, cancellation and end of data.
- Add `exclusions.order_drops` to audit JSON. Include all three order
  counts above and `maker_live_hundredths` (sum of remaining integer
  hundredths across dropped live bids). Include zeros. Checked addition,
  no silent overflow. Sum of the three counts equals existing `dropped_orders`.
  Add `dropped_live_bids=N dropped_live_shares=S.SS` to text before
  `maker_queue=`. Preserve existing keys and the final queue token.
- Totals across removals measure how much exposure the simulator has
  discarded. They are neither simultaneous inventory nor a loss estimate.
  No new fills, order lifecycle changes, pricing assumptions, score changes,
  synthetic wire events, changes to sweep code or venue access.

## Acceptance checks

| ID | Synthetic case | Required evidence |
| --- | --- | --- |
| 1 | One live Up bid only, 10 at 0.40, recorded best bid 0.39, sale of 0.29, then close of the connection | One live drop, 971 hundredths, text 9.71. Only 0.29 filled. Check both queue settings by clearing the known queue first. |
| 2 | One pending taker and one post due at a disconnect, with and without a preceding tied PONG | Counts 1, 1, 0 and zero live size. Use a scripted strategy in unit tests if needed. Repeat with a feed error and reversed file order. |
| 3 | One live bid pending cancel, disconnect 1 ns before cancel versus 1 ns after | First loses its remaining size once. Second loses none. A sale already completing the bid adds no drop. |
| 4 | Stale required spot, crossed book, repeated close, reset and later valid snapshots | Cover each loss independently. A repeated boundary adds nothing. An unrelated feed or market leaves eligible bids intact. A locked book tests invalidation separately from valid crossing offers. |
| 5 | Quiet close, normal cancel, post-only rejection, unarrived taker at EOF | Preserve existing late and drop counters. No invented exposure. Seeded sequences reconcile the three counts after each step and preserve ledger identities. |
| 6 | Two backtests plus audit on each fixture, and the legacy demo | Identical new counters across runs. Existing fills, fees, cash, P&L, exclusions and queue labels unchanged. Demo has a pending taker drop and no live drop. |

## Verification and return

Run `cargo test --locked --offline --test gap_exposure --test queue --test arrivals --test ledger`,
`cargo test --locked --offline --bin hft lab::sim` and the shared checks.
Show the missing breakdown on the base and supply the hand-computed cases,
JSON example and limitations. Platform freezes these fields after combined
verification, unlocking P-08a. Flag any existing counter inconsistency before
changing its meaning.

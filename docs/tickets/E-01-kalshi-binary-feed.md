# E-01: Offline Kalshi JSON/SBE experiment

Created: 2026-12-04. Status: ready for scoping; no workers assigned yet.
Owner/integrator: platform engineering manager in the coordinating chat.
Priority: next platform investigation. Size: M, staged below.

## Question and source

Does decoding the supported binary order-book messages reduce local processing
cost while preserving book correctness and deterministic replay?

Discovery supplied a user-attributed tweet praising Kalshi's binary WebSocket
format and claiming an unexplained $1,000 benefit. Author, original URL, date,
surrounding discussion, and economic mechanism are unknown. The handoff identifies
https://docs.kalshi.com/websockets/binary-data as primary protocol documentation;
its XML schema has not yet been archived or validated by the platform team.
Treat that page as a source to inspect, not a pinned specification already in hand.
The tweet is not evidence of performance or authorization to execute source code.

Original local handoff: `discovery/handoffs/kalshi-binary-feed/brief.md`, with
adjacent source/provenance files. Before dispatch, preserve a reviewed immutable
source snapshot in the experiment artifacts without overwriting discovery work.

## Baseline and scope

Starting implementation reviewed at `cfd7ded`. Recheck branch/status at dispatch;
record the exact base commit in every assignment. Existing core fixed-point
books, JSON state machine, and tests are the baseline. The 38 tests last passed
on 2026-12-03; rerun at the implementation baseline.

Support a documented subset: public snapshots/deltas, both outcome sides, and
the control/sequence behavior needed to interpret them. Keep the existing JSON
path usable. Reuse book logic through the smallest practical typed update boundary;
do not generalize the whole platform or connect this to the Polymarket lab.

Proposed artifact location: `experiments/kalshi-binary-feed/` for protocol
provenance, fixture descriptions, commands, and results. Pick code placement after
schema review; document any dependency or codec-generator choice and pin versions.

Excluded: live orders, economic-return tests, all-channel support, network-arrival
claims, queue rewrites, UI, live collection, and production feed migration.

## Stages and acceptance criteria

### E-01a — Protocol and fixture contract

- Fetch and pin official schema and relevant JSON definitions, retrieval date,
  version and content hashes. Inspect redistribution terms before vendoring.
  If redistribution is unsuitable, pin retrieval instructions and verify hashes.
- Decide generated codec versus narrow decoder from actual schema/tool support.
- Define common events, subscription sequence behavior, equal-order rules, and
  expected book invalidation/resynchronization on bad relevant input.
- Specify synthetic fixtures with independently calculated expected states:
  snapshots, additions/removals, negative deltas, both sides, control messages,
  gaps, truncated input, unknown templates/versions, and recovery snapshots.
- Record expected behavior where existing JSON handling is insufficient; do not
  silently call matching bugs equivalence. Scope any baseline fix separately.

Exit: reviewed protocol notes and fixture expectations. Unknown protocol behavior
is explicitly unresolved, not guessed. This gate precedes decoder implementation.

### E-01b — Decoding and state equivalence

- Implement the narrow adapter with checked bounds and explicit errors.
- Preserve original fixture bytes and provenance; synthetic encodings are not
  observed exchange messages. Do not use one encoder/decoder pair as the sole oracle.
- Compare full fixed-point book states and validity after every logical event,
  not only final best prices. Compare recovery actions where modeled.
- Replay identical streams repeatedly and run the existing JSON tests.

Exit: fixture parity, malformed-input/recovery checks, and baseline tests pass.
Document any intentional JSON behavior corrections. No live feed is enabled.

### E-01c — Performance and recommendation

- Benchmark decode-only and decode-plus-book-update separately on equivalent
  logical events and outputs; keep file I/O and printing outside those timings.
- Use release builds, consumed outputs, warm-up and repeated measurements.
  Record hardware, OS/compiler/build flags, input distribution/counts/sizes,
  timing method, and raw results. Run competing benchmarks sequentially on an
  otherwise quiet host; concurrent agents must not compile or benchmark then.
- Distinguish per-batch from per-message latency; report tails only if the
  sampling method supports them. Report allocation counts only if instrumented.
- If a proposed path converts SBE back into JSON, include that conversion cost.
- Provide runnable commands and a readable integrate/defer/reject recommendation
  with maintenance costs and remaining measurement gaps. No speedup threshold
  or system-wide benefit is assumed in advance.

Exit: another developer can reproduce the method and correctness checks. A slower
or inconclusive result is a valid outcome; offline results cannot establish
network latency or profitability. Production adoption is a separate ticket.

## Agent assignments and integration procedure

1. Coordinator prepares a committed platform baseline, preserves unrelated dirty
   files, and records source snapshots. Workers get explicit commit/path ownership.
2. Start with a protocol/fixture investigator and an independent baseline reviewer.
   The reviewer checks current JSON behavior and benchmark pitfalls; no competing
   edits to `sm.rs`. Coordinator resolves the event/fixture contract at E-01a.
3. Assign decoder/equivalence implementation to one worker worktree. A second
   worker may build the harness after the interface is fixed, with disjoint file
   ownership. Any shared interface changes go through the coordinator.
4. A reviewer checks correctness and methodology independently of the implementer.
   Coordinator integrates sequentially and reruns tests on the combined branch.
5. Reserve a quiet benchmark window after implementation. Record results and close
   the ticket with commit IDs, review findings, artifacts, and follow-up decision.

Use short-lived `codex/e01-*` branches/worktrees. Do not create one independent
architecture per worker. Commits and PRs describe limitations as well as results.
User delegation permits routine agent/worktree/Git coordination; the bounded
experiment scope still excludes funded trading and unrelated platform changes.

## Follow-up gate

If evidence supports integration, separately scope lossless binary logging,
protocol negotiation checks, mixed JSON/binary event replay, version metadata,
live read-only capture, and end-to-end bottleneck measurement. Binary frames
currently log only their length in `reactor.rs`, so current logs cannot support
that follow-up without changes. A decoder microbenchmark alone is insufficient
evidence to replace the production path.

## Decision log

- 2026-12-04: user delegated platform engineering management and requested this
  lead be folded into the backlog. E-01 scheduled ahead of general reliability
  implementation because its offline correctness/cost question is independent
  of paper-trading infrastructure. Broader backlog retained, not canceled.
- Next: start E-01a, record base commit and assigned workers, and publish the
  reviewed protocol/fixture contract before implementation.

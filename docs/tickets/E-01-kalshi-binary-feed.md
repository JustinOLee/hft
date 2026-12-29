# E-01: Kalshi binary feed: settlement-index data first, decode cost second

Created: 2026-12-04. Revised: 2026-12-04 after code review (see "Reframing").
Status: E-01a historical check complete, live pilot analyzed, price response unresolved. E-01b–d deferred.
Owner/integrator: platform engineering manager in the coordinating chat.
Priority: next platform investigation. Size: M, staged below.

## Reframing (2026-12-04 review)

The original question (is SBE cheaper to decode than JSON?) is unlikely to
matter at our scale: JSON parsing costs microseconds, our thread hand-off is
file-backed on macOS, and network delays are milliseconds. The ticket itself
excluded any network or economic conclusion.

A search summary of Kalshi's binary-data page (2026-12-04) reports something
more consequential: an **external-feeds** endpoint
(`/trade-api/v2/external-feeds`) with channels `cfbenchmarks_value`,
`cfbenchmarks_value_5hz` and `pyth_value`. CF Benchmarks publishes BRTI, the
index that settles KXBTC15M. Our research uses Coinbase as a proxy for it,
matching Kalshi's official result 97.0% of the time (RESEARCH.md, K1). A live
feed of the settlement index itself would change what our models can know.
A plausible reading of the tweet's "free $1000" is this data access, not
faster parsing; that is our inference, not the author's statement.

**Initial evidence, superseded by the E-01a results.** The docs page could not be fetched directly (connection reset
from this machine on 2026-12-04), so every external-feed fact above comes from
a search engine's summary. Verifying it is stage E-01a.

## Question and source

Primary: does Kalshi provide a live CF Benchmarks (BRTI) value feed we can
read, in which encodings, at what rate and delay, and how closely does it
track KXBTC15M's published `floor_strike` / `expiration_value`?

Secondary (the original question): does decoding the supported binary
order-book messages reduce local processing cost while preserving book
correctness and deterministic replay?

Discovery supplied a user-attributed tweet praising Kalshi's binary WebSocket
format and claiming an unexplained $1,000 benefit. Author, original URL, date,
surrounding discussion, and economic mechanism are unknown. The handoff identifies
https://docs.kalshi.com/websockets/binary-data as primary protocol documentation;
its XML schema has not yet been archived or validated by the platform team.
Treat that page as a source to inspect, not a pinned specification already in hand.
The tweet is not evidence of performance or authorization to execute source code.

Handoff retained at baseline `979ed88`: `discovery/handoffs/kalshi-binary-feed/brief.md`, with
adjacent source/provenance files. Its original code context is `cfd7ded`.

## Original decoder baseline and scope (E-01b–d only)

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

### E-01a — Verify the settlement-index feed (new; do first)

- Read the primary docs (binary-data page, external-feeds channel docs,
  changelog). Record: endpoint, channels, which index each carries, fields,
  update rate, any stated delay, auth/access rules, JSON vs SBE availability.
- Read-only connection with the existing API key: capture a short session of
  the feed. No orders. Store raw frames losslessly (today `reactor.rs` logs
  only binary frame lengths, so this needs a lossless binary log first, or
  a JSON variant of the feed if one exists).
- Compare the captured values with KXBTC15M `floor_strike` (60 s average
  before open) for the markets that open during the capture.
- Exit: a short note answering the primary question, with the evidence.
  "Not available to us" or "JSON-only and trivial" are valid outcomes and
  may make the remaining stages unnecessary.

Original stages follow, renamed E-01b–E-01d; they now run only if E-01a
shows the binary path is needed (e.g. the index is SBE-only) or the user
still wants the decode-cost experiment for its own sake.

### E-01b — Protocol and fixture contract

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

### E-01c — Decoding and state equivalence

- Implement the narrow adapter with checked bounds and explicit errors.
- Preserve original fixture bytes and provenance; synthetic encodings are not
  observed exchange messages. Do not use one encoder/decoder pair as the sole oracle.
- Compare full fixed-point book states and validity after every logical event,
  not only final best prices. Compare recovery actions where modeled.
- Replay identical streams repeatedly and run the existing JSON tests.

Exit: fixture parity, malformed-input/recovery checks, and baseline tests pass.
Document any intentional JSON behavior corrections. No live feed is enabled.

### E-01d — Performance and recommendation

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
   edits to `sm.rs`. Coordinator resolves the event/fixture contract at E-01b.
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
- 2026-12-04 review: reframed. New E-01a verifies the CF Benchmarks /
  settlement-index feed first; the decode-cost work became E-01b–E-01d and is
  conditional on E-01a's result.
- 2026-12-04: **E-01a answered** (docs + signed REST; live WebSocket capture
  still pending). Kalshi serves BRTI live and historically as JSON; the
  history reproduces KXBTC15M settlement values to the cent (7/7). E-01b–d are
  not needed for this data. Results: `experiments/kalshi-binary-feed/E-01a-results.md`.
- Live pilot on `codex/platform-next` from `979ed88`, owned by platform.
  [Recorder and analysis](../../experiments/kalshi-binary-feed/BRTI.md) at
  `8e6bc12`. Capture the JSON feed alongside one KXBTC15M order book, validate
  sequences, separate clock domains and compare the running average with
  settlement. Excludes order routing, binary work and profitability claims.

- [Pilot results](../../experiments/kalshi-binary-feed/BRTI.md#pilot-results-for-the-2026-12-23-1915-utc-close)
  support using same-time BRTI observations and testing the trailing average.
  No two-sided final-minute observations qualified. Retain compressed raw books
  for the next multi-close study. E-01b–d remain deferred.
- 2026-12-29, E-01a offline correction from `4c1f8c2` on
  `codex/e01-projection`. QR-001 identified the omitted opening sample.
  [Corrected diagnostic and limits](../../experiments/kalshi-binary-feed/BRTI.md#offline-correction-after-qr-001-review).
  Run `python3 -B -m unittest discover -s research -p test_brti.py` (7 passed).
  Additional check against Quant's Stage A reference at `d67ee8d` on Python
  3.12.3 ARM64 matched all 58 cutoffs for synthetic cents
  `10500 + (13*i*i) % 457`, i=0..59, synchronized whole-second receipts.
  Recorder review found separate read-only subscriptions and explicit end
  markers. Startup can outlast the duration, raw books are uncompressed and
  successful capture alone cannot certify final-minute coverage. Defer new
  collection pending retention planning and a separate assignment. Recovery
  closed by QR-001 after pilot deletion. No live access or venue-rule change.

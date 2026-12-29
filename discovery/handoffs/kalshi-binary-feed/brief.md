# Idea brief: Measure the value of Kalshi's binary market-data feed

Proposed next action: investigate

Current disposition (2026-12-04): platform E-01a reframed this lead around access
to the settlement index. The original decoder proposal below is preserved as
history; it is optional, not the prerequisite for obtaining that data. See section
8 for findings, evidence limits, and follow-ups.

## 1. Idea and purpose

Determine whether SBE decoding can improve our Rust platform's local processing
cost while preserving order-book correctness and deterministic replay. This is
a systems-learning and infrastructure experiment. Profit is not an acceptance
criterion, and no strategy edge has been established.

Platform handoff: review and scope a bounded offline comparison before deciding
whether to integrate a live binary feed. Architecture and scheduling belong to
the platform team. This brief does not supersede its correctness backlog.

## 2. Source material

- [User-supplied tweet text](source.txt) and [provenance](provenance.md).
- [Kalshi binary WebSocket documentation](https://docs.kalshi.com/websockets/binary-data), checked 2026-12-04.

The original tweet and replies are unavailable. The official documentation
supports the feature's existence, not the author's economic claim.

## 3. What the source actually says

The tweet praises the format and claims an easy $1,000 benefit, without specifying
a mechanism, measurement, strategy, capital requirement, or evidence of returns.

The official page documents SBE as an optional alternative to default JSON,
negotiated with `kalshi.predictions.sbe.v1`. It links an XML schema for codecs.
Data arrives in binary frames while commands and responses still use JSON.
Order-book snapshots and deltas are supported. Prices use 10,000 units per dollar
and quantities 100 units per contract. Clients must track subscription sequences
including sequenced JSON responses, and resynchronize affected books after gaps
or decoding failures. See the linked documentation for the complete protocol.

## 4. Our interpretation

Possible benefits include lower parsing cost, fewer allocations, and less backlog
during bursts. These are hypotheses, not measured advantages in our application.
The tweet could mean saved engineering effort, an advantage to an existing bot,
or an undisclosed opportunity; we cannot choose among these from the source.

Faster local decoding does not establish earlier exchange publication, earlier
network arrival, or profitable execution. Our proposed benchmark is a useful
engineering adaptation of the lead, not a reconstruction of the author's trade.

## 5. Connection to our project

Inspected at `cfd7ded`:

- [reactor.rs](../../../src/reactor.rs), `drive_ws`: text payloads are logged,
  but binary frames are recorded only as their byte length. Those records cannot
  reproduce the binary message. Merely enabling the protocol would be insufficient.
- [event.rs](../../../src/event.rs), `Event::parse`: `ws_in` becomes a text event;
  `ws_in_binary` falls through to `Other`, with no SBE decoding path.
- [sm.rs](../../../src/sm.rs): book messages are interpreted from JSON. Existing
  gap/resynchronization logic and tests provide useful behavior to preserve.
- [fixed.rs](../../../src/fixed.rs): the core already uses the documented price
  and quantity scales. That helps mapping but does not prove full field parity.
- [queue.rs](../../../src/queue.rs) and [tail.rs](../../../src/tail.rs): the
  file-backed event transport may dominate latency. Measure rather than assume.

Keep scope on the Kalshi core, separate from Polymarket lab changes. Check the
latest platform branch and [platform backlog](../../../docs/PLATFORM_BACKLOG.md)
before choosing implementation boundaries. No current API compatibility test was run.

## 6. Smallest useful next step

Proposed first platform ticket: **offline JSON/SBE order-book equivalence and
decode-cost experiment**.

1. Inspect and pin the official schema and relevant JSON definitions, recording
   retrieval date, version, and content hash. Choose a narrowly documented subset
   covering public snapshots and deltas, including both outcome sides.
2. Build equivalent JSON and SBE fixture streams with explicit provenance.
   Synthetic fixtures are acceptable initially but must not be described as
   observed exchange traffic. Use independently checked expected values to avoid
   an encoder and decoder agreeing on the same mistake.
3. Decode both into equivalent book updates and compare book state after every
   event. Include sequence/control-message behavior and malformed inputs.
4. Benchmark decode-only and decode-plus-book-update work separately, using the
   same logical events and equivalent outputs. Report repeated release-build
   measurements with hardware, compiler, fixture sizes, and run instructions.
5. Return evidence and a recommendation: integrate, defer until another bottleneck
   is addressed, or reject the change for now.

Deliverables: fixture/schema provenance, correctness checks, reproducible benchmark
commands, results with limitations, and a scoped follow-up recommendation.

Excluded from this first ticket: live orders, strategy changes, profit claims,
all-channel support, queue rewrites, and production migration. Live read-only
capture and end-to-end timing are potential follow-ups, not prerequisites for
the offline experiment. No account credentials are needed for the offline run.

## 7. How we would assess it

Correctness comes first:

- Equivalent streams yield identical fixed-point book state at each step and
  repeatable replay results, not merely the same final best bid/ask.
- Cover snapshots, additions/removals, negative deltas, both sides, truncated
  payloads, unsupported schema/template handling, and sequence gaps. An invalid
  relevant update must not silently leave a book marked trustworthy.
- Preserve existing JSON behavior. Existing relevant tests continue to pass.

Measurement:

- Report throughput and per-message or per-batch timing with the measurement
  method stated. Include typical and tail behavior only where sample size and
  timer resolution support it. Document warm-up, repetitions, and input mix.
- Keep logging/console output outside decode microbenchmarks. Ensure outputs
  are consumed so optimized builds cannot discard the work. Report allocations
  if measured; do not infer them solely from elapsed time.
- Do not compare JSON parsing plus book updates against SBE field reads alone.
- If local end-to-end replay is added, measure recording/transport/decoding/state
  costs separately. Conversion back into JSON must be included if that is the
  proposed integration path.

A slower result or a negligible system-level benefit is a valid completed
experiment. No speedup threshold is invented in advance; adoption should depend
on measured bottlenecks and maintenance cost. Offline results cannot establish
network latency, actual arrival ordering, or economic returns. A future dual-feed
capture must account for different connection delivery and subscription IDs;
wall-clock arrival differences alone do not isolate serialization cost.

## 8. Open questions and decisions

2026-12-04 platform acceptance (reported by the user): accepted as E-01, the next
platform investigation. Planning committed as `1697177`. Stages are schema and
fixture scoping, narrow decoding/correctness validation, then equivalent-work
benchmarking and an integrate/defer/reject recommendation. Implementation had
not started at that update. Platform owns assignments, architecture, review,
and integration; discovery has no blocking deliverable. Findings remain pending.

2026-12-04: user requested this discovery-to-platform handoff. No platform code
was changed and no live collection or trading was performed. The proposed next
action is investigation; the platform should incorporate this into its priorities.

Decisions for platform pickup:

- Generated codec versus a narrow decoder, after inspecting schema/tool support.
- Boundary for equivalent events without forcing a general state-machine rewrite.
- Exact fixture mix and benchmark instrumentation.
- For later live integration: lossless binary logging, schema/version metadata,
  mixed control/data handling, negotiated-protocol validation, and recovery.
- Whether measured parsing cost warrants this work ahead of reliability tasks.

Unknown: original tweet context, claimed profit mechanism, observed SBE performance,
current live endpoint compatibility, and whether real message distributions resemble
our initial fixtures. Record resulting ticket/branch, reviewer findings, benchmark
artifact paths, and the integrate/defer decision here when available.

### E-01a outcome received, 2026-12-04

Platform results committed in `979ed88`:
[E-01a results](../../../experiments/kalshi-binary-feed/E-01a-results.md).
Discovery read that report and the user's handoff; it did not independently rerun
requests or reproduce the calculations.

The report establishes a more useful direction than our initial decoding focus:
Kalshi documents JSON access to BRTI live data and exposes historical index values.
Platform reports exact cent-level agreement between a whole-second history average
and expiration values on seven markets. This is a small historical check, not
proof of universal timestamp semantics or a profitable signal. Live relay delay,
live payload behavior, and agreement over more markets remain unverified.

Disposition: defer binary decoding as a research prerequisite; retain it as an
optional systems-learning experiment. Platform proposes read-only book/index
capture and BRTI-based reruns of K1–K6. Those are platform proposals, not completed
work or new execution authorization from this record. The s3 analysis also needs
rerunning after the per-feed freshness fix; previous results may change.

Discovery lesson: our first interpretation narrowed too quickly to serialization
performance. Future investigation should ask whether linked documentation exposes
new data or capabilities in addition to the feature highlighted by the post.
The tweet's dollar claim remains unverified and its intended mechanism unknown.

Follow-up return expected: capture/data provenance, timestamp semantics, wider
settlement checks, results with costs and data-quality limits, and a scoped next
recommendation. Packet preparation remains independent of this work.

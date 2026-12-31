# Platform capabilities and development backlog

> **2026-12-31:** the [current sprint plan](SPRINT_VISION.md) changes priorities here and replaces earlier approval labels.

**Claude handoff approval — PENDING APPROVAL**

The user owns the next-sprint handoff decision. See the
[sprint plan](PLATFORM_SPRINT.md) for the four ready and four blocked
stages. No new assignment, start or merge is authorized.

Baseline main `9d0052c`, 2026-12-31. Platform Engineering owns prioritization,
review and integration. See the [sprint plan](PLATFORM_SPRINT.md) for the
dispatch order, the [registry](TICKETS.md) for assignment status and
[Platform state](PLATFORM_STATE.md) for operational evidence. PLAN.md
remains the original learning sequence.

**Sprint assessment.** #10 delivered six of six planned Platform stages.
#6 closed the KL-01 analysis review. The next priority is to measure
discarded maker exposure and check retained research inputs, then produce
machine-readable backtest summaries. Research v1 remains open.

## Recommended destination

Build a reproducible market-research and paper-execution platform. Given a
bounded question, it should ingest or replay data, expose only information
available at decision time, run a strategy or measurement, and produce an
inspectable result with explicit assumptions and data-quality limits.

Keep Rust for the existing event-processing core and Python for research.
Use files and the CLI first. No new service, database, orchestration framework,
dynamic plugin system, or general rewrite is needed to reach the first milestone.
These are recommendations, not additional dependencies introduced by this task.

"Fully functional" has two separate release gates:

- **Research platform v1:** a fresh checkout can run an offline example, record
  supported feeds, validate the recording, run a new strategy or measurement,
  inspect results, and run the same decision logic in live paper mode. Each
  result identifies code/config/data versions and limitations. No credentials
  are required for the offline demo, and no order-sending path exists in paper mode.
- **Optional live execution:** authenticated trading additionally needs portfolio
  accounting, risk controls, reconciliation, bounded networking, and operational
  failure tests. Completing research v1 does not establish readiness for this.

Versatility means adding an experiment without editing the recorder, accounting,
or report engine. It does not mean supporting every asset class or venue upfront.

## What exists today

| Area | Implemented capability | Important boundary |
| --- | --- | --- |
| Kalshi client | Signed REST requests, WebSocket subscriptions, TLS, nonblocking `mio` reactor, reconnect/backoff, idle REST recycling | Current external API compatibility was not checked in this review |
| Core state | Connection state, fixed-point books, sequence-gap resync, order status including pending/unknown, place/cancel exercise | Fill messages are printed; this is not complete portfolio accounting |
| Event recording/replay | JSON events, logged outgoing actions, file-backed event interfaces, deterministic state transitions, action comparison | Replay action comparison permits a logged prefix; not a strict proof all actions were dispatched |
| Lab recording | Coinbase and Kraken spot tickers, Polymarket BTC five-minute market discovery/books, outcome polling, gzip logs, connection watchdog | Fixed market family; rollover reconnects cause gaps; liveness is not price freshness |
| Lab replay | Stable merge of per-feed logs; multiple configurations share a parse pass | Strict time and sequence checks, opt-in recovery for cut-off tails, legacy completeness unverified |
| Models and decisions | Point/average probability models, EWMA volatility, selectable spot source, `none`, `always_up`, fair-value taker/maker | Binary BTC assumptions embedded in simulator and strategy view |
| Paper execution | Event-time arrivals, consumed depth, front/back queues, integer maker quantities, reserved cash and early settlement | Buy-only intents, simplified priority, floating-point money |
| Evaluation | P&L/fee/fill summary, Brier scores, per-evaluation CSV, Python history analysis and train/test sweeps | Named lab fee schedules and audit evidence exist. Sweeps read checked JSON results; there is no complete run artifact |
| Tests | 184 Rust and 57 Python tests passed on #10 plus Discovery checks | Research discovery omits Quant modules. Offline tests cannot establish venue behavior |

Primary code: [entry points](../src/main.rs), [core state](../src/sm.rs),
[reactor](../src/reactor.rs), [lab CLI](../src/lab/mod.rs),
[feeds](../src/lab/feeds.rs), [simulation](../src/lab/sim.rs),
[paper account](../src/lab/paper.rs), [strategies](../src/lab/strategy.rs).

## Unfinished threads in the earlier plans

| Earlier thread | Actual state / disposition |
| --- | --- |
| PLAN 4–7: actions, place/cancel, reactor | Implemented in code despite missing completion marks; do not rebuild from the checklist |
| PLAN 8–9: timing and queues | Log-derived latency tooling and queue abstraction exist. Kernel timestamps and a custom fast queue are not completed; defer pending measurements |
| PLAN 10–12: market making, decomposition, second venue | Lab has approximate maker simulation. Core still has only watch/place-cancel strategies; no shared tracker/strategy/executor or cross-venue hedge engine |
| PLAN 13: operational reliability | Some reconnect and state tests exist; long-running supervision, reconciliation, and risk limits remain |
| PLAN 14–15: simulator and signals | Lab and research scripts exist, but simulator realism and experiment reproducibility need strengthening |
| LAB stage 1: charts | No replay/experiment inspection UI exists |
| LAB stage 2: honest tests | Chronological splits and sweeps exist; frozen run artifacts, independent session validation, uncertainty, and protection against repeated holdout selection remain |
| LAB stage 3: settlement source/model | Proxy-based inference and models exist; contract-specific rules and reference provenance need verification. Fat tails are an optional experiment |
| LAB stage 4: lead-lag and imbalance | Exploratory Python analyses exist; they need session-boundary/gap controls and reproducible evaluation, not implementation from zero |
| LAB stage 5: maker execution | Approximate fills exist; queue uncertainty, inventory skew, adverse-selection measurement remain |
| LAB stage 6: Kalshi lab/live paper | Kalshi core capture and historical analysis exist; no normalized Kalshi lab adapter or online paper runner |
| LAB stage 7: live graduation | Optional, gated by the live-execution backlog below |

Documented fee formulas, settlement rules, availability statements, and research
results are historical claims to audit, not newly verified venue facts.

## Priority and sizing

Experiment readiness is question-specific. E-01 examines index timing and
settlement mechanics and it does not require the paper-trading P0 backlog. P0 items
remain prerequisites where a strategy experiment depends on their correctness.
Do not postpone every experiment until research platform v1 is complete.

P0 blocks confidence in research results. P1 completes a reusable research
workflow. P2 adds useful breadth and visibility. L items gate optional live
execution and move ahead of other work if live trading becomes the objective.

Sizes are relative, not calendar promises: S = contained change; M = several
modules with fixtures; L = integration milestone to break down after design.
Individual sections record progress. Dependencies indicate prerequisites for completion;
independent investigation and fixture preparation can start sooner.

## E-01 — Kalshi settlement-index feed

[Discovery brief](../discovery/handoffs/kalshi-binary-feed/brief.md) and
[platform ticket](tickets/E-01-kalshi-binary-feed.md). The [initial investigation](../experiments/kalshi-binary-feed/E-01a-results.md)
found JSON access to BRTI and reproduced seven settlements using history.
The live pilot matched 639/639 index ticks to history. Its final-minute book was one-sided, leaving price response unresolved.
No paper execution or binary codec is required. The original pilot recordings were deleted. Keep E-01b–d optional.

Next research questions include whether price responses persist across independent
markets and how K1–K6 change under BRTI. Verify the timing of each historical
input before using it for prediction. A settlement reconstruction may use
information that was unavailable to a trader. Reanalyze s3 only if retained inputs become available.
[Audit the prefix](tickets/P-06-integrity.md#prefix-recovery) if the recording
is cut off. Rerun historical baselines with the same eligibility rules.
BRTI captures are compressed and quote-age results are shown side by side
([E-01e](tickets/E-01e-brti-captures.md)). Captures fail if the connection goes silent
([E-01f](tickets/E-01f-brti-liveness.md)). Shelve the tested BRTI taker rule under the assumed fee ([KL-01](../experiments/kalshi-index-lag/RESULTS.md)).

## P0 — establish trustworthy inputs and results

### P-01 — Per-source freshness and book validity (M)

**Integrated** in #2. [P-01](tickets/P-01-validity.md) enforces per-source
spot age, both books and fresh snapshots after invalidation. A heartbeat
does not refresh a price. [P-01b](tickets/P-01b-pm-sequence.md) ignores outdated Polymarket
updates and detects skipped ones. A feed that simply stops sending remains a limit. See P-05d for exposure when a gap is known.

### P-02 — Validate configuration and fail observably (S)
**Integrated** in #2. [P-02](tickets/P-02-validation.md) validates timing,
ranges, market payloads and capture settings and propagates export failures.
Preserve the raw input and investigate unsupported message shapes before
changing the validation policy.

### P-03 — Explicit contract, fee, and outcome assumptions (M)
**Partial.** [P-03a](tickets/P-03a-outcomes.md) separates official,
estimated, conflicting and unknown results. [P-03b](tickets/P-03b-assumptions.md)
names fee schedules, checks the supported contract and compares recorded
evidence. #10 also added the audit warning. Missing evidence is visible.

Remaining work requires authoritative, period-specific rules, including
Kalshi rates, fee rounding and rebates, reference provenance and treatment
of corrections. Quant owns interpretation. Platform needs discriminating
fixtures before changing charged amounts. No collection is scheduled.

### P-04 — Correct paper ledger and pending exposure (M)
**Partial.** [P-04a](tickets/P-04a-ledger.md) reserves cash and pending
exposure, pays the first official result once and separates unsettled
cost and conflict payments. #10 corrected fractional maker fills.
Money and aggregate holdings still use floating point. Before replacing
them agree on precision, rounding and compatibility with P-03. Require
reconciliation of partial fills, fees, reserves and all settlement states
against an independent exact reference.

### P-05 — Honest simulated execution and scheduling (L)

**Partial.** [P-05a](tickets/P-05a-used-depth.md),
[P-05b](tickets/P-05b-arrivals.md) and [P-05c](tickets/P-05c-queue-bounds.md)
are integrated. [PR #10 review](tickets/PR-10-review.md) corrected both
the 0.29-share rounding case and arrival ties across streams.

**Next, READY** [P-05d](tickets/P-05d-gap-exposure.md). Reconcile dropped
orders by lifecycle and quantify remaining live size. This preserves the
current exclusion policy. Any model of fills during gaps or double counting
of complementary trades requires a separate study, with Quant review.

### P-06 — Session integrity, run manifests, and data quality (M)

**Partial.** [P-06](tickets/P-06-integrity.md) covers schema, ordering,
sequence and completion checks, opt-in truncated prefixes and file hashes.
Legacy completeness and per-market usable ranges remain unresolved.

**Next, READY** [P-06b](tickets/P-06b-retention.md) builds a synthetic
inventory and restore verifier for the KL-01 normalized export.
[The real drill](tickets/P-06c-restore-drill.md) needs the verifier, Quant
pins, a storage decision and a separately supplied restored copy.
Semantically usable windows still require separate checks after byte
verification. No backup is claimed.

## P1 — make the foundation reusable

### P-07 — Offline demonstration and repeatable development checks (M)
[P-07a demo](tickets/P-07a-demo.md) and [P-07b CI](tickets/P-07b-ci.md)
are integrated. **READY** [P-07c](tickets/P-07c-strict-actions.md)
adds exact core action comparison while retaining prefix compatibility.
[P-07d](tickets/P-07d-quant-ci.md) finds and runs every other Python test by itself.
Never substitute the live replay script for these
offline checks.

### P-08 — Structured experiment results and evaluation (M)

**Next.** [P-08a](tickets/P-08a-backtest-json.md) follows P-05d to freeze
one versioned JSON summary, then [P-08b](tickets/P-08b-sweep-json.md)
consumes it, rejecting missing or inconsistent comparisons. Existing
uncertainties in historical fees do not block reporting the assumptions.

Later, write a run directory containing manifest, decisions, fills/rejections,
per-market results, data exclusions, metrics, and a readable summary. Keep a
stable JSON/CSV contract and retain every attempted configuration.
Freeze tuning choices before fresh evaluation. Include zero-trade/zero-P&L windows;
estimate uncertainty by suitable market/day blocks rather than treating every
tick as an independent sample. Make baseline choice specific to the hypothesis.

For acceptance, reproduce the experiment from its manifest, record all
configurations and train/validation/test roles, and prevent silent reuse
of the final holdout. Sparse/no-result cases are explicit. Lead-lag analyses
exclude cross-market discontinuities and gaps instead of forward-filling forever.
Dependencies: P-03–P-06 for the complete run artifact.

### P-09 — Extract small extension interfaces (L)

Work: introduce a library boundary and a small normalized domain model for
instrument metadata, valid market observations, portfolio state, intents, and
execution reports. Keep raw venue payloads. Separate tracking, strategy/measurement,
risk checks, execution, and reporting; migrate one existing strategy incrementally.
Remove mandatory BTC probability/reference fields from generic decision eligibility.
Allow observation-only studies without invented orders or a forecasting model.

For acceptance, run the existing fair-value example and one model-free book
measurement through the same runner. Adding a strategy should require no
edits to feed, account or report code.
Explicit adapter capability checks reject unsupported order types. Golden replay
fixtures protect behavior during refactoring; no universal venue abstraction upfront.
Dependencies: P-04–P-08. Prototype interfaces with two actual use cases first.

### P-10 — Live paper mode using the same decision engine (L)

Work: feed validated live events into the replay-tested runner with a paper broker.
Define ordering across feeds, timer generation, late-event policy, bounded buffering,
and reconnect behavior. Persist the exact consumed sequence for offline replay;
do not assume an offline timestamp merge reproduces an online arrival sequence.

For acceptance, reproduce a captured paper session’s decisions and ledger
offline, including a forced feed interruption. No credentials or broker order client are reachable
from this mode. Health state, pending exposure, and run status are visible.
Dependencies: P-01–P-09 and P-11.

### P-11 — Process lifecycle and recorder supervision (M)
[P-11a](tickets/P-11a-shutdown-signals.md) covers clean lab recorder shutdown on SIGTERM and SIGHUP. P-11b [the core stops on failure, and connections have time limits](tickets/P-11b-core-exit.md)
done 2026-12-30. **READY** [P-11d](tickets/P-11d-lab-upgrade.md) covers the
lab WebSocket upgrade. Core signals, reactor deadlines (P-11c), established
socket writes, bounded queues and session health remain open.

Evidence: recorder errors retry but do not produce a full session health/completion result.

Work: propagate worker failure, bound queues and waits, implement cooperative
shutdown/flush/join, and report completion versus degraded/incomplete sessions.
Monitor usable market updates separately from socket heartbeats. Bound retained
windows/fills or stream them to result storage for long runs.

For acceptance, inject worker failure, disk failure, a stop request and
prolonged silence. Each case must stop or report degradation without a
hang. Finalize logs when possible. Demonstrate bounded memory and queue
size in a sustained synthetic run.
Dependencies: P-02, P-06; integrate before P-10 completion.

## P2 — extend and inspect

### P-12 — Kalshi adapter for the research runner (L)

Reuse the existing client/parser to normalize captured Kalshi markets into the
lab contract. Parameterize market duration and identifiers; verify settlement and
fee metadata rather than transplanting Polymarket defaults. Complete when the
same model-free study runs on both adapters with venue-specific fixtures and
explicit unsupported capabilities. Dependencies: P-03, P-09.

### P-13 — Replay inspector and experiment comparison (M)

Start with a local report/viewer for one run: step through events, inspect book
validity, signal inputs, pending orders, fills, fees, and explanations of rejected
decisions. Link visuals to event IDs and manifests. Complete when a user can
explain one missed fill and one stale-data exclusion without reading raw JSON.
UI technology remains a choice for this milestone. Dependencies: P-08.

### P-14 — Experiment starter and discovery handoff (S/M)

Provide two minimal examples: an observation-only question and a paper strategy.
For a selected discovery brief, record its link, explicit hypothesis or engineering
question, input requirements, baseline, acceptance criteria, and run manifest.
Complete when a new experiment can be added through documented interfaces and
linked back to the evolving brief. No crawler, automatic code execution, or
automatic promotion of appealing posts. Dependencies: P-08, P-09.

### P-15 — Targeted feed and simulation improvements (M per question)

Avoid rollover reconnect gaps, add additional reference feeds, model queue
position, add inventory-aware quoting, measure adverse selection, or investigate
fat tails only when a selected experiment requires them. Each gets its own
baseline, bounded fixture, and documented cost/benefit. Paired-market work must
verify payout equivalence and model partial/unpaired exposure; neighboring time
windows are not automatically equivalent contracts. Dependencies: relevant
P-03/P-05/P-08/P-09 capabilities. These are options, not a bulk implementation task.

## Optional live-execution gate

### L-01 — Portfolio reconciliation and recoverable orders (L)

Maintain fills/positions/balances and pending exposure; reconcile on startup,
reconnect, and unknown request outcome. Use durable unique client IDs and dedupe
exchange events; never blindly retry an ambiguous order. Done when fixture-driven
partial fills, out-of-order responses, disconnects, and process restarts converge
to authoritative account state without duplicate exposure. Dependencies: P-04,
P-06, P-09, P-11. Current printed fills/order statuses are insufficient.

### L-02 — Enforced limits and execution controls (M/L)

Put maximum order size, position/notional, pending exposure, request rate, stale
data eligibility, and stop/cancel policy between strategy and broker. Define
behavior when cancellation cannot be confirmed; a stop request cannot guarantee
an exchange canceled an order. Done when adversarial strategy intents cannot
bypass limits and every accept/reject is replayable. Dependencies: L-01, P-01.

### L-03 — Bounded and current network requests (M)

Sign requests at dispatch, not queue insertion; expire stale intents; enforce
rate limits and handshake/request deadlines. Handle retryable errors, overload,
and uncertain sends explicitly. Done when a long disconnect cannot dispatch
expired orders or old signatures, queues stay bounded, and stalled sockets
recover or fail visibly. Dependencies: P-11, L-01; reverify venue protocol first.

### L-04 — Reconciled operational trial (L)

Run offline fault injection and controlled paper/available test-environment
trials, then any separately authorized tiny live trial. Compare actual fills
and balances to predictions, preserve differences, and document restart/stop
procedures. Done when ledger/replay reconciliation and failure scenarios pass
and remaining simulator error is quantified. Dependencies: L-01–L-03, P-05,
P-08. This backlog does not itself initiate a funded trial.

## Execution order and release checkpoints

1. **Complete stages.** #2 and #5 integrated the earlier validation, demo,
   audit, outcome, ledger and shutdown stages. #6 closed KL-01c under an
   assumed fee. #10 closed the six stages in the [review](PLATFORM_SPRINT.md#what-closed).
2. **Next sprint.** Follow the [dispatch order](PLATFORM_SPRINT.md#dispatch-order).
   The reporting chain ends with a sweep that rejects an absent half.
   Independent tracks cover retention, replay parity and a bounded upgrade.
3. **Trustworthy runs.** Resolve P-03/P-04 precision, per-market eligibility
   and the rest of P-08. A frozen run must reproduce its inputs and outputs.
4. **Reusable engine.** Finish remaining P-07/P-11 work and P-09 before
   P-10. Two different experiments must share a runner, and an online paper
   session must replay its consumed event order.
5. **Later work.** Pull P-12–P-15 from specific research needs.
   L-01–L-04 stay deferred pending a separate funded-execution decision.

Defer a custom lock-free/memory-mapped queue, packet-level latency optimization,
many venues, distributed workers, advanced prediction models, and a hosted UI.
Profile before optimizing; use concrete experiments to justify generalization.

## Decisions to make when their milestone arrives

- What source-specific freshness/degradation policy is acceptable? Default to
  requiring configured inputs; make any relaxation explicit and measurable.
- Which authoritative contract and fee versions apply to each historical dataset?
- What conservative execution assumptions are sufficient for the selected question?
- What minimum Python dependency/environment declaration reproduces research scripts?
- Which second experiment best tests the interface: paired-book measurement,
  adverse-selection analysis, or a user-selected discovery brief?
- Is live execution a desired destination at all? It is not necessary for a
  complete learning, résumé, and paper-research platform.

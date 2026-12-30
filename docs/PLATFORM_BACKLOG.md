# Platform capabilities and development backlog

Platform baseline `979ed88` on `codex/platform-next`. E-01a now includes a
read-only BRTI and book recorder. See the [pilot method](../experiments/kalshi-binary-feed/BRTI.md).
The platform engineering manager owns assignment, review, and
integration under the user's 2026-12-04 delegation. Discovery remains independent.
This document is the current prioritization;
`PLAN.md` remains the original learning progression, not a completion tracker.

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
| Paper execution | Delayed taker orders walking asks, cash limits, approximate maker fills/cancels, fees, settlement | Buy-only intents, simplified priority, floating-point money |
| Evaluation | P&L/fee/fill summary, Brier scores, per-evaluation CSV, Python history analysis and train/test sweeps | Fee and contract versions are not recorded; no complete durable run artifact |
| Tests | 39 Rust tests pass with `cargo test --locked` on review date | The live pilot covers selected market-data endpoints only |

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
No paper execution or binary codec is required. Keep E-01b–d optional.

Next research questions include whether price responses persist across independent
markets and how K1–K6 change under BRTI. Verify the timing of each historical
input before using it for prediction. A settlement reconstruction may use
information that was unavailable to a trader. Retain P-01 and P-02 as separate
reliability work. Reanalyze s3 only if retained inputs become available.
[Audit the prefix](tickets/P-06-integrity.md#prefix-recovery) if the recording
is cut off. Rerun historical baselines with the same eligibility rules.
BRTI captures are compressed and quote-age results are shown side by side
([E-01e](tickets/E-01e-brti-captures.md)). Captures fail if the connection goes silent
([E-01f](tickets/E-01f-brti-liveness.md)). Shelve the tested BRTI taker rule under the assumed fee ([KL-01](../experiments/kalshi-index-lag/RESULTS.md)).

## P0 — establish trustworthy inputs and results

### P-01 — Per-source freshness and book validity (M)

[P-01 implementation and checks](tickets/P-01-validity.md) on the platform
branch. P-02 covers malformed messages and invalid parameter values.

Work: track valid price timestamps separately; require all configured mean
constituents unless an explicit degradation policy says otherwise. Track book
validity through disconnects/rollover and require a fresh snapshot before reuse.
Distinguish a healthy quiet book from an untrusted book; don't equate absence of
price changes with connection loss. Apply eligibility at decision and fill time.

Done: deterministic fixtures cover silent A/active B, fresh controls, pongs
without prices, disconnect, delta before snapshot, and recovery. Invalid inputs
cannot produce eligible decisions or fills. Reports expose exclusions and reasons.
Dependencies: none.

### P-02 — Validate configuration and fail observably (S)
[Implementation and limits](tickets/P-02-validation.md) on the platform branch.

Evidence: `Config::load` rejects unknown keys but not invalid ranges; `eval_ms = 0`
reaches division by zero. Export write errors are discarded; malformed market
messages can be silently ignored.

Work: validate finite/ranged prices and amounts, positive intervals/volatility
parameters, window ranges, feed selections, and time arithmetic at entry points.
Validate the entire capture request before opening files/spawning threads. Report
parse errors by source with a defined abort/quarantine policy; propagate I/O errors.

Done: invalid inputs fail before side effects with actionable messages; a broken
export sink fails the run; malformed input produces visible counts and status.
Dependencies: none.

### P-03 — Explicit contract, fee, and outcome assumptions (M)
P-03a [separate official and estimated results](tickets/P-03a-outcomes.md) and P-03b
[named fee and contract assumptions](tickets/P-03b-assumptions.md) done 2026-12-30.
Open: fee rounding, a verified Kalshi fee, and seeing the venue's fee fields in a live reply.

Evidence: `avg60` is described as the actual rule based on proxy matching; fee
rates are global defaults; `Window::result` fell back to a proxy outcome (fixed).

Work: capture market identity, time bounds, outcome/payout semantics, tick/size
rules, fee model and effective date, and reference-source provenance. Verify
venue-specific rules against authoritative specifications when implementing.
Separate official outcomes from proxy evaluations; support explicit missing,
disputed, and corrected results. Never silently mix proxies into headline P&L.

Done: a run identifies every assumption/version and separates official, proxy,
and unresolved results. A fee change and missing resolution have fixtures.
Reject unsupported contracts rather than guessing their mechanics.
Dependencies: P-02; authoritative rule verification remains required.

### P-04 — Correct paper ledger and pending exposure (M)
P-04a [settlement timing and pending orders](tickets/P-04a-ledger.md) done 2026-12-30. The evidence below
predates it; exact integer money remains.

Evidence: settlement happens only in `finish`; a long run cannot reuse payouts
as outcomes arrive. Strategy capacity considers holdings without pending orders,
so several in-flight purchases can exceed the nominal inventory limit. Unsettled
holdings count as zero in the current cash-difference report.

Work: account for available/reserved cash, pending exposure, fills, fees, payouts,
and unsettled holdings explicitly. Apply settlement when its event becomes known,
not at contract end by looking ahead. Make duplicate settlement idempotent.
Use exact units/rounding for money and venue quantities; floats remain fine for models.

Done: fixtures cover partial fills, simultaneous pending orders, cancellation,
rejection, cash release, duplicate resolution, and unknown outcomes. Ledger
balances reconcile; realized P&L and unsettled exposure are separate measures.
Dependencies: P-02, P-03.

### P-05 — Honest simulated execution and scheduling (L)

P-05a [paper orders use up depth](tickets/P-05a-used-depth.md), P-05b
[orders arrive at their own time](tickets/P-05b-arrivals.md) and P-05c
[hopeful and cautious resting orders](tickets/P-05c-queue-bounds.md) done 2026-12-30.
Open: resting orders are dropped in data gaps, and a trade fill can lose a hundredth of
a share to rounding (a sale of 0.29 fills 0.28).

Evidence (before P-05a to P-05c): maker fills assume favorable priority from price
improvement and infer trades from public messages.

Work: define the simulation timeline and equal-time ordering; schedule arrivals
and cancels explicitly. Track consumed hypothetical liquidity with a documented
policy for refreshing it on recorded updates. Bound maker assumptions with
conservative/optimistic scenarios rather than claiming observed queue position.
Audit possible double counting between complementary-token trade messages.

Done: fixtures cover repeated purchases of one level, partial depth, order/cancel
races, same-time events, quiet intervals, market close, and paired-leg partial
execution. Maker results identify assumptions and sensitivity. Do not claim a
historical replay proves counterfactual fills or market impact.
Dependencies: P-01, P-04.

### P-06 — Session integrity, run manifests, and data quality (M)

[Offline audit and sequencing](tickets/P-06-integrity.md) implemented on
the platform branch. Per-market usable ranges and P-03 diagnostics remain open.

Work: preserve raw events, add schema/version and stable source sequence metadata,
detect time regressions, gaps, duplicate streams, truncated tails, and missing
snapshots. Keep receive time distinct from any exchange timestamps. Record data
hashes, code revision/dirty state, resolved config, boundaries, and quality status.
Choose a compatible migration path for old logs; don't require re-recording them.

Done: complete, incomplete, and corrupt fixtures produce explicit usable ranges
or rejection; reruns identify identical inputs; older logs remain readable with
declared limitations. A truncated session never appears complete silently.
Dependencies: P-02; connect P-01/P-03 diagnostics as they land.

## P1 — make the foundation reusable

### P-07 — Offline demonstration and repeatable development checks (M)
[P-07a synthetic lab demo](tickets/P-07a-demo.md) available offline.
[P-07b](tickets/P-07b-ci.md) runs the offline tests on every pull request.

Work: add a small redistributable/synthetic event recording with known expected
behavior, a root README, documented Rust/Python setup, and CI for offline tests.
Add strict completed-run action reconciliation alongside an explicit interrupted
prefix mode. The current live replay shell script remains an opt-in integration tool.

Done: a fresh checkout can replay and backtest without accounts, compare stable
actions/ledger outputs, and reproduce a failure/recovery example. CI needs no
secrets or live venue access; the demo makes its synthetic provenance clear.
Dependencies: none for scaffolding; P-01–P-06 for the trustworthy v1 demo.

### P-08 — Structured experiment results and evaluation (M)

Work: write a run directory containing manifest, decisions, fills/rejections,
per-market results, data exclusions, metrics, and a readable summary. Keep a
stable JSON/CSV contract; stop parsing aligned console tables in `sweep.py`.
Freeze tuning choices before fresh evaluation. Include zero-trade/zero-P&L windows;
estimate uncertainty by suitable market/day blocks rather than treating every
tick as an independent sample. Make baseline choice specific to the hypothesis.

Done: an experiment can be rerun from its manifest; train/validation/test roles
and all tried configurations are recorded; repeated tuning does not silently
reuse the final holdout. Sparse/no-result cases are explicit. Lead-lag analyses
exclude cross-market discontinuities and gaps instead of forward-filling forever.
Dependencies: P-03–P-06.

### P-09 — Extract small extension interfaces (L)

Work: introduce a library boundary and a small normalized domain model for
instrument metadata, valid market observations, portfolio state, intents, and
execution reports. Keep raw venue payloads. Separate tracking, strategy/measurement,
risk checks, execution, and reporting; migrate one existing strategy incrementally.
Remove mandatory BTC probability/reference fields from generic decision eligibility.
Allow observation-only studies without invented orders or a forecasting model.

Done: the existing fair-value example and one model-free book measurement use
the same runner; adding a strategy requires no edits to feed/account/report code.
Explicit adapter capability checks reject unsupported order types. Golden replay
fixtures protect behavior during refactoring; no universal venue abstraction upfront.
Dependencies: P-04–P-08. Prototype interfaces with two actual use cases first.

### P-10 — Live paper mode using the same decision engine (L)

Work: feed validated live events into the replay-tested runner with a paper broker.
Define ordering across feeds, timer generation, late-event policy, bounded buffering,
and reconnect behavior. Persist the exact consumed sequence for offline replay;
do not assume an offline timestamp merge reproduces an online arrival sequence.

Done: a captured paper session reproduces decisions and ledger offline, including
a forced feed interruption. No credentials or broker order client are reachable
from this mode. Health state, pending exposure, and run status are visible.
Dependencies: P-01–P-09 and P-11.

### P-11 — Process lifecycle and recorder supervision (M)
P-11a [clean stop on SIGTERM and SIGHUP](tickets/P-11a-shutdown-signals.md) done 2026-12-30 for the lab
recorder. P-11b [the core stops on failure, and connections have time limits](tickets/P-11b-core-exit.md)
done 2026-12-30. Remaining: Ctrl-C for the core, deadlines inside the reactor, the lab's
WebSocket upgrade, bounded queues, and session health results.

Evidence: recorder errors retry but do not produce a full session health/completion result.

Work: propagate worker failure, bound queues and waits, implement cooperative
shutdown/flush/join, and report completion versus degraded/incomplete sessions.
Monitor usable market updates separately from socket heartbeats. Bound retained
windows/fills or stream them to result storage for long runs.

Done: injected worker failure, disk failure, stop request, and prolonged silence
terminate or degrade explicitly without a hung process. Logs finalize when possible;
memory/queue size stays bounded in a sustained synthetic run.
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

1. **E-01a follow-up** Pilot assessed. Offline correction at `f12ca6c`
   verified by QR-001. Original data deleted. PE-REQ-001 in Quant's
   `138292c:quant/tickets/QR-001.md` describes historical coverage and
   recovery requirements for planning only. No new collection scheduled.
2. **First reliability slice:** P-01, P-02 and the P-07a synthetic demo
   implemented on the platform branch. Review before main integration.
3. **Trustworthy replay:** P-03/P-06, then P-04/P-05, and P-08. Gate: a fixed
   session produces reconcilable results with explicit gaps and assumptions.
4. **Reusable engine:** finish P-07, P-09, and P-11, then P-10. Gate: two
   distinct experiments run through shared interfaces; live paper replays exactly.
5. **Broaden from demand:** P-12/P-13/P-14 as needed for selected ideas. A viewer
   can move earlier once results are stable. P-15 items are individually scoped.
6. **Optional funded execution:** L-01–L-04, only if that becomes the chosen goal.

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

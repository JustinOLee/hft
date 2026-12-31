# Discovery capabilities and backlog

> **2026-12-31:** the [current sprint plan](../docs/SPRINT_VISION.md) changes priorities here and replaces earlier approval labels.

Assessment date: 2026-12-03. Scope: `discovery/`, inspected in the
`codex/hft-discovery` worktree. This is a proposed backlog, not authorization
to implement every item or a commitment to a particular architecture.

Status update 2026-12-04: active discovery development moved to
`codex/discovery-next` from sanitized main `979ed88`; see [OPERATIONS.md](OPERATIONS.md). The Kalshi binary
feed brief was accepted by platform as E-01 (planning commit `1697177`). D03's
initial handoff has succeeded; E-01a results are recorded in the handoff. Live-feed
validation and research follow-ups remain with platform.
D01 has one real-source example, not a completed varied-source evaluation.
D02a is integrated on the discovery branch. The next trial uses these packets for D01.

## Product direction

A personal research workflow for trading systems and prediction markets:
capture useful material, understand it in context, develop selected ideas through
discussion, and hand bounded work to the platform. Sources can provide learning
paths, engineering advice, explanations, resources, or empirical claims. They do
not all need to become trading experiments.

The first useful release should support a complete path from supplied material
to a reviewed Markdown brief, then retain the downstream decision and outcome.
Automated discovery should expand that working process rather than define it.

## What works today

| Capability | Current implementation | Limit |
| --- | --- | --- |
| Capture supplied text | Shell helper preserves bytes and creates provenance prompts and a blank brief | One input file per invocation; collections are assembled manually |
| Prepare research packets | [Offline versioned inputs and manifest](README.md#prepare-a-research-packet-d02a) | Drafting and review remain manual |
| Protect existing captures | Duplicate IDs fail; local captures are Git-ignored | No backup/export workflow or transactional recovery from partial capture |
| Consistent handoff | Eight-section Markdown template with proposed next action | Manual synthesis, one accepted handoff |
| Illustrative examples | Learning path, profit boast, technical failure | Hand-authored; two synthetic; failure example tailored to known code |
| Structural checking | Fixture files, headings, action labels, synthetic labels, exact `idea.txt` copy | Does not validate arbitrary local briefs or semantic quality |
| Qualitative evaluation | Written review procedure and source-specific expectations | No blind evaluation of a generation workflow |
| Decision history | Instructions to append decisions and outcomes | No indexed retrieval, status tracking, or automatic duplicate detection |

There is no crawler, URL importer, automated research, model invocation, UI,
database, scheduler, or integration with the Rust lab. Existing shell helpers
are a disposable foundation, not an application architecture decision.

## Priorities

P0 establishes a useful, reviewable workflow. P1 makes it dependable for regular
use. P2 expands discovery after output quality is demonstrated. All items below
are proposed and not started unless the current-capability table says otherwise.

### D01 — Trial real sources before choosing infrastructure (P0)

**Problem:** Our examples show desired writing, not whether the workflow helps
with unfamiliar material.

**Work:** Process a small varied batch of real, previously unseen sources:
a build guide, ambiguous strategy claim, failure account, explanation, and
resource recommendation. Keep original context; label unavailable context.
Generate candidate briefs without supplying the illustrative answers. Review
them with the existing evaluation procedure and user feedback.

**Done when:** Each source has a candidate, a specific review, and a disposition
with reasons. Record unsupported additions, lost rationale, editing effort,
and whether the user found a useful next step. No required quota of projects.
Use failures to revise the template or instructions. No dependency.

### D02 — Repeatable brief-generation workflow (P0)

**Problem:** D02a assembles the inputs. Producing and reviewing a draft still requires a separate manual step.

**Work:** Define a repeatable input bundle: preserved sources, provenance,
template, user purpose, relevant project context, and prior related briefs.
Produce a draft plus a record of inputs and generation settings. Support unknowns,
multiple interpretations, and explicitly parked ideas. Start with one generation
path; add extra passes only when observed failures justify them.

**Done when:** A documented invocation produces a traceable draft on a new source;
reruns retain earlier versions; failed runs preserve inputs and do not masquerade
as completed briefs. Keep source instructions inert. Record tool/model versions
without promising deterministic model output. Depends on D01; runtime and model
access decisions belong here.

### D03 — Exercise the platform handoff (P0)

**Problem:** The Markdown contract has not been tested by a downstream consumer.

**Work:** Refine one selected brief with the user and present a self-contained
handoff: sources, purpose, bounded next step, scope exclusions, acceptance
criteria, unresolved questions, and inspected code revision. The platform owns
implementation architecture and execution; discovery owns provenance and rationale.

**Done when:** A platform review can determine the next task without reconstructing
the original conversation. Record clarification requests and improve the brief.
An investigation or a reasoned rejection is a valid outcome. Retain a place for
the eventual result and artifact links. Depends on D01; can precede D02 automation.
Markdown remains the contract until a demonstrated integration needs more structure.

### D04 — Durable capture and source collections (P1)

**Problem:** Thread context and multiple sources require ad hoc file handling.

**Work:** Support ordered, separately attributed sources per idea, explicit
original/repost/summary relationships, stable identifiers, and distinctions
between publication and retrieval time. Preserve raw material separately from
derived text. Recover cleanly from incomplete captures. Add portable export/backup
for local work without silently publishing personal material.

**Done when:** A multi-author thread can be captured, revisited, and exported
without losing attribution or source bytes; interrupted capture is detectable
and retryable; duplicates do not overwrite decisions. Builds on current capture.

### D05 — Review inbox and decision history (P1)

**Problem:** Files alone become difficult to navigate as the collection grows.

**Work:** List and search ideas; distinguish new drafts, reviewed ideas, parked
items, handed-off work, and completed outcomes. Keep workflow state separate
from the proposed action (`investigate`, `discuss`, `implement`). Show the reason
an item matters and its unresolved questions. Allow correction of interpretations
while preserving source attribution and decision history.

**Done when:** The user can find an earlier idea, see why it was parked, revise
it, and link a platform outcome without reading every directory. Interface and
storage choices depend on actual usage from D01–D03, not a presumed need for a UI.

### D06 — Bounded evidence investigation (P1)

**Problem:** Generated briefs cannot establish external facts merely by sounding plausible.

**Work:** For a selected question, inspect relevant replies, primary documentation,
papers, or repositories. Attach supporting or contradicting passages to claims.
Distinguish reported behavior, documented capability, inspected implementation,
and independently reproduced results. Track dates and unresolved disagreement.

**Done when:** Material assertions are traceable to supporting evidence or labeled
unknown/inferred; inaccessible sources are reported; a time/work budget prevents
unbounded research. A changed fee or API claim can be revisited without rewriting
the original source. Depends on D02 input/provenance conventions and D04 collections.

### D07 — Relevant project context without coupling (P1)

**Problem:** Connections to the Rust platform can become stale or speculative.

**Work:** Supply a small, revision-labeled capability summary and inspect specific
code when a brief needs it. Distinguish implemented features, tested behavior,
known limitations, and planned work. Record assumptions about required data.

**Done when:** A brief identifies existing functionality without proposing to
rebuild it, names missing capabilities, and marks unchecked connections. Discovery
still runs without building Rust. Coordinate the summary format with the platform
backlog through the user; do not edit platform internals. Depends on D03 feedback.

### D08 — Regression evaluation (P1)

**Problem:** Structural checks cannot detect hallucinated claims or lost teaching value.

**Work:** Turn reviewed failures into evaluation cases; reserve unseen sources
for subsequent comparisons. Add contradictory sources, reposts, inaccessible
context, and embedded instructions. Extend structural checks to candidate briefs
and protect capture behavior with regression tests as tooling grows.

**Done when:** A change can be compared against earlier output using recorded
context and specific findings. Report attribution errors, invented details,
useful next actions, review effort, and run cost/time separately. Do not collapse
these into an arbitrary quality score. Depends on D01 and D02.

### D09 — URL intake with transparent limitations (P2)

**Problem:** Copying source text is inconvenient and may omit context.

**Work:** Investigate supported access methods and implement one source adapter.
Preserve retrieved content and distinguish full retrieval from partial text,
reposts, or summaries. Keep pasted text as a first-class fallback.

**Done when:** A URL produces a traceable capture or an explicit retrieval failure;
missing replies and deleted/private material are not invented. Verify current
provider capabilities, terms, limits, and cost before selecting access. Depends on D04.

### D10 — Automated discovery and duplicate-aware triage (P2)

**Problem:** Useful sources still depend on manual discovery.

**Work:** Add bounded collection from user-selected topics, queries, and accounts.
Group exact duplicates and related retellings while preserving distinct viewpoints.
Explain relevance to user interests and previous work. Keep engagement separate
from evidential quality and allow correction of mistaken grouping.

**Done when:** A small review queue includes original links and reasons for
selection, identifies repeated leads, and respects collection/research budgets.
Measure usefulness with user dispositions, not claimed profitability or volume
of generated briefs. Depends on D05, D08, and D09. Scheduling is a later explicit
choice, not enabled by creating this backlog.

## Recommended sequence and decisions

1. Run D01 manually and exercise D03 on one selected idea.
2. Use those observations to choose the smallest runtime/model setup for D02.
3. Add D04, D05, and D08 as regular use exposes friction; add D06 and D07 where
   selected ideas require deeper evidence or platform context.
4. Add D09 and D10 once incoming volume is a useful constraint to remove.

The first milestone succeeds when a real supplied source yields a faithful,
reviewed, self-contained brief and a recorded downstream decision. A later
functional release adds repeatable generation, reliable capture, retrieval,
evidence investigation, and outcome tracking. Broad crawling is an extension.

Open decisions: initial real-source sample; preferred model access and spending
limits; CLI versus other review interface; storage once navigation demands it;
which platform context is maintained by whom. Keep these decisions attached to
the milestone that needs them. No distributed crawler, automatic code execution,
trading integration, vector database, or multi-agent framework is required by
this backlog.

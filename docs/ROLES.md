# Roles and handoffs

**From 2026-12-31** the Claude project manager (PM) runs the sprint for all three departments: priorities, tickets, assignments, review and
integration. The user asked for this and still decides money, live trading, new recordings and outside access. The departments remain
three different questions to ask of any piece of work. Codex managers review when available. See the [sprint plan](SPRINT_VISION.md).

## Prior Art

**Before building, find out who already tried.** The PM owns this. For any new module, tool, format or study:

1. Spend up to 15 minutes looking in our repository, the standard library, current dependencies and two differently worded searches.
2. Name the best candidate, with its licence, last release and the file or test that was read.
3. Decide: ADOPT, BORROW (what), or BUILD (for learning, or because nothing fits).
4. For a study, look for someone who already ran it, including failures.

"Nothing found" is a valid answer. A README is a claim, not evidence. Finding a project gives no permission to install or run it.

The three managers report directly to the user. Each manages priorities,
assignments, review, and delivery within their area. The user sets the overall
direction, resolves competing priorities across teams, and decides whether to
commit capital or authorize live trading.

## Who owns each decision?

| Question | Owner | What they deliver |
| --- | --- | --- |
| Where did this claim come from, and why investigate it? | Discovery Manager | A [reviewed brief](../discovery/idea-brief-template.md) with source attribution, conflicting evidence, open questions, and a record of decisions. |
| What would test the claim, and what does the evidence support? | Head of Quantitative Research | A falsifiable hypothesis, baseline, data requirements, reproducible analysis, limitations, and a recommendation to pursue, defer, or reject. |
| How do we collect, replay, simulate, or execute reliably? | Platform Engineering Manager | A [scoped ticket](tickets/), architecture decisions, tested implementation, and integration evidence. |

Quantitative Research can originate studies. Discovery can send a concrete
engineering need directly to Platform. For learning material that needs no
follow-up, Discovery can retain the source and explain why it was useful.

## How managers assign implementation

The default across departments is a [detailed ticket](TICKET_TEMPLATE.md)
assigned to a specialized agent. Managers choose the scope, agree on shared
interfaces, and retain responsibility for review and integration. A single
specialist can own a whole change. Parallelize when workers have separate
ownership and can verify their results independently. For consequential
changes, assign a separate reviewer to challenge assumptions and reproduce
the most important acceptance checks.

Managers track assignments in the [Markdown registry](TICKETS.md).
Claude Code is preferred for routine implementation and tests. Codex managers
coordinate independent review. Each department keeps its own priorities.

The manager gives the worker a short launch message with the exact checkout,
base revision, ticket location and stage. Keep durable decisions in the
ticket so the worker can start from a fresh conversation. Update the ticket
if scope changes and notify affected workers.

## When a study needs engineering work

1. **Discovery** records the source and the question in the brief. The receiving
   manager records whether they accept the proposed work.
2. **Quantitative Research** defines the observations, timestamps, precision,
   coverage, and quality checks needed to test the hypothesis. Link the study
   to the brief if one exists.
3. **Platform Engineering** checks existing capabilities and agrees on scope,
   exclusions, and an observable acceptance test with the requester. Link the
   engineering ticket to the study. Return the code revision, artifact location,
   verification results, and known gaps.
4. **Quantitative Research** checks whether the data support the planned test
   and reports the result, including negative or inconclusive findings. For a
   Discovery lead, return the decision and evidence to Discovery for its history.

For example, in a study of how quickly quotes react to a Bitcoin reference
price, Platform can verify that the recorder preserves book updates and
timestamps. Quantitative Research must still check whether enough two-sided
quotes exist to estimate a response. The recorder can pass its tests while
the research question remains open.

## Shared boundaries

- Agree on file ownership and interface changes before editing shared areas
  such as `research/` and `experiments/`. A research script and a platform
  recording tool can live in the same directory.
- Follow [repository instructions](../AGENTS.md) for assignments, worktrees,
  evidence, and execution permissions. A handoff or favorable result grants
  no additional permission for live collection, authenticated access, or orders.
- **Risk & Execution** and **Infrastructure & Operations** are proposed future
  roles. No independent managers have been assigned to them. Raise unresolved
  ownership questions with the user.

Update this page when responsibilities change. Keep current assignments and
progress in departmental records such as [Discovery operations](../discovery/OPERATIONS.md)
and the [Platform backlog](PLATFORM_BACKLOG.md).

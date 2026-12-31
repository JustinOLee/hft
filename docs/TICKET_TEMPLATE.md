# Assigning work to a specialist

**Small, low-risk work needs only a short brief:** goal, owned files, checks and exclusions. Use the full ticket for money, fills, event
order, settlement and file formats. One approval in the [sprint plan](SPRINT_VISION.md) covers every ticket it lists.

Copy the ticket below into the owning department's records. Use the
[repository map and working rules](../AGENTS.md) for common instructions
and the [roles page](ROLES.md) for decision ownership. Keep the ticket
specific enough for someone who has never seen the manager's chat.

## Ticket to copy

```markdown
# <ID> — <observable outcome> / <stage>

**Claude handoff approval — <APPROVED / PENDING APPROVAL / BLOCKED>**

<If approved, name approver, scope and where the decision is recorded.
Otherwise name the required decision or prerequisite and owner.>
Readiness: <status> · Assignment: <worker or unassigned>
Start: <authorization and reference or pending> · Merge: <separate decision>

Manager and specialist role:
Registry ID and link to docs/TICKETS.md:
Dependencies already integrated:
Target branch and code baseline:
Assigned branch and worktree identifier:
Owned files or subsystems:
Read-only areas, exclusions and execution permissions:

## Prior art
<Looked in; best candidate with licence and what was read; ADOPT / BORROW / BUILD and why; cheapest test that would change this>

## Objective
What fails today, who needs the change, and what should be different?
Include an example or a reproduction command if available.

## Read first
1. <path, symbol, and why it matters>
2. <nearest test or fixture and how to run it>
3. <sections of docs/ARCHITECTURE.md and records in docs/decisions/ that apply>
4. <applicable interface contract or versioned handoff>
5. <any unfinished draft: where it is, and that it is unverified>

## Constraints and decisions
State units, clock, ordering, compatibility, and error behavior where relevant.
Identify any shared interface requiring coordination. Describe required
inputs, versions and accessible locations. Flag assumptions still unverified.

## Acceptance criteria
| ID | Given / when | Observable expected result | Check or evidence |
| --- | --- | --- | --- |
| AC1 | Normal case | ... | ... |
| AC2 | Failure or boundary case | ... | ... |
| AC3 | Recovery or compatibility case, if applicable | ... | ... |

## Verification and handoff
Setup, exact commands from repo root, and independent expected values:
Deliverables, reviewer, integration target, and remaining exclusions:
Worker result for each AC (pass, fail, or blocked, with evidence):
Commit IDs, artifacts, limitations, and open questions:
Manager review findings and combined verification:
```

## Launch and review

1. **Manager.** Put the Claude handoff status near the top of each plan,
   ticket, handoff brief and launch message. Use one label, honor earlier
   decisions within their scope and name unresolved dependencies. A ready
   ticket alone grants no permission to start. Register the assignment in [TICKETS.md](TICKETS.md).
   Commit the ticket before branching or supply a pinned ticket
   revision separately. Create an isolated worktree and verify that the
   worker can access the ticket, fixtures and dependencies there. Identify
   an external handoff's context revision separately from the code base.
   Give the exact starting SHA in the launch message to avoid requiring a
   ticket to contain its own commit hash. Keep machine paths out of Git.
2. **Worker.** Check the branch, HEAD, worktree state and applicable local
   instructions. Trace the code from the listed entry points. Identify the
   expected behavior, scope and test for each AC before editing. Resolve
   routine details independently. Raise conflicting contracts, missing
   inputs or unclear ownership with the manager.
3. **Reviewer and manager.** Inspect the actual diff against the agreed base.
   Reproduce the critical checks, including a case that should fail on the
   old implementation. Record findings and verify the combined branch before
   closing the ticket. A passing suite alone may miss a requested behavior.

### Example launch message

> **Claude handoff approval — <status>**
>
> <Approver, scope and source, or missing decision and owner. Separately
> record assignment, authority to start and merge status.>
>
> You own the replay implementation for <ID>, stage A. Work in <checkout>
> on <branch> at <SHA>. Read AGENTS.md, local guidance, and <ticket path>.
> Start with the listed regression fixture. Stay within the owned files and
> offline scope. Return a focused commit and evidence for each AC. Flag any
> required shared interface change before editing it.

### Worked acceptance criteria for a replay specialist

For the P-01 example, inspect `src/lab/sim.rs` at `22384f8`, especially
`Sim::update_parsed`, `invalidate`, and `fill_due_orders`. Run
`cargo test --locked --offline --test lab_demo` at that revision.
The synthetic fixture is in `lab/demo/`. This example is for reference.

| ID | Given / when | Observable expected result | Evidence |
| --- | --- | --- | --- |
| AC1 | A disconnect coincides with simulated arrival at 1200.1 s | Drop the pending order before filling it | Backtest reports one dropped order |
| AC2 | A delta precedes the first new snapshot, then only Up recovers | Ignore the delta and skip both evaluations | One ignored delta, two missing-book exclusions |
| AC3 | Down recovers at 1203 s while spot is fresh | Resume decisions and fill once at 50 cents | Export rows only at 1200 and 1203 s, one fill, displayed net +4.88 |

The expected net comes from ten shares paying $10, costing $5 and incurring
$0.125 in fees. This independent calculation lets a reviewer catch a
repeatable but incorrect result.

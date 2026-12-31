# Active implementation tickets

> **2026-12-31:** the [current sprint plan](SPRINT_VISION.md) changes priorities here and replaces earlier approval labels.

Department managers maintain this index. Keep priorities in the departmental
backlogs, requirements and evidence in [Markdown tickets](TICKET_TEMPLATE.md),
and code discussion in the pull request. Use one status here per assignment.
Link to a pinned ticket revision if the code branch lacks the ticket.
No parallel GitHub Issues tracker is required.

**Claude handoff approval — PENDING APPROVAL** for the new READY Platform
tickets. The user owns the handoff decision. Blocked tickets name their
prerequisites and owners. Each department records its own handoff decisions.
Registry status tracks readiness and progress separately from approval,
assignment, permission to start and merge approval.

| Ticket | Priority | Status | Department | Implementer | Reviewer | Branch / PR |
| --- | --- | --- | --- | --- | --- | --- |
| [QR-001b](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/tickets/QR-001b.md) | P0 | IN_REVIEW | Quant Research | Claude Code (Sonnet) | Codex Quant | `claude/qr-001b` / #9 |
| [QR-004](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/tickets/QR-004.md) | P1 | READY | Quant Research | Unassigned | Codex Quant | Proposed `claude/qr-004a` (Stage A) |
| [QR-002a](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/tickets/QR-002a.md) | P1 | READY | Quant Research | Unassigned | Codex Quant | Proposed `claude/qr-002a` |
| [QR-003a](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/tickets/QR-003a.md) | P1 | READY | Quant Research | Unassigned | Codex Quant | Proposed `claude/qr-003a` |
| [QR-004b](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/tickets/QR-004b.md) | P2 | BLOCKED | Quant Research | Unassigned | Codex Quant | Proposed `claude/qr-004b` |
| [P-05d](tickets/P-05d-gap-exposure.md) | P0 | READY | Platform | Unassigned | Codex Platform + Quant | Proposed `claude/p05d-gap-exposure` |
| [P-06b](tickets/P-06b-retention.md) | P0 | READY | Platform | Unassigned | Codex Platform + Quant | Proposed `claude/p06b-retention` |
| [P-07c](tickets/P-07c-strict-actions.md) | P1 | READY | Platform | Unassigned | Codex Platform | Proposed `claude/p07c-strict-actions` |
| [P-11d](tickets/P-11d-lab-upgrade.md) | P1 | READY | Platform | Unassigned | Codex Platform | Proposed `claude/p11d-lab-upgrade` |
| [P-08a](tickets/P-08a-backtest-json.md) | P1 | BLOCKED | Platform | Unassigned | Codex Platform | Proposed `claude/p08a-backtest-json` |
| [P-08b](tickets/P-08b-sweep-json.md) | P1 | BLOCKED | Platform | Unassigned | Codex Platform | Proposed `claude/p08b-sweep-json` |
| [P-06c](tickets/P-06c-restore-drill.md) | P0 | BLOCKED | Platform | Unassigned | Codex Platform + Quant | Proposed `claude/p06c-restore-drill` |
| [P-07d](tickets/P-07d-quant-ci.md) | P1 | BLOCKED | Platform | Unassigned | Codex Platform + Quant | Proposed `claude/p07d-quant-ci` |

The [Platform sprint plan](PLATFORM_SPRINT.md) gives release conditions and
suggested models. Quant's [pinned plan](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/BACKLOG.md)
supplies the next-stage tickets while its branch is separate from main.
QR-001b's original handoff was approved for the prior sprint only
(user and Claude PM confirmation, tracked at `38aef3a` and `295bf2a`).
Quant's three READY stages await user handoff approval. QR-004b is blocked.
A proposed branch is unclaimed.

## Recently integrated

| Ticket | Status | Main revision | Evidence |
| --- | --- | --- | --- |
| KL-01c | MERGED | `249a996` (#6) | [Review and disposition](tickets/KL-01c-review.md) |
| P-05a, P-05b, P-05c, P-03b, P-11b, P-07b | MERGED | `9d0052c` (#10) | [Stages and limits](PLATFORM_SPRINT.md#what-closed) · [Review](tickets/PR-10-review.md) |

## Status changes

- **BACKLOG** marks a candidate. **READY** means the ticket defines scope,
  dependencies, a code baseline and observable acceptance checks.
- **ASSIGNED** names a worker, isolated worktree branch and reviewer.
  **IN_PROGRESS** means the assigned worker has started.
- **IN_REVIEW** means the reviewer has a diff and evidence per criterion.
  **CHANGES_REQUESTED** sends specific findings back to the owner.
- **BLOCKED** identifies an unmet dependency. Record who can unblock it in
  the ticket. Resume at the appropriate stage once resolved.
- **MERGED** requires target integration and verification. Record the merge
  revision and limitations in the ticket before retiring the row.

Managers change their own rows, coordinate shared edits and send a short
launch message with the checkout, exact commit and stage. Read
[AGENTS.md](../AGENTS.md) before work. Existing offline and execution limits apply.

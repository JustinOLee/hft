# Active implementation tickets

Department managers maintain this index. Keep priorities in the departmental
backlogs, requirements and evidence in [Markdown tickets](TICKET_TEMPLATE.md),
and code discussion in the pull request. Use one status here per assignment.
Link to a pinned ticket revision if the code branch lacks the ticket.
No parallel GitHub Issues tracker is required.

| Ticket | Priority | Status | Department | Implementer | Reviewer | Branch / PR |
| --- | --- | --- | --- | --- | --- | --- |
| [KL-01c](tickets/KL-01c-review.md) | P0 | IN_REVIEW | Platform | Claude Code | Codex, Quant Research | `claude/kl01-review` → `claude/sprint-lag` / #6 |
| [QR-001b](../quant/tickets/QR-001b.md) | P0 | IN_REVIEW | Quant Research | Claude Code (Sonnet) | Codex Quant | `claude/qr-001b` / #9 |
| [QR-004](../quant/tickets/QR-004.md) | P1 | READY | Quant Research | Unassigned | Codex Quant | Proposed `claude/qr-004a` (Stage A) |
| [P-05a](tickets/P-05a-used-depth.md) | P0 | VERIFIED on sprint branch | Platform | Claude Code (Sonnet) | Claude manager | `claude/p05a-depth` → `claude/sprint-fills` / #10 |
| [P-11b](tickets/P-11b-core-exit.md) | P1 | VERIFIED on sprint branch | Platform | Claude Code (Opus) | Claude manager | `claude/p11b-core-exit` → `claude/sprint-fills` / #10 |
| [P-07b](tickets/P-07b-ci.md) | P1 | VERIFIED on sprint branch | Platform | Claude Code (Sonnet) | Claude manager | `claude/p07b-ci` → `claude/sprint-fills` / #10 |
| [P-05b](tickets/P-05b-arrivals.md) | P0 | VERIFIED on sprint branch | Platform | Claude Code (Opus) | Codex | [Review fixes](tickets/PR-10-review.md) on `claude/pr10-ties` → `claude/sprint-fills` / #10 |
| [P-05c](tickets/P-05c-queue-bounds.md) | P0 | VERIFIED on sprint branch | Platform | Claude Code (Sonnet) | Codex | [Review fixes](tickets/PR-10-review.md) on `claude/pr10-quantity` → `claude/sprint-fills` / #10 |
| [P-03b](tickets/P-03b-assumptions.md) | P0 | VERIFIED on sprint branch | Platform | Claude Code (Sonnet) | Codex | [Review fixes](tickets/PR-10-review.md) on `claude/pr10-audit` → `claude/sprint-fills` / #10 |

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

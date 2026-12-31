# P-06c — Verify one independently restored KL-01 copy

**Claude handoff approval — BLOCKED**

Platform must integrate P-06b. The user or storage owner must approve
private custody and provide an independently restored copy through an
authorized operator. Quant must confirm the input pins. No storage access
or Claude assignment is approved.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P0 · BLOCKED · Platform operations specialist with Codex Platform review and
Quant witness. Proposed `claude/p06c-restore-drill`. Reference main `9d0052c`.
[Registry](../TICKETS.md) · [Sprint handoff](../PLATFORM_SPRINT.md#worker-handoff).
This ticket plans a future drill. It grants no access or operational permission.

## Release conditions

1. Platform reviews [P-06b](P-06b-retention.md) and supplies its integrated
   SHA, runbook and a private work area. Quant confirms the exact normalized
   dataset and pins the three top-level hashes from
   [QR-001b](../../quant/tickets/QR-001b.md) independently of the restored copy.
2. The user or storage owner designates an independent private destination,
   custodian, access, retention period and cost limit. A separate authorized
   operator supplies the original inventory and restored directory. A second
   directory on the source volume cannot establish disaster recovery.
3. Platform records the authorization and exact paths privately before release.
   If a copy or transfer still needs to happen, request a separate scoped
   operation. The verifier gets only read access to the supplied inputs.

## Scope and acceptance

Read AGENTS.md, decision 004, KL-01a Output, P-06b runbook and Quant's coverage
requirements. Own a private verification report only. No Git changes to code,
research or raw inputs. Platform records a sanitized outcome in this ticket.
No changes to permissions, cloud resources, deletion, new fetches or scoring.

| ID | Check | Evidence required for acceptance |
| --- | --- | --- |
| 1 | Identify source and independently restored copy | Record two opaque locations, custodian, scope, restoration UTC, integrated verifier SHA and inventory hash privately. With no independence evidence report blocked. |
| 2 | Run `python3 -B research/kl01_inventory.py verify RESTORED_ROOT inventory.json` without consulting original files | Exit zero, exact paths, bytes and digests. Expect 144 index files and 423 trade files plus three metadata files for the pinned export. Reconcile any deviation before claiming success. |
| 3 | Quant compares the three metadata SHA-256 values independently | Match all pins and document the nine missing market records. A restored normalized export still lacks raw replies, rules, revisions and receipt timestamps. |
| 4 | Exercise a mismatch on a separate synthetic copy | A changed file fails. Any real mismatch halts use, preserves both copies and goes to Platform and Quant. |

Return pass/fail per check, rerun command, totals and scope limits.
This drill covers the complete normalized export. QR-004b alone needs
only the three pinned metadata files and the 144 verified index files. Keep paths,
account details and private artifacts out of Git. This drill can establish
recoverability of that export only. Future collection requires a separate
retention plan and authorization.

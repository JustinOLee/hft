# Platform sprint plan · 2026-12-31

> **2026-12-31:** the [current sprint plan](SPRINT_VISION.md) changes priorities here and replaces earlier approval labels.

**Claude handoff approval — PENDING APPROVAL**

The user requested planning only. P-05d, P-06b, P-07c and P-11d are
ready for a handoff decision by the user. P-08a, P-08b, P-06c and P-07d
are **BLOCKED** on the prerequisites in their tickets. No assignment,
start or merge is authorized by this plan. Prior approvals for PR #10
remain specific to that work. The user decides on a future merge to main.

[Backlog](PLATFORM_BACKLOG.md) · [Current state](PLATFORM_STATE.md) · [Assignment registry](TICKETS.md)

Planning baseline `main` at `9d0052c`. No workers assigned. Platform owns
integration. The next useful outcome is a sweep whose money, discarded
exposure and input integrity can be checked without scraping a terminal table.
In parallel, establish whether we can detect a damaged copy of research inputs.

## What closed

[PR #10](https://github.com/JustinOLee/hft/pull/10) delivered all six
Platform stages scheduled on the sprint branch. The broader research v1
milestone still needs trustworthy run artifacts, extension interfaces and
online paper replay. The original backlog numbers describe capabilities.
Closing a stage leaves the remaining capability work visible.

| Merged stage | What a researcher can rely on | Remaining limits |
| --- | --- | --- |
| [P-05a](tickets/P-05a-used-depth.md) | Purchases consume displayed depth per market, outcome and price | No counterfactual market impact |
| [P-05b](tickets/P-05b-arrivals.md) | Arrivals use due time. A tied required disconnect beats an in-flight order even after a heartbeat | Decisions remain event-driven |
| [P-05c](tickets/P-05c-queue-bounds.md) | Front and back scenarios, partial fills and integer hundredths for resting quantities | Actual priority and fills in gaps remain unknown |
| [P-03b](tickets/P-03b-assumptions.md) | Named lab fee schedule, contract checks and evidence warnings | Historical applicability, rounding, rebates and Kalshi rates remain unverified |
| [P-11b](tickets/P-11b-core-exit.md) | Worker failure detection, bounded join and blocking TCP/TLS/HTTP limits | DNS, reactor deadlines and WebSocket upgrade remain separate |
| [P-07b](tickets/P-07b-ci.md) | Rust, research Python and Discovery CI | Quant tests outside research need explicit invocation |

[Corrections](tickets/PR-10-review.md) were integrated on `72853db`.
The final head `a06bb92` changed only documentation after that. The merge
tree matched it. 184 Rust and 57 Python tests passed, plus Discovery checks.
Before correction 21 of 43 Platform probes and 63 of 133 Quant probes failed.
All passed after correction. Require independent boundary cases again.

## Dispatch order

**Recommended commitment** is the two P0 implementations and the P-08a → P-08b
reporting chain. P-07c is independent and should use the third slot. P-11d
is the first stretch item. P-06c is conditional operations work. There is no
dependency on a successful trading result.

| Rank | Ticket | State | Proposed specialist | Release condition and result |
| --- | --- | --- | --- | --- |
| 1 | [P-05d](tickets/P-05d-gap-exposure.md) | READY | Sonnet, simulation | Measure lost live bids before publishing result fields. Quant reviews interpretation. |
| 2 | [P-06b](tickets/P-06b-retention.md) | READY | Sonnet, research data | Synthetic inventory and independent copy verification. Protect metadata as well as prices. |
| 3 | [P-07c](tickets/P-07c-strict-actions.md) | READY | Sonnet, core replay | Separate exact action agreement from prefix success. No changes to live execution. |
| 4 | [P-08a](tickets/P-08a-backtest-json.md) | BLOCKED | Sonnet, Rust reporting | After P-05d integration, expose one versioned result per config including gaps. |
| 5 | [P-08b](tickets/P-08b-sweep-json.md) | BLOCKED | Sonnet, Python CLI | After P-08a integration and schema acceptance, consume JSON and reject missing comparisons. |
| 6 | [P-11d](tickets/P-11d-lab-upgrade.md) | READY | Opus, TLS and WebSocket lifecycle | Independent. Bound the lab upgrade after TLS. P-11c remains reserved for the live reactor. |
| 7 | [P-06c](tickets/P-06c-restore-drill.md) | BLOCKED | Platform operations and Quant | After P-06b, independent custody, an authorized restored copy and Quant's input pins, verify recovery. |
| 8 | [P-07d](tickets/P-07d-quant-ci.md) | BLOCKED | Sonnet, CI | After #9 and Quant module confirmation, add explicit tests as they land. |

1. **First wave.** Open P-05d, P-06b and P-07c on separate branches.
   They own lab simulation, an isolated Python utility and core replay
   respectively. Treat three concurrent workers as a suggested ceiling on
   the shared small VM. Reduce for other departments. Stagger full Rust
   builds and timing-sensitive tests. Run focused tests in parallel.
2. **As reviews finish.** Integrate one diff at a time. Release P-08a as soon
   as P-05d is verified on the integration branch. Do not release it from a
   draft. P-08b then needs the approved schema and binary. P-11d may use
   a free slot alongside either stage. Never start the next stage because
   the prior worker merely reported completion.
3. **Exit.** From the combined revision, replay the demo, a partial maker
   fill followed by a gap, a tied disconnect and a cut-off fixture. Reconcile
   text, audit, v1 JSON and sweep values where applicable. Verify a missing
   sweep half fails. Verify the inventory detects metadata-only changes.
   Require the applicable offline suites and CI on the reviewed head.
   A blocked real restore remains explicitly unresolved at sprint close.

## Cross-team decisions

- At intake [#9](https://github.com/JustinOLee/hft/pull/9) was the sole
  open PR. [#11](https://github.com/JustinOLee/hft/pull/11) now carries the
  Quant planning documents. Neither has been merged by this plan. Quant reviewed #9 at
  `2cbf724`. GitHub reported mergeable and no
  checks on that head. Quant owns reconciliation of stale ticket wording,
  combined verification including `python3 -B -m unittest quant.qr001.test_replicate`
  after overlaying #9, and the integration decision with the user.
  No Platform READY task needs that PR. P-07d tracks explicit Quant CI as suites land.
- Quant's QR-002a, QR-003a and QR-004 Stage A can use synthetic fixtures
  independently. QR-004b needs #9, all three stages, a frozen protocol and
  checked inputs. Quant needs the three pinned JSON files and 144 index
  hashes for that stage. It needs neither trade files nor a new restore if
  those inputs verify. Stop on mismatch. See the [Quant plan](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/BACKLOG.md).
  The historical export lacks receipt and revision history.
  A byte match cannot turn it into live execution evidence.
- The user decides who holds a second private copy, the retention period
  and cost limit. The synthetic verifier can proceed independently after
  assignment and a start instruction. Preserve all existing data.
- Defer fee-sensitive historical comparisons until Quant supplies the
  applicable evidence. Defer exact money conversion until precision and
  rounding policy are agreed. Keep the tested KL-01 rule shelved.
  No new paid access, data acquisition, live paper runner or funded trial.

## Worker handoff

**Claude handoff approval — PENDING APPROVAL** for the proposed first wave.
The user owns the decision. Use the ticket-specific status before any launch.
Record the approver, scope and decision reference if approved. Record who
assigns the checkout and who authorizes the start separately. Platform owns assignment and review. The user decides on a merge to main.

These instructions apply to every Platform ticket in this plan.

- At assignment the manager supplies ticket revision, exact starting commit,
  proposed branch, isolated worktree and reviewer. For READY stages the code
  reference is `9d0052c`. Confirm any intervening diff before changing the
  base. For blocked stages also pin the integrated predecessor. Read AGENTS.md
  and local instructions. Check status, branch, log and worktrees first.
- Prefer a persistent Claude Code Sonnet session. Use Opus for complex
  lifecycle work. Keep the working directory, session ID and resume command
  in private manager notes. No public paths or session links. Report plan,
  first reproduced failure, completed checks and blockers promptly.
- Offline only. Use synthetic fixtures, temporary destinations and loopback
  where explicitly required. No live binary commands, secrets, live replay
  script, external services, collection, orders, subdelegation or Git merges.
  Stay inside the ticket file list. Raise shared contract changes first.
- Run focused commands in the ticket from repo root, then
  `git diff --check`. Rust changes require `cargo test --locked --offline`.
  Python changes require `python3 -B -m unittest discover -s research -p 'test_*.py'`.
  Report any unavailable check. Return a focused commit, branch and base,
  AC-by-AC results with evidence, fixture recipe, before/after failures,
  compatibility, limitations and docs to update.
- Codex reviews the actual diff and independently checks one normal and
  one adversarial case per contract. Check ties, fractional amounts,
  warning streams and legacy formats where relevant. Record the integrated
  revision and evidence in the ticket before marking it merged. Only the
  manager edits shared documentation and the registry.

# P-07c — Distinguish exact core replay from a matching prefix

**Claude handoff approval — PENDING APPROVAL**

The user has requested planning only. The user decides whether to hand
the offline strict replay check to Claude. First wave in the core only, independent of the lab.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P1 · READY · Rust CLI and replay specialist, Sonnet. Proposed
`claude/p07c-strict-actions`, target main, baseline `9d0052c` including P-11b.
Platform Engineering owns [assignment](../TICKETS.md) and review.
Use the [sprint handoff](../PLATFORM_SPRINT.md#worker-handoff).

## Reproduction and boundaries

Read AGENTS.md, decision 001 and 004, [Architecture](../ARCHITECTURE.md)
Rules to preserve, `src/main.rs` functions `replay` and `run_state_machine`,
`src/queue.rs` FileReader, `src/tail.rs` EOF handling and
`src/sm.rs` sequence-gap tests. The gap fixture emits one Resync. Omit the
logged action and the current check can report PASS for zero matching actions.
The strategy loop can also finish before the writer logs the final action.
See `a_finished_session_has_logged_its_last_action` in `src/reactor.rs`.

Own replay parsing and comparison in `src/main.rs`, offline reader support
in `src/queue.rs` and `src/tail.rs`, and new `tests/replay_actions.rs`.
Use temporary synthetic logs only. Keep live code paths, action generation,
state transitions, recording format, lab reader and dependencies unchanged.
Never run the live replay shell script or access an account.

## Proposed interface

- Add `hft replay --check-actions-strict FILE` for exact logged versus
  emitted action equality in order, comparing action payloads. Require a
  leading start record. Validate through physical EOF, including records
  after strategy completion. Consume trailing logged actions without running
  further decisions. Reject partial lines and corrupt or truncated gzip in
  strict mode. Do not claim this proves venue delivery or a complete source
  session. Core logs have no terminal sequence marker.
- Keep `--check-actions` usable on interrupted logs. Explicitly label
  prefix-only success and show both counts. Extra or divergent logged
  actions still fail. Preserve plain replay and the existing strategy override.
  Reject conflicting check flags or unknown replay flags before opening a log.
  Use safe timestamp subtraction and diagnose reversed action timing.
- Keep action lines on stdout, comparison on stderr. Fail with nonzero status,
  counts and first divergent index or input reason. Avoid dumping private payloads.

## Acceptance checks

| ID | Synthetic fixture | Required observation |
| --- | --- | --- |
| 1 | Valid start, no actions. Separately a gap emitting Resync and one matching logged action at a later timestamp | Both modes pass as exact, counts 0/0 and 1/1. Hand-build the expected action from the sequence gap. |
| 2 | One action absent or two emitted with only the first logged | Strict fails. Existing check succeeds with explicit prefix and missing count. |
| 3 | Extra, reordered, changed ticker or changed action, or a logged timestamp preceding its trigger | No exact pass, panic or unsigned wrap. Verify diagnostic for each. |
| 4 | Strategy finishes before the final logged action | Strict consumes the action without another decision. A duplicate after it fails. |
| 5 | Empty file, malformed trailing event, incomplete final line, missing gzip trailer, complete compressed equivalent | Strict rejects the first four and accepts the last. Plain replay and live tailer tests stay green. |
| 6 | Both flags together, misspelled strict flag, same log twice | Invalid selections fail before reading. Identical valid input gives identical action lines. |

Run `cargo test --locked --offline --test replay_actions`,
`cargo test --locked --offline --bin hft` and the shared checks. Return the
old misleading prefix output, strict and compatibility examples, CLI exit
codes and the distinction between replay parity and delivery. Platform adds
the approved command to README on integration.

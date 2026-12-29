# 001: State machines depend only on recorded events

**Status:** Accepted, in use since November 2026.

## Problem

Trading bugs often depend on timing. If a live session cannot be rerun exactly, a
wrong decision is hard to explain and a fix is hard to prove.

## Decision

Everything that happens is appended to a log. `sm.rs` and `lab/sim.rs` read only
events and recorded settings. They use the event's timestamp as "now", and never
read the clock, the network, or randomness. They return actions or intents and do
not carry them out.

## Why

- Live and replay run the same code, so replay can check the live run.
- Many settings can be compared fairly on identical data.
- Tests need no network, credentials, or waiting.

## Alternatives

- **Let the state machine send orders directly** (reconstructed). Simpler and faster, but replay
  would then have to imitate the network.
- **Pass events through memory instead of a file.** Faster. Deferred: the file
  costs about 0.15–0.35 ms per hop (measured on macOS) and is easy to inspect. The
  `EventReader` and `EventWriter` traits leave room to change it.

## Consequences

- New inputs, including settings, must be recorded or replay will differ.
- Use ordered collections, and define what happens when timestamps are equal.
- `replay --check-actions` accepts a logged *prefix* of the actions, because a live
  run can stop before logging the last ones. It does not prove every action was sent.
- Offline merging by timestamp may not match the order a live multi-feed system
  would see. Live paper mode must record the order it actually used (P-10).

## Revisit when

Measurements show the file hop limits a real goal. Change the transport and keep
the rule.

**Sources:** [PLAN.md](../../PLAN.md) ground rules, `src/sm.rs`, `src/queue.rs`,
[backlog](../PLATFORM_BACKLOG.md) P-10.

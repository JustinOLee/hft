# P-01b — Outdated Polymarket updates never change a book

**Claude handoff approval — APPROVED.** The user approved building this fix on 2026-12-31 and
merging it after the Claude PM's final review.

P0 · Rust simulation, Opus · Branch `claude/p01b-pm-sequence`, on top of P-05d.
Owns `src/lab/sim.rs`, `src/lab/pmbook.rs`, `src/lab/audit.rs` and a new `tests/pm_sequence.rs`.

**Existing solutions:** the venue documents the recovery steps. NautilusTrader's Polymarket adapter does the
same check. BUILD: it is a few lines in our own book.

## Problem

Each Polymarket `book` message and each entry of a `price_change` carries `epoch` and `seq`. The
lab ignores both. In the retained 15-minute recording 272 entries were not newer than the book
already held. Applying them made the session's only crossed book. Skipping them removes it.

Measured there, per token, entry by entry in message order: 1,020,468 changes were exactly the
last number plus one, 272 were equal or lower, none skipped ahead. The first newer change after
every one of 7,436 snapshots was the snapshot's number plus one.

## Contract

- Track the last `(epoch, seq)` per token, updated entry by entry, also inside one message.
- **Older or equal, same epoch:** ignore the change. Count it as `outdated_updates`.
- **Exactly one more:** apply.
- **More than one ahead, or a different epoch:** the book is no longer trustworthy. Reset it and drop
  that market's orders as a crossed book does today, classified by P-05d's counters. Count it
  once as `sequence_gaps`. Ignore later changes until a snapshot, as `ignored_deltas`.
- **Snapshot:** accept it on an untrusted book. On a trusted book in the same epoch, ignore one with a
  lower number (count as outdated). Otherwise accept it. A snapshot in a new epoch is accepted.
- **No numbers:** recordings from before mid-December 2026 lack them, and a snapshot may omit them.
  Such entries behave as today. After a snapshot without a number, the first numbered change
  sets the starting point. Count changes applied without a check as `unsequenced_updates`.
- Malformed numbers are malformed input and abort, like other bad fields. `seq` is a string of digits.
- Used-depth memory (P-05a) must behave as for any other book reset.
- New counters go in audit JSON and in the text row before `maker_queue=`, which stays last.
  Keep `research/sweep.py` working without editing it.

## Acceptance checks

| ID | Case | Evidence |
| --- | --- | --- |
| 1 | Snapshot 10, then changes 9, 10, 11 | Only 11 applied, two outdated. Fails on the old code |
| 2 | Snapshot 10, change 12, change 13, snapshot 13, change 14 | One gap, one ignored delta, orders dropped once, book trusted again |
| 3 | New epoch in a change; new epoch in a snapshot | First resets the book, second is accepted |
| 4 | Several entries for one token in one message, including an outdated one in the middle | Entry-by-entry result |
| 5 | Up and Down share a number | Neither blocks the other |
| 6 | No numbers at all, and a snapshot without one | Same results as before this change, plus the count |
| 7 | Reconnect | Numbers from the old connection never reject the new snapshot |
| 8 | Retained recording, old and new code, several configurations | Zero crossed books, zero gaps, every changed total explained |

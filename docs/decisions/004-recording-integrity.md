# 004: Recordings are kept unmodified and must show their gaps

**Status:** Accepted as a principle. Sequence numbers, end markers, and
`lab audit` are in PR #2 and not merged.

## Problem

A recording can be cut off, missing a feed, or damaged, and still produce a neat
results table. Live market data also cannot be recorded again later.

## Decision

- Store each message as received, with local receive time. Never edit an original.
- New lab recordings number every event and end with a marker (PR #2).
- Replay refuses damaged input by default. Reading only the good beginning of a
  cut-off file must be requested explicitly and labelled incomplete.
- Older recordings stay readable, labelled as unverified.
- Record file hashes, settings, and code version with a result.

## Why

Raw messages allow new questions and parser fixes later. Explicit markers separate
"nothing happened" from "we stopped recording".

## Alternatives

- **Store only parsed values** (reconstructed). Smaller, but parser mistakes become permanent.
- **Quietly read as far as possible.** This is `main` today. It is convenient, but
  hides missing data.
- **Reject every incomplete file.** This is PR #2 as submitted. Review found it
  makes recordings stopped with Ctrl-C unusable, so an opt-in recovery is required.

## Consequences

- Raw files are large, so compress them and plan retention *before* a long capture.
- Recordings stay out of Git and have no automatic backup. The BRTI pilot's
  recordings were deleted, so its results can no longer be rechecked.
- Sequence numbers prove the recorder's file is complete. They do not prove the
  exchange delivered every message.

## Revisit when

Storage cost or read speed blocks a chosen study. Keep a lossless path to the
original messages.

**Sources:** `src/eventlog.rs`, `src/tail.rs`, [backlog](../PLATFORM_BACKLOG.md)
P-06, PR #2 and its review.

# 004: Recordings are kept unmodified and must show their gaps

**Status:** Accepted, in use for lab recordings (added in PR #2). Core and BRTI logs
have no sequence numbers of their own. BRTI files are gzip with a checked trailer, and
their reader checks Kalshi's own sequence numbers.

## Problem

A recording can be cut off, missing a feed, or damaged, and still produce a neat
results table. Live market data also cannot be recorded again later.

## Decision

- Store each message as received, with local receive time. Never edit an original.
- New lab recordings number every event and end with a marker.
- Replay refuses damaged input by default. Reading only the good beginning of a
  cut-off file must be requested explicitly and labelled incomplete.
- Older recordings stay readable, labelled as unverified.
- Record file hashes, settings, and code version with a result.

## Why

Raw messages allow new questions and parser fixes later. Explicit markers separate
"nothing happened" from "we stopped recording".

## Alternatives

- **Store only parsed values** (reconstructed). Smaller, but parser mistakes become permanent.
- **Quietly read as far as possible.** The original behaviour. Convenient, but it
  hides missing data.
- **Reject every incomplete file.** PR #2 first did this. Review found it made
  recordings stopped with Ctrl-C unusable, so Ctrl-C now finishes the files and
  `--allow-incomplete` recovers older ones.
- **Keep replaying the other feeds after one is cut.** Rejected: decisions would
  rely on a feed that has silently stopped. All feeds stop at the first cut.

## Consequences

- Raw files are large, so compress them and plan retention *before* a long capture.
- Recordings stay out of Git and have no automatic backup. The BRTI pilot's
  recordings were deleted, so its results can no longer be rechecked.
- After a cut, later official results are not used either. Those markets are
  estimated or left unsettled.
- Sequence numbers prove the recorder's file is complete. They do not prove the
  exchange delivered every message.

## Revisit when

Storage cost or read speed blocks a chosen study. Keep a lossless path to the
original messages.

**Sources:** `src/eventlog.rs`, `src/tail.rs`, [backlog](../PLATFORM_BACKLOG.md)
P-06, PR #2 and its review.

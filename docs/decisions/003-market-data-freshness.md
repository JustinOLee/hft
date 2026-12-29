# 003: Untrusted market data is excluded, not reused

**Status:** Accepted. The core does this on `main`. In the lab, per-exchange price
freshness is on `main`; book checks are in PR #2 and not merged.

## Problem

Old data looks normal. In one recording both Bitcoin feeds went silent without
disconnecting. In a separate bug, a live Kraken feed made a dead Coinbase price
look fresh.

## Decision

Treat these as four separate questions:

1. Is the connection alive? A ping reply shows this and nothing more.
2. Is the price recent? Track this per source. An average is only as fresh as its
   oldest input.
3. Is the book valid? It needs a snapshot, and becomes invalid after a sequence
   gap or disconnect.
4. Is the outcome known? See [005](005-settlement-assumptions.md).

If data fails a check, make no decision with it. Count and report what was skipped.
A quiet book on a healthy connection remains valid: no change is not an error.

## Why

A missed opportunity in a simulation is visible and cheap. A decision based on a
frozen price produces a believable, wrong result.

## Alternatives

- **Carry the last value forward.** Rejected: this hid a real outage.
- **Expire books by age.** Rejected for books, because quiet markets are normal.
  Spot prices do expire (`max_spot_age_ms`), because those feeds update constantly.
- **Stop the whole run on any bad book.** PR #2 does this for crossed books. Review
  asked for the affected book to be excluded until its next snapshot instead.

## Consequences

- Results cover fewer moments, so compare strategies only under the same rules.
- PR #2 removes simulated resting orders during a gap. Real orders would stay
  exposed, so maker results can look too good. Always read the dropped-order count.

## Revisit when

A study needs to keep going with one source missing. Make that an explicit,
reported setting.

**Sources:** [RESEARCH.md](../RESEARCH.md) session s2, `src/sm.rs` `on_close`,
`src/lab/sim.rs`, [backlog](../PLATFORM_BACKLOG.md) P-01, PR #2.

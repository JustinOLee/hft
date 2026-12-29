# Decision records

Each record explains one engineering choice that would be costly to rediscover or
reverse. Read the ones your ticket names, not all of them.

| # | Decision | Status |
| --- | --- | --- |
| [001](001-deterministic-event-replay.md) | State machines depend only on recorded events | Accepted, in use |
| [002](002-rust-and-python-responsibilities.md) | Rust runs the event path; Python does research | Accepted, in use |
| [003](003-market-data-freshness.md) | Untrusted market data is excluded, not reused | Accepted; lab part in PR #2 |
| [004](004-recording-integrity.md) | Recordings are kept unmodified and must show their gaps | Accepted; checks in PR #2 |
| [005](005-settlement-assumptions.md) | Settlement rules are tested assumptions | Accepted, evidence still open |

Records 001–005 were written on 2026-12-29 from code, tickets, and research notes.
Alternatives marked "reconstructed" are reasonable options that no source shows
being discussed at the time.

## Adding or changing one

Add a record when a choice affects several modules or teams, or when someone is
likely to reopen it. Ordinary implementation details belong in the ticket or code.

Use the next number and these headings: Status, Problem, Decision, Why,
Alternatives, Consequences, Revisit when. Keep it to about a page. The manager who
owns the area approves it ([roles](../ROLES.md)).

To reverse a decision, write a new record and mark the old one "Replaced by NNN".
Do not rewrite the old reasoning.

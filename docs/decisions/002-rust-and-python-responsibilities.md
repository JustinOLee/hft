# 002: Rust runs the event path; Python does research

**Status:** Accepted, in use.

## Problem

The project needs exact, repeatable event processing as well as quick exploration
of historical data. One language is awkward for both.

## Decision

- **Rust** owns connections, recording, replay, books, simulation, and anything
  that could place an order.
- **Python** (`research/`, `quant/`) owns historical downloads, statistics, and
  independent reference calculations.
- They exchange files: logs and CSV. Neither calls the other as a library.

## Why

- Rust's types and integer units catch mistakes in the part where they cost most.
- Python makes one-off analysis cheap to write and discard.
- Two separate implementations can check each other. Quantitative Research used an
  independent calculation to confirm an error in the BRTI projection.

## Alternatives

No formal comparison was recorded. The backlog explicitly keeps this split and
rules out a general rewrite, new services, or a database for the first milestone.

## Consequences

- Logic needed on both sides may be written twice. Test both against expected
  values worked out independently.
- File formats are contracts. `research/sweep.py` reads the versioned
  `backtest --json` result and checks all of it (P-08a, P-08b).
- Python code must not become a second trading path.

## Revisit when

Research needs data too large for CSV, or the same model must be kept in step in
both languages.

**Sources:** [AGENTS.md](../../AGENTS.md), [backlog](../PLATFORM_BACKLOG.md)
"Recommended destination" and P-08, QR-001 on `codex/qr-001`.

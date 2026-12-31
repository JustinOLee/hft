# P-13a — Explain one market in plain text

**Approved** in the [sprint plan](../SPRINT_VISION.md). The PM reviews and merges.

P1 · Rust CLI, Sonnet · Branch `claude/p13a-explain` · After P-08a and P-13t.
Owns new `src/lab/explain.rs`, `src/lab/mod.rs` and `tests/explain.rs`.

**Prior art:** HFTENGINE replays fills visually. BUILD a text report first: smaller, testable, and it covers orders that never filled.

**Built 2026-12-31.** The PM ran 20 config and market pairs on the retained recording: every total and fill count matched the JSON result.
Two differences from the example below: a trade's full size isn't shown, because the record doesn't hold it, and only the chosen market is traded.

## Outcome

`hft lab explain [--allow-incomplete] DIR CONFIG --market START [--order N]` replays a recording and prints, for one
market: how it settled, what was excluded and why, and one short paragraph per order in time order. Example:

    Order 14  bid 5.00 Up at 0.40
      sent 12:01:03.100, live 12:01:03.200 with 4.00 ahead
      trade of 5.00: 4.00 went to the queue, 1.00 to us
      cancelled 12:01:09.200 with 4.00 unfilled

- Read only P-13t's record. No second copy of any order rule.
- Every `Rejected` and `Ended` reason has a plain sentence. Adding a reason without one must not compile.
- UTC times to the millisecond, shares to two decimals.
- Unknown market or order: exit with an error that lists what exists. No orders: say so.
- `--predict` prints the same history up to the moment an order goes live, then stops, so a learner can guess the result first.

**Notes from P-13t.** Turn the record on with `Sim::record_orders`, read it with `Sim::finish_with_orders`, and remove the `allow(dead_code)`
lines. The report's `late_orders` counts takers only, and includes takers that end with `EndOfData`. A strategy can make
thousands of orders per market, so runs of refused orders with the same reason may share one line that gives their count.

## Acceptance checks

1. The demo recording's output matches a hand-checked file.
2. One case per ending reason.
3. Totals printed for a market equal P-08a's JSON for the same market range.
4. Errors for a bad market, bad order and damaged recording.

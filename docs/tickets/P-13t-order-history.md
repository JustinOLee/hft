# P-13t — A record of what happened to every order

**Approved** in the [sprint plan](../SPRINT_VISION.md). The PM reviews and merges.

P1 · Rust simulation, Opus · Branch `claude/p13t-order-history` · After P-01b.
Owns `src/lab/sim.rs`, `src/lab/paper.rs`, new `src/lab/trace.rs`, `tests/trace.rs` and one `mod` line in `src/lab/mod.rs`.

**Prior art:** HFTENGINE and outcometick show queue position and fills per order. Neither explains rejected
orders. BORROW the idea, BUILD the record: it follows our own order rules.

**Built 2026-12-31,** with four changes to the contract below, accepted by the PM:

- `Trimmed` (new size, reason) records an order cut before it was sent. `Ended` can also be `OutOfCash`.
- `Fill` holds the ledger's average price and fee in dollars, because one taker can buy at several prices.
- Refused orders get a number too. No report shows these numbers.
- Tests are in `sim.rs`: nothing outside the crate can reach the record until P-13a.

**PM check:** a separate script checked 13,065 orders from 24 configs, on the retained recording and on a copy with lost connections, removed updates
and silent prices. Every order added up and matched the report. No order there ended late or at market close, so those two rest on synthetic tests.

## Problem

`Fill` has no order ID and does not say whether it was a taker or maker fill. Post-only rejections, cancels and bids
still open at market close leave no trace. Nobody can answer "why didn't this bid fill?"

## Contract

An optional list, off by default, of
`OrderEvent { ts_ns, order, window, outcome, maker, price_ticks, kind }`. `order` is the simulator's existing sequence number.

| Kind | Holds |
| --- | --- |
| `Decided` | hundredths wanted, model probability of Up |
| `Live` | hundredths ahead of us |
| `Rejected` | reason |
| `Queue` | new hundredths ahead, cause |
| `Fill` | hundredths, price, fee, cause (offer or trade) |
| `CancelSent` | when it will arrive |
| `Ended` | reason (filled, rejected, cancelled, market closed, late, data gap, crossed book, end of data), hundredths left |

- Every decided order gets exactly one `Ended`, and it is the order's last event.
- Integer hundredths and ticks. Times are the simulator's own, never the clock.
- Results are identical with the record on or off. When off, it costs no memory per order.
- Orders trimmed or refused for lack of budget are recorded too.

## Acceptance checks

| ID | Case | Evidence |
| --- | --- | --- |
| 1 | One order for each `Ended` reason | Expected list written by hand |
| 2 | Partial fills from a trade and an offer | Two fills with causes; hundredths add up |
| 3 | A bid moving up a queue | Each `Queue` step matches a hand calculation |
| 4 | Random sessions | One `Ended` per order; fills equal the paper ledger's in count, size, price and fee |
| 5 | Record on and off, retained recording and random sessions | Identical reports |

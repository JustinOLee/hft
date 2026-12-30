# P-04a — Settle when results arrive, and count orders already on the way

Manager and specialist: Platform Engineering Manager; simulation accounting specialist.
Status: **blocked on P-03a**, which changes the same files. Do not start.
Branch: `claude/p04a-ledger`, integrating after P-03a.
Owned files when started: `src/lab/{sim,paper,strategy}.rs` and a new `tests/ledger.rs`.
Offline only. Update this ticket's symbol names against the merged P-03a code first.

## Objective

Two accounting errors make paper results unrealistic:

1. **Late settlement.** Everything is paid out in `finish`, so a long run cannot
   reuse winnings, and a small budget runs out too early.
2. **Forgotten orders.** Strategies compute room as `max_shares − held`. Orders sent
   but not yet filled are not counted, so several can be on the way at once and
   together exceed the limit.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Known limits". Decisions 001, 003 and 005.
2. P-03a: market statuses and the cash identity, which must keep holding.
3. `sim.rs`: `evaluate`, `fill_due_orders`, `apply_maker_fills`, `discard_orders`.
   `paper.rs`: `buy`, `fill_maker`, `settle`. `strategy.rs`: `View`, `max_shares`.

## Required behaviour

- Pay out when the first official `resolution` event is processed, never earlier and
  never at the market's scheduled end. The decision must not use later information.
- If a conflicting result follows, do not pay again or take money back. Mark the
  market conflicting, exclude it from official profit, and report the cash already
  paid. Extend the P-03a identity with that amount.
- Estimated results still settle only at the end of the run.
- Possible holdings = shares held + pending taker shares + resting maker shares that
  can still fill, including orders whose cancel has not arrived. These never exceed
  `max_shares` per outcome and market. The simulator enforces this, whatever the
  strategy asks, and trims and counts the excess.
- Reserve cash for orders on the way at limit price plus fee. Release it when an
  order fills for less, expires, is canceled, or is dropped.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | Budget covers one trade; market A resolves before market B trades | B can be bought with A's payout |
| AC2 | The same, but A resolves after B's decision | B cannot be bought |
| AC3 | Duplicate agreeing results | Paid once |
| AC4 | A conflicting result after payout | No second payout; reported; identity holds |
| AC5 | Latency longer than several evaluations | Holdings never exceed `max_shares`; trimmed shares counted |
| AC6 | A maker order replaced while its cancel is on the way | Old and new together stay within the limit |
| AC7 | Partial fill, expiry, cancel, and an order dropped in a data gap | Reserved cash returns exactly; it is zero at the end of the run |
| AC8 | A random but seeded sequence of synthetic events | Cash never negative, reserved never negative, identity holds after every event |
| AC9 | `lab/demo` | Still +4.88 with one fill |

Work out expected values by hand. AC1 and AC5 must fail on the P-03a baseline.

Excluded: used-up book depth and queue position (P-05), and exact integer money, which
needs its own ticket because it touches every fill calculation.

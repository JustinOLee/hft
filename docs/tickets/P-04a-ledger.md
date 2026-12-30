# P-04a — Settle when results arrive, and count orders already on the way

Manager and specialist: Platform Engineering Manager; simulation accounting specialist.
Status: done 2026-12-30. Dependency integrated: P-03a (`claude/sprint-results` at `f4cac6b`).
Branch: `claude/p04a-ledger`, integrating into `claude/sprint-results`.
Owned files: `src/lab/{sim,paper,strategy,audit}.rs` and a new `tests/ledger.rs`.
Read-only: everything else, including `tests/outcomes.rs`, whose expectations must
still pass unchanged. Offline only: no network, credentials, or recordings.
Report documentation changes in the handoff.

## Objective

Two accounting errors make paper results unrealistic:

1. **Late settlement.** Everything is paid out in `finish`, so a long run cannot
   reuse winnings, and a small budget runs out too early.
2. **Forgotten orders.** Strategies compute room as `max_shares − held`. Orders sent
   but not yet filled are not counted, so several can be on the way at once and
   together exceed the limit.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Known limits". Decisions 001, 003 and 005.
2. P-03a "Definitions": market statuses and the cash identity.
3. `sim.rs`: `Window::status`, the `resolution` arm of `update_parsed`, `evaluate`,
   `fill_due_orders`, `apply_maker_fills`, `discard_orders`, `finish`, `Report`.
   `paper.rs`: `buy`, `fill_maker`, `settle`. `strategy.rs`: `View`, `max_shares`.

## Required behaviour

- Pay out when the first official `resolution` event is processed, never earlier and
  never at the market's scheduled end. The decision must not use later information.
- If a conflicting result follows, do not pay again or take money back. The market
  becomes conflicting: remove its profit from `pnl`, count its full cost in
  `open_cost` as P-03a does, and report the cash already paid as `conflict_paid`.
  At the end of a run:
  `final cash = budget + pnl + est_pnl - open_cost + conflict_paid`.
- During a run: `cash + cost of unsettled shares = budget + profit of settled markets`.
- Shares bought after their market's result was already processed settle at the end
  of the run, as today. `tests/outcomes.rs` contains such a case.
- Estimated results still settle only at the end of the run.
- Possible holdings = shares held + pending taker shares + resting maker shares that
  can still fill, including orders whose cancel has not arrived. These never exceed
  `max_shares` per outcome and market. The simulator enforces this, whatever the
  strategy asks, and trims and counts the excess.
- Reserve cash for every unfilled order at its worst possible cost per share, fee
  included, at any price up to its limit. A new order may use only unreserved cash.
  Release it when an order fills for less, expires, is canceled, or is dropped.
- Strategies must see enough to avoid asking twice. Today `always_up` sends another
  order at every evaluation until the first one fills.
- Append `trimmed_shares` and `conflict_paid` to the result row as `name=value`, and
  add them to the audit. Keep every existing column and field.

## Known traps

- Computing reserved cash and possible holdings from the live orders is safer than
  adding and subtracting: floating-point totals drift and never return to exactly 0.
- A maker decision cancels the old order and sends its replacement together, but the
  old one can still fill until the cancel arrives. Both count. When `shares` is more
  than half of `max_shares`, or evaluations are faster than the latency, this shrinks
  or skips some quotes. That is correct here. Do not change the cancel-and-replace
  policy; describe the effect in the handoff.
- A post-only rejection and a book cross both set `remaining` to 0; release both.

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
| AC9 | `lab/demo`, `tests/outcomes.rs`, `tests/recovery.rs` | Unchanged and passing; the demo is still +4.88 with one fill |
| AC10 | The same session replayed twice | Identical output |

Work out expected values by hand. AC1 and AC5 must fail on the P-03a baseline.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p 'test_*.py'`,
`git diff --check`. Return one focused commit, a pass/fail line for each AC, your
decisions, and docs that are now wrong. Compare every config in `lab/configs/` on
synthetic data before and after, and explain each difference.

Excluded: used-up book depth and queue position (P-05), and exact integer money, which
needs its own ticket because it touches every fill calculation.

## Outcome, 2026-12-30

Specialist commit `e1236b8`. All criteria pass, including 60 random sessions of 3,000 events checked after every
event. Paid-out shares still count toward `max_shares`. Maker quotes near the limit
shrink or are skipped until the old quote's cancel arrives. Reserving at the limit
price is strict: `always_up` needs about $9.90 free for 10 shares.

# P-05a — Paper orders use up the depth they buy

Manager and specialist: Platform Engineering Manager (Claude); simulation specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependencies integrated: P-01, P-04a.
Branch: `claude/p05a-depth`, integrating into `claude/sprint-fills`.
Owned files: `src/lab/{sim,paper,pmbook,audit}.rs` and a new `tests/depth.rs`.
Read-only: everything else, including the existing files in `tests/`, whose expectations
must pass unchanged. Offline only: no network, credentials, or recordings.

## Objective

A paper order does not change the recorded book, so the same shares can be bought again
and again. Example: Up is offered at 40c, 10 shares, and nothing else changes. Three
orders for 10 shares one second apart fill 30 shares today. Only 10 were ever for sale.
This makes any strategy that repeats a trade look better than it is.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Units", "Rules to preserve". Decisions 001, 003.
2. `sim.rs`: `fill_due_orders`, `check_book_crosses`, `evaluate`, `invalidate`,
   `exclude_if_crossed`, `on_polymarket`. `paper.rs`: `buy`. All of `pmbook.rs`.
3. Nearest tests: `tests/ledger.rs`, and `buys_cheap_up_and_settles` in `sim.rs`.

## Required behaviour

- For each market, outcome and ask price, remember how many shares we have taken.
  Available shares = recorded size − taken, never below zero.
- Refresh policy, chosen to be conservative and simple. When the recorded size of a
  level becomes `s`, by change or snapshot: `taken = min(taken, s)`. When the level
  disappears, `taken = 0`. So growth adds only the new shares, a shrinking level is
  assumed to have lost other people's shares first, and a level that vanished and
  returned is new.
- `taken` survives a disconnect or crossed-book reset. The next snapshot applies the
  same rule. A gap must not hand back shares we already bought.
- Taker fills and maker fills caused by a crossing ask draw on the same available depth,
  in the order they happen. Two resting bids must not both use the same crossing ask.
  The post-only check also uses available depth. Keep the rule that a maker order is
  finished after a cross.
- Maker fills caused by trade prints do not take ask depth. Do not change them.
- Strategies see available depth (`View` ask and ask size), because after a real purchase
  those shares would be gone. A fully used level is skipped to the next one.
- The market midpoint used for forecast scores, the crossed-book check, and every column
  of the CSV export stay on the recorded book.
- Append `depth_blocked=` to the result row and the audit: shares a taker order wanted,
  at a price within its limit, and missed only because we had already taken them. Shares
  missed for lack of cash do not count. Keep every existing column and field.

## Constraints

Prices are ticks of $0.001, sizes are decimal strings read as floats, and `buy` trades
whole hundredths of a share. Float residue must not leave a sliver that can be bought.
The result must depend only on events and configuration.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | 10 shares at 40c, three 10-share orders, unchanged book | 10 shares filled in total, `depth_blocked=20.00` |
| AC2 | The level grows from 10 to 25 after we took 10 | 15 more can be bought |
| AC3 | The level shrinks from 100 to 50 after we took 30 | 20 more can be bought |
| AC4 | The level disappears and returns with 10 | 10 more can be bought |
| AC5 | A disconnect, then a snapshot with the same level | Shares already taken stay taken |
| AC6 | First level used up, a second level within the limit | The next order fills at the second level, and the strategy sees that price |
| AC7 | Two resting bids and one crossing ask of 10 | At most 10 shares filled between them |
| AC8 | Up and Down, and two markets, at the same price | Tracked separately |
| AC9 | Seeded random events with an independent reference count | Never more shares taken from a level than its history allows |
| AC10 | `tests/`, `lab/demo`, and two identical runs | Existing expectations unchanged (demo +4.88, one fill); identical output |

Work out expected values by hand. AC1 and AC7 must fail on the starting commit; show it.

## Verification and handoff

`cargo test --locked --offline` and `git diff --check`. Run every config in
`lab/configs/` on synthetic data before and after, and explain each difference. Return one
focused commit, pass/fail per AC with evidence, decisions, limits, and docs now wrong.

Excluded: when orders arrive (P-05b), place in line for resting orders (P-05c), any
effect of our orders on other traders, and changes to strategies.

## Outcome, 2026-12-30

Specialist commit `10bae78`. All criteria pass. Taken shares are whole hundredths and
survive a reset. The refresh rule runs only after a message passes the crossed-book check.
Levels under 0.01 shares are skipped. The manager reran the combined suite and confirmed
that 12 tests fail if taken shares are ignored. On one synthetic session `fair_value`
fell from +128.81 to +118.29, which shows the direction, not a real-world size.

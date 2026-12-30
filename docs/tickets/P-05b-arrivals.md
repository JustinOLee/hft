# P-05b — Simulated orders arrive at their own time

Manager and specialist: Platform Engineering Manager (Claude); simulation specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependency integrated: P-05a.
Branch: `claude/p05b-arrivals`, integrating into `claude/sprint-fills`.
Owned files: `src/lab/{sim,audit}.rs`, and a new `tests/arrivals.rs`.
Read-only: everything else, including existing files in `tests/`, whose expectations must
pass unchanged. Offline only: no network, credentials, or recordings.

## Objective

An order sent at time `t` reaches the exchange at `due = t + latency_ms`. Today it is
handled when the next recorded event comes along, using that event's time. With nothing
recorded in between, the book at `due` is known exactly, so the result should not depend
on what the next event is. Today it does. An order due at 1000.6 s is:

- lost if the next event is a disconnect at 1003 s, although it arrived 2.4 s earlier;
- lost if the next event comes after the market closes, although it arrived before;
- lost if the next event shows a stale spot price, although spot was fresh at 1000.6;
- recorded with the wrong fill time otherwise.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Rules to preserve". Decisions 001 and 003.
2. `sim.rs`: `update_parsed`, `fill_due_orders`, `check_book_crosses`, `Resting`,
   `Pending`, `evaluate`, `discard_orders`, `fresh_spot`, `coming`, `reserved`.
3. Tests `disconnect_beats_arrival...`, `arrival_uses_valid_pre_event_depth`,
   `pongs_do_not_refresh_spot...` in `sim.rs`; `tests/ledger.rs`; `tests/depth.rs`.

## Required behaviour

- Before an event at `now` changes anything, handle every arrival with `due < now`, in
  time order, each at its own `due`: spot age, market close, and the fill's timestamp all
  use `due`. The book, spot, cash and results are those left by earlier events.
- Then ties, `due == now`. Keep today's rules: a disconnect or feed error at `now` beats
  the arrival; any other event at `now` is applied after it.
- An arrival is a taker reaching the book, a resting order going live with its post-only
  check, or a cancel taking effect. One ordered timeline covers all three. At the same
  instant: cancels first, then new orders in the order the strategy listed them. So a
  taker and a post-only order arriving together see each other's use of depth (P-05a).
- At `due`, an order is dropped as today if spot is older than `max_spot_age_ms`, or a
  book it needs is missing. A taker with `due` at or after the market's end is too late.
- Resting orders still disappear when spot becomes stale, a book is lost, or the market
  ends. Trades and offers can fill a resting order only from going live until, not
  including, its cancel or the end of its market.
- Count takers that never arrive in time, or are still on the way when the data ends, as
  `late_orders=`, appended to the result row and the audit. Data that ends does not prove
  the order would have failed, so never fill it.
- Cash reserved for an order is released when it is resolved, before the next arrival.
- Do not change when strategies are asked: evaluations still happen on events. Document
  that a quiet period delays decisions, but no longer delays arrivals.
- Keep `latency_ms: 0` working: such an order arrives at the time of its decision, before
  the next event, on the book the strategy saw.

## Existing test to change

`pongs_do_not_refresh_spot_or_invalidate_quiet_books` expects an order due while spot was
fresh to be dropped by a later stale-spot event. That is the defect. Correct that
expectation, keep what the test protects (pongs do not refresh spot; quiet books stay
valid), and explain it. If any other existing expectation fails, stop and ask before
editing it.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | Due 1000.6; next event is a disconnect at 1003 | Filled at 1000.6 |
| AC2 | Due 1000.6; disconnect at exactly 1000.6 | Dropped, as today |
| AC3 | Due just before the end; next event after the end | Filled. Due exactly at the end: late |
| AC4 | Due while spot is fresh; next event after it went stale, and the reverse | Filled; dropped |
| AC5 | A quiet period split by harmless extra events (pongs, timers) | Same fills, times, money and counters other than evaluations, whatever the split |
| AC6 | Taker and post-only maker due together for one level, in both list orders | Depth used in list order; hand-computed |
| AC7 | A replaced maker; a trade just before, at, and after its cancel | Only the first fills the old order |
| AC8 | Orders still on the way at the end of the data | `late_orders` counts them; no fill; no cash reserved |
| AC9 | Up and Down legs due together, only one fillable | One fill, one open position, cash correct |
| AC10 | Seeded random sessions, with extra harmless events inserted when evaluations are fixed | Identical fills with and without them; P-04a identities hold |
| AC11 | `tests/`, `lab/demo`, two identical runs | Pass; demo +4.88 with one fill; identical |

Work out expected values by hand. AC1, AC3 and AC5 must fail on the starting commit.

## Verification and handoff

`cargo test --locked --offline`, `git diff --check`. Compare every config in
`lab/configs/` on synthetic data before and after, and explain each difference. Return one
focused commit, pass/fail per AC with evidence, decisions, limits, and docs now wrong.

Known limit to state: if a feed dies silently, the book stays trusted until the disconnect
is recorded, so an order can fill on it in between.

Excluded: place in line and trade-message double counting (P-05c), random or varying
latency, timer-driven evaluations, and any change to strategies.

## Outcome, 2026-12-30

Specialist commit `452c7d8`. All criteria pass. Cancels, takers and resting orders share
one timeline, and spot going stale and markets closing apply at their own instants. Two
existing tests changed because they expected a later event to undo an arrival, and one
because it required its field to be last in the row. The manager reviewed the change and
reran the combined suite. `late_orders` counts takers only.

On the real 15-minute recording from 2026-12-30, five configs gave the same fills and
profit with the build from before this sprint and with P-05a and P-05b. Its books were
deep compared with 10-share orders. One short session does not show how often the fixes
matter; larger orders and thin books are where to expect it.

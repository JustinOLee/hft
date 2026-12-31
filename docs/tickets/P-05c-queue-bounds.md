# P-05c — Resting orders show a hopeful and a cautious result

Manager and specialist: Platform Engineering Manager (Claude); simulation specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependencies integrated: P-05a, P-05b.
Branch: `claude/p05c-queue`, integrating into `claude/sprint-fills`.
Owned files: `src/lab/{sim,config,audit}.rs`, `research/{sweep,test_sweep}.py`, a new
`lab/configs/maker_back.json`, and a new `tests/queue.rs`.
Read-only: everything else, including existing files in `tests/`, whose expectations must
pass unchanged. Offline only: no network, credentials, or recordings.

## Objective

A resting bid fills as if we were always first in line. In reality other buyers may be
ahead of us, and the recording cannot show our place. So a maker's profit today is a
best case presented as a result. Provide a cautious case as well, and label every maker
result with the case it used.

Example: 50 shares are bid at 40c when our bid for 10 arrives at 40c. A seller sells 30 at
40c. Today we buy 10. Last in line, we buy nothing until those 50 have been filled.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Rules to preserve". Decisions 001 and 003.
2. `sim.rs`: `arrive` (`Arrival::Post`), `on_trade`, `check_book_crosses`, `Resting`.
   `strategy.rs`: `FairValueMaker`, `Intent`. `pmbook.rs`: `taken`, `refresh_taken`.
3. Tests: `takers_makers_and_post_only_share_the_depth`,
   `random_sessions_do_not_depend_on_how_quiet_periods_are_split`, `tests/ledger.rs`.
4. `research/sweep.py`: the maker grid and how it parses rows.

## Required behaviour

New lever `maker_queue`: `"front"` (default, today's place in line) or `"back"`. Any
other value is an error when the config is loaded.

**`"back"`: everyone we can see is ahead of us.**

- When a bid goes live, `ahead` = the recorded bid shares, for that outcome, at our price
  and better. If our price beats every recorded bid, use the size at the best recorded
  bid instead, assuming those buyers would match us. No recorded bids: `ahead` = 0.
- Every share that would fill us today first reduces `ahead`. Only what is left fills us.
  This covers sellers seen in trade messages and offers at or below our bid.
- Cancellations by others never reduce `ahead`. Bids that arrive later do not raise it.
- Each new order starts with its own `ahead`, so replacing a quote loses its place, even at
  the same price. That is realistic. Do not change the cancel-and-replace policy.
- One seller's shares count once. A trade message is shared between our orders as today.
  Shares used up by `ahead` are not available to our other orders from that same trade.
- An offer that stays in the book must not reduce `ahead` again at every message. Count
  only offered shares not counted before, with P-05a's refresh rule: when the crossing
  size falls to `s`, `counted = min(counted, s)`.
- Offered shares used by `ahead` were bought by somebody else in this scenario, but the
  recording still shows them. Do not mark them as taken by us.

**Both cases**

- A cross no longer ends a resting order: after a partial fill the rest stays in line.
  The old rule prevented a second fill from the same offer, which P-05a now does.
  (Changed 2026-12-30: with the old rule, `back` could fill more than `front`.)
- Append `maker_queue=front` or `maker_queue=back` to the result row and the audit, for
  every config. Keep every existing column and field.
- When any maker config runs as `"front"`, the backtest prints one line, away from the
  result table, saying that maker results assume first place in line and naming the lever.
  Check that `sweep.py` and existing tests still parse the output.
- `sweep.py`: the maker grid runs each setting both ways, and the label shows which.

## Facts and limits

- Corrected 2026-12-31: this ticket said that all 5,983 trade messages of a real 15-minute
  recording had different transaction hashes. They are all blank there, so hashes say nothing
  about duplicates. Trade sizes do: they add up to the book decreases that follow them
  ([P-05e](P-05e-late-trades.md)), so no trade was reported twice in that session.
- Neither case is a proven bound. Orders dropped in data gaps, buyers who would react to
  our bid, and hidden information about who trades with us can make reality worse.
  Say "cautious" and "hopeful", not "minimum" and "maximum".

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | The example above, then 30 more sold at 40c | front: 10 at the first trade. back: nothing at the first, 10 at the second |
| AC2 | Our bid is 1c above a best bid of 50; sells of 30, 30 | back: 10 at the second |
| AC3 | Bids at 41c (20) and 40c (30), ours joins at 40c | `ahead` = 50 |
| AC4 | An offer of 30 below our bid repeated in several messages, 50 ahead | back: `ahead` falls by 30 once |
| AC5 | That offer grows to 70 | back: 20 more clear the line, then up to 20 can fill us |
| AC6 | Others cancel; others join; our quote is replaced at the same price | `ahead` unchanged; unchanged; starts again |
| AC7 | Two of our bids and one trade; an Up and a Down bid and one trade | No share counted twice. Hand-computed |
| AC8 | Taker strategies, both settings | Identical results |
| AC9 | Every config in `lab/configs` with `front`; `lab/demo`; `tests/` | Results unchanged except the new field, the note, and orders partly filled by a cross |
| AC10 | Seeded random sessions | back never fills an order more, or earlier, than front does **for the same order and the same history**; P-04a identities hold; harmless extra events change nothing |
| AC11 | A bad value; two identical runs; `sweep.py` with fake output | Clear error; identical; both cases shown |

For AC10, include strict sessions with one live order at a time. Otherwise compare orders with a strategy whose decisions do not depend on fills;
otherwise the two runs drift apart for good reasons. Work out expected values by hand.
AC1 and AC2 must be shown to give the front result on the starting commit.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p 'test_sweep.py'`,
`git diff --check`. Report front and back for the maker configs on synthetic data. Return
one focused commit, pass/fail per AC with evidence, decisions, limits, docs now wrong.

Excluded: estimating our real place in line, orders surviving data gaps, maker rebates,
strategy changes, and any fee change (P-03b).

## Outcome, 2026-12-30

Specialist commit `d214159`. All criteria pass, with AC9 and AC10 as changed during the
work. The manager reviewed the change, reran the combined suite, and broke the
count-once rule on purpose: three tests failed.

**The two totals are not a range.** For a single order, `back` is never ahead of `front`
(600 random sessions). Total profit does not follow: in 8 of 12 synthetic comparisons
`back` made more, because filling later changes what the strategy does next. An earlier
version of this ticket said the truth was likely between the two; that was wrong.

On the real 15-minute recording each maker config had one fill, the same in both cases and
the same as before this ticket. That is too little to compare the cases.

Two existing tests changed, because a partly filled order now stays in line. Limits: an
offer used by the line still blocks a new post-only bid, and shares used ahead of one of
our bids do not shorten the line of another.

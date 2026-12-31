# P-05g — Compare our simulator with an independent one

**Approved** by the user on 2026-12-31 for [outcometick/polymarket-backtest](https://github.com/outcometick/polymarket-backtest), under the
limits below. Part of the [sprint plan](../SPRINT_VISION.md).

P1 · Simulation · Branch `claude/p05g-second-opinion` · After P-13t.
Claude built the experiment. Codex resumed at `bf435c4` (base `c631d30`) for verification and reporting,
with a separate Codex reviewer. Scope includes the offline regression tests in `research/test_crosscheck.py`.

**Prior art:** outcometick (MIT, plain Python, one maintainer) models the market we record. USE as a checker only, never as a dependency.

## Limits on the outside code

- Exact commit `fb1c189` only. No package install; run it from its folder.
- A throwaway folder outside the repository, as a separate user with **no network, no view of the home folder and no keys**. Prove
  each block works first. **If any block can't be enforced, stop.**
- It gets only a copy of the retained recording, converted to its format, and our own strategy files.
- Read any file before running it. Never commit its code or the recording. Delete everything afterwards.

## Question

Given the same orders and the same market data, do both simulators produce the same fills? Every difference is our bug, their bug or a
stated difference in rules.

## Method

1. Write several hundred orders and cancels before seeing any result: takers of different sizes, bids joining the best price, bids at a new
   price, and cancels. Use a fixed seed. Avoid stretches with disconnects, which outcometick does not appear to handle.
2. Match the assumptions: delay, fees and queue rule. List what can't be matched.
3. Run our hand-calculated cases from P-05a, P-05b and P-05c through it first.
4. Run the script through both. Compare each fill's time, price and size. Use P-13t's order history to explain differences.

## Rule, fixed before running

| Result | When |
| --- | --- |
| **Agree** | At least 99% of taker fills match in price and size, and every maker difference has a named cause |
| **Our defect** | A difference traces to our code. Open a ticket with a small test case |
| **Unresolved** | Anything stays unexplained. Then don't rely on maker results from either |

Agreement does not show that either matches real trading: both could share a wrong assumption.

## Deliverables

`docs/tickets/P-05g-second-opinion.md` with the result and a table of differences by cause, and our own scripts in `research/crosscheck/`,
which must run without outcometick's code in the repository.

## Fixed before seeing any fill, 2026-12-31

- **Orders:** `research/crosscheck/orders.py`, seed 20261231, run on the events from `convert.py`. It makes 723 orders:
  383 takers, 340 post-only bids, 340 cancels. The list has SHA-256
  `4d4b13e100e5f931af14da19bef75a456110c249134c718138cf723aae54a929`. About 30% of the wishes became no order, because
  one side of the book was empty 30% of the time (outcome nearly certain).
- **Same settings in both:** 100 ms for orders and cancels, taker fee rate 0.05, maker fee 0, no cash or share limit, the recorder's
  clock in nanoseconds, no outdated updates, no order within 3 s of a reconnect.
- **Maker runs:** ours with `front` and with `back`. Outcometick with its 800 ms trade window off (matched), and on (as shipped).
- **A taker matches** when both fill it or neither does, sizes differ by at most 0.01 share per price level bought (we trade whole
  hundredths) and average prices by at most $0.0001. Exact matches are also counted. The 99% is of takers filled by either side.
- **A maker matches** when it has the same end (filled, rejected or not) and the same fills at the same times, within 0.01 share each.
- **A cause counts** when changing that one rule in `model.py`, a separate small simulator, moves the order's result. `model.py`
  must first give every fill of both simulators. A difference it cannot reproduce is unexplained.

## Result · 2026-12-31

**Failed the 99% agreement test.** Keep the existing lab rules. Treat maker fills from either simulator as
scenarios. This comparison cannot validate them for strategy selection. No difference demonstrated a
violation of [P-05a](P-05a-used-depth.md), [P-05b](P-05b-arrivals.md) or [P-05c](P-05c-queue-bounds.md).

The rule above left one outcome unnamed. We could reproduce the differences, yet the taker agreement rate
was too low. The realism of both models remains unresolved. Nothing here measures real executions.

| Lab queue versus outcometick with its trade window off | Filled by either | Within tolerance | Exact fills | Different orders including rejections |
| --- | ---: | ---: | ---: | ---: |
| Front, takers | 363 | 294 (80.99%) | 275 | 69 |
| Back, takers | 363 | 295 (81.27%) | 276 | 68 |
| Front, makers | 196 | 9 (4.59%) | 5 | 194 |
| Back, makers | 154 | 3 (1.95%) | 3 | 160 |

Of 383 takers, both filled 353 at the same times, only outcometick filled 10 and neither filled 20.
Of 340 makers, 7 front and 9 back differences were rejections versus cancellations with no fill on either
side. These count in the last column only. Exact fills require the same times, sizes within less than
one millionth of a share and prices within less than a billionth of a dollar. Fees are outside the score.

### What changed the fills

Buy 10 shares when 10 are offered. Next the recording shows 25 at that price. The lab still counts the
10 bought, leaving 15. Outcometick lets the next order buy 25. The recording contains no response to
our hypothetical trade. Neither interpretation can be proved from the update.

Each row counts orders once. We switched one rule at a time from the lab setting towards the other
simulator. Where several switches worked separately, the explanation is ambiguous. Where none worked
alone, we tested combinations. A change can affect a later order through earlier fills.

| Smallest change that reproduces the other result | Front | Back |
| --- | ---: | ---: |
| Taker, reset consumed depth on an update | 63 | 63 |
| Taker, reset depth or disable fills from crossing offers, either alone suffices | 5 | 5 |
| Taker, disable crossing offers only | 1 | 0 |
| **All taker differences** | **69** | **68** |
| Maker, disable crossing offers | 40 | 14 |
| Maker, join behind just the displayed size at our price | 36 | 1 |
| Maker, shorten the queue when displayed size falls | 0 | 14 |
| Maker, walk better prices on each trade | 2 | 0 |
| Maker, keep recorded precision | 1 | 0 |
| Maker, either of two single changes works | 4 | 6 |
| Maker, two or more changes required | 111 | 125 |
| **All maker differences** | **194** | **160** |

In one of the five ambiguous takers per queue, a third change also worked (front, initial queue position,
or back, shortening that queue). For ambiguous makers the alternatives were initial position and either
crossing offers (front) or shortening (back). The most common combinations were disabling crossing offers
and shortening the queue, together with changing the initial position for front. Other interactions involve
size precision, subtracting our Up purchases from the Down queue, serving better bids before older bids,
walking the book, and rejecting our own opposing bids that meet. The full comparison prints all smallest
sets. These switches describe simulator behavior, not verified venue rules.

The lab's [order history](P-13t-order-history.md) counted 147 offer fills and 299 trade fills for front,
194 and 12 for back. Outcometick uses trade prints for resting fills. Restoring its 800 ms window changed
139 maker outcomes, including 13 rejection differences without a fill. No taker changed. There were no
message ties with arrivals or cancels. The scripted orders overlap and include large repeat purchases.
The measured disagreement rates apply to this stress test on one 15-minute session.

### Verification and provenance

- All 30 synthetic cases in [cases.py](../../research/crosscheck/cases.py) matched their hand calculations
  under front, back and outcometick with the window off (90 comparisons). The first set of cases preceded the
  recorded run. Additional cases isolate differences found during analysis.
- [model.py](../../research/crosscheck/model.py) reproduced all 723 orders in each of the four settings,
  including fill times, sizes, prices and maker outcomes. It was built to explain both implementations.
  Matching them is a prerequisite for attribution, not independent evidence of realism.
- The original run used `bf435c4` with the then uncommitted experiment scripts, Rust 1.100.1 and Python
  3.12 on ARM64 Linux. The three engine modules matched outcometick
  `fb1c18970fb6b0a922dfd7a5a7f3d78b7477cc09`. After merging main at `0840ba7`, a fresh conversion, order list and both Rust outputs matched byte for byte.
  Review used the saved outside outputs without executing
  outside code again. An independent review recalculated the totals and checked the 90 synthetic results.
- The private 2026-12-30 recording produced 977,849 converted events in four market windows after skipping
  272 outdated updates. The Rust replay reported zero sequence gaps, dropped orders or crossed books.
  SHA-256 of the compressed Polymarket input was
  `7916292c77a05a0471c725398ea192f6720b4878c1612a335f982f774e12a0f1`.
  [Reproduction instructions](../../research/crosscheck/README.md) cover the fixtures and private run.

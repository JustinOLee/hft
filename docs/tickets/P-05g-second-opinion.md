# P-05g — Compare our simulator with an independent one

**Approved** by the user on 2026-12-31 for [outcometick/polymarket-backtest](https://github.com/outcometick/polymarket-backtest), under the
limits below. Part of the [sprint plan](../SPRINT_VISION.md).

P1 · Simulation, Opus · Branch `claude/p05g-second-opinion` · After P-13t.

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

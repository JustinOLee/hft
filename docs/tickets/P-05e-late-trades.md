# P-05e — A trade that happened before our bid cannot fill it

**Claude handoff approval — APPROVED.** The user approved building this fix on 2026-12-31 and
merging it after the Claude PM's final review.

P0 · Rust simulation, Opus · Same branch and owner as P-01b, as a second commit.
Also owns `src/lab/strategy.rs` for one setting and a new `tests/late_trades.rs`.

**Existing solutions:** outcometick/polymarket-backtest (MIT) makes a new order ignore trades for its
first 800 ms. NautilusTrader has the same defect open (#6000). BORROW the waiting-time idea.

## Problem

A trade message can arrive after the book change it caused. If our bid goes live between them, it joins
the already smaller queue, and the late message then counts the trade a second time.

Example: ten shares rest at 40 cents. Six sell and the book shows four. Our bid for five goes live.
The trade message for six arrives. We should fill nothing. `front` fills five and `back` fills two.

The two messages have no shared identifier. Trade messages carry no `seq`, and hashes are blank in
the retained recording. Its trade messages carry the venue's `timestamp` in milliseconds.

## Contract

- Add `late_trade_ms`. While a bid has been live for less than this, a trade message neither fills it nor
  moves it up the queue. A trade exactly at the limit counts.
- Offers in the book that cross our bid still fill it. Only trade messages are affected.
- A trade skipped by one bid is still available to older bids, exactly as if the new bid were absent.
- **Choose the default from data, not taste.** Measure the delay between a book decrease and its trade
  message in the retained recording. Match strictly (same price, same size, no other candidate),
  and show how many matches chance alone would give. Report the distribution. If the data
  cannot separate the two, use 800 and say so.
- Count skipped trades that would have changed a bid as `late_trades_skipped`, in audit JSON and the
  text row before `maker_queue=`. Show the setting in the configuration output.
- State the bias in the module docs: some real fills are missed, so results lean pessimistic. `0` turns the rule off
  and must reproduce the old results exactly.

## Acceptance checks

| ID | Case | Evidence |
| --- | --- | --- |
| 1 | The example above, `front` and `back` | No fill. Fails on the old code |
| 2 | Trade 1 ns before, at and 1 ns after the limit | Skipped, counted, counted |
| 3 | An older and a newer bid, one trade | The older bid's fill does not depend on the newer bid |
| 4 | A crossing offer inside the waiting time | Fills as before |
| 5 | Down buyer hitting our Up bid | Same rule |
| 6 | `late_trade_ms` 0, all existing tests and the retained recording | Identical to P-01b's results |
| 7 | Retained recording with maker strategies | Fills and profit for 0, the default and double the default, for both queues |

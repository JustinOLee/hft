# P-05e — A trade that happened before our bid cannot fill it

**CLOSED, NOT BUILT, 2026-12-31.** The user approved building this fix. The measurement the ticket
asked for found no late trade message, so the Claude PM closed it without code. A setting that is off
by default would be dead code.

P0 · Rust simulation, Opus · Branch `claude/p01b-pm-sequence`, after [P-01b](P-01b-pm-sequence.md).

**Existing solutions:** outcometick/polymarket-backtest (MIT) makes a new order ignore trades for its
first 800 ms. NautilusTrader has the same defect open (#6000).

## The concern

If a trade message arrives after the book change it caused, a bid going live between them joins
the already smaller queue, and the late message then counts the trade a second time.

Example: ten shares rest at 40 cents. Six sell and the book shows four. Our bid for five goes live.
The trade message for six arrives. We should fill nothing. A temporary test confirmed that `front` fills five
and `back` fills two. This still happens if messages come in that order.

## Result

**Method.** Retained 15-minute recording, outdated updates skipped as in P-01b. For each trade
message, find the next decrease at the same token, side and price. Group the trades that share a
decrease and compare their total size with it. For chance, move the trades by 20 to 60 seconds
either way (eight shifts) and match again.

| Measure | Result |
| --- | --- |
| Trades whose group adds up to the decrease after it | 5,983 of 5,983, in 3,922 groups (within 0.0001 share, from rounding) |
| Same venue timestamp on the trade and that decrease | 5,983 of 5,983 |
| Delay from trade to decrease | median 0.02 ms, 90th percentile 0.8 ms, 99th 3.3 ms, longest 6.9 ms |
| Trades with a decrease of exactly their size within 5 ms after | 3,083. By chance: 1 to 6 |
| Trades that came after their own decrease | **0** |

**Why it first looked different.** 2,031 trades also have an equal-size decrease in the 5 seconds
before them, against 231 to 603 by chance. That is more than coincidence, but it is not a late trade:
each of these trades has its own decrease right after it. The earlier one belongs to other activity
at that price, probably orders of common sizes being moved.

**Cost of the 800 ms rule.** The maker replaces its bids every 1,000 ms by default, so it would
ignore trades for most of each bid's life, to prevent something that did not occur.

**Limit.** One 15-minute session, recorded from one place. It does not prove the venue always
sends the trade first.

**Reopen this** if a recording has a trade message whose own decrease came before it. Repeat the
measurement on new recordings before relying on maker results from them.

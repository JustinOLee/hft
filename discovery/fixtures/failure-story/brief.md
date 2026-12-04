# Idea brief: Investigate whether one feed can hide another feed's staleness

Proposed next action: investigate

## 1. Idea and purpose

Investigate freshness accounting in the lab. The purpose is improving correctness
and learning about multi-feed failure handling, not finding a trading signal.

## 2. Source material

[Synthetic failure story](source.txt), [provenance](provenance.md). The example
was inspired by our code review, so it is not independent corroboration. The
speaker's key distinction is "A socket being open isn't evidence of a fresh price."

## 3. What the source actually says

The invented operator reports that updates from B refreshed a shared timestamp
after A stopped producing prices. Reconnecting A removed the symptom. They
propose individual feed timestamps and rejecting an average with stale required
inputs. They explicitly have not tested the effect of heartbeat messages.

## 4. Our interpretation

Connection liveness and usable-price freshness are different properties. A
reconnect alone does not fix shared freshness bookkeeping. Track the time of a
valid price observation per required feed, not just any traffic. That last detail
is our proposed refinement. Heartbeats, malformed updates, and an open silent
socket are distinct cases to investigate, not incidents proven by this story.

## 5. Connection to our project

Inspected [sim.rs](../../../src/lab/sim.rs) at `cfd7ded`: `on_coinbase` and
`on_kraken` both call `on_spot_change`, which assigns `spot_ts = self.now`.
The selected price can still be Coinbase's previous mid even when the new message
came from Kraken. The mean can retain one stale constituent. `evaluate` checks
only the shared timestamp. This is code-level evidence of a relevant path, not
a reproduced incident. No external exchange behavior was checked.

## 6. Smallest useful next step

Construct one deterministic offline event sequence: initialize both prices,
stop A beyond the freshness threshold, and keep updating B. Observe whether
the chosen A price and the mean remain eligible for decisions. Investigate first;
record the observed behavior before deciding on a fix.

## 7. How we would assess it

Compare the silent-A sequence with a control where both feeds remain fresh.
Under an A-only or A+B configuration, B must not make stale A eligible; under a
B-only configuration, fresh B should remain usable. Record timestamps and
decision eligibility rather than P&L. Replaying identical events should reproduce
the observation. An absent reproduction would require revising our explanation.

## 8. Open questions and decisions

2026-12-03: investigation proposed; no fix authorized by this brief. Should a
mean require all configured inputs or explicitly degrade to fewer? What age
threshold is appropriate? Heartbeats and malformed updates are follow-up cases;
they are not needed to expand the first investigation. No trading is involved.

# Idea brief: Learn systems engineering through a replayable trading stack

Proposed next action: discuss

## 1. Idea and purpose

Use an ordered build progression to learn event-driven Rust systems and develop
an inspectable research environment. Learning and improving the system are the
primary purposes; profitable trading is not a completion criterion.

## 2. Source material

[Original text](source.txt), [provenance](provenance.md). The user says this was
copied from a tweet; its author, date, URL, and surrounding discussion are unknown.
The author cautions: "It's unlikely to be immediately remunerative".

## 3. What the source actually says

The author proposes a progression with explicit checkpoints:

1. Record connections and messages with local timestamps, logging outgoing
   events before sending them. Use one networking thread and avoid async initially.
2. Drive book and connection state from that log. Add replay and require exactly
   matching output, using event time instead of reading the clock inside decisions.
3. Return actions from the state machine; log them before execution. Exercise a
   place/cancel round trip and compare replayed actions with the live log.
4. Move networking to a reactor with timer events. Measure packet-to-processing
   delay and wrap file transport behind a queue interface. The author explicitly
   says these latency costs do not matter yet; a faster queue is deferred.
5. Add inventory-limited quoting, then separate tracking, strategy, and execution
   state machines while preserving replay behavior. Pending orders count as state.
6. Add a second venue and maker/taker hedging; inspect fees, fills, disconnects,
   and unnecessary cancellations. A replay dashboard helps investigate behavior.
7. Build a simulator to answer a specific execution question and reconcile it
   with recorded trading. Seed randomness, keep runs repeatable, and avoid spending
   a month seeking perfect simulation before answering the immediate question.
8. Only then develop signal research using captured data and the suggested reading.
   The author distinguishes prediction from a monetizable standalone signal.

The source suggests live trading exercises. Those suggestions are preserved as
source advice and are not authorized work in this brief.

## 4. Our interpretation

The useful mechanism is a sequence of small observable checkpoints: learn to
observe, reproduce, act, recover, and measure before adding complexity. This is
useful even if no strategy earns money. The venue choices and rough line-count
target are examples and estimates, not requirements for our project.

Our proposed addition is an offline demonstration of one failure and its replay.
That changes the source's emphasis on live execution to fit our current learning
and research goals. A broader alternative is following its cross-venue execution
syllabus, but that would require substantially more integration work.

## 5. Connection to our project

Checked against code at `cfd7ded`: [sm.rs](../../../src/sm.rs) accepts events and
returns actions, drops books after disconnects, and tests sequence gaps;
[reactor.rs](../../../src/reactor.rs) provides the network loop;
[queue.rs](../../../src/queue.rs) abstracts event transport;
[lab simulator](../../../src/lab/sim.rs) supports delayed simulated orders.
The existing [adaptation](../../../PLAN.md) already follows much of this sequence.
Do not restart its completed steps. The core and lab have separate state models;
the lab's assumptions and feed invalidation need their own examination.
No live venue behavior or profitability was verified for this brief.

## 6. Smallest useful next step

Discuss one offline replay demonstration: a valid book, a disconnect, and a new
snapshot, showing when the book is usable. Decide whether the core or lab should
be the first target before authorizing implementation.

## 7. How we would assess it

A successful proposed demo reproduces the same transitions and actions on replay,
shows why a disconnected book cannot support decisions, and runs without keys.
It should teach one concept clearly. No trading-profit baseline is needed.
If it requires live orders or a new exchange integration, its scope is too large.

## 8. Open questions and decisions

2026-12-03: illustrative brief reviewed during foundation setup. No implementation
decision recorded. Which subsystem should the demonstration teach? What does the
user want to implement personally? The original author's identity and broader
context remain unknown. Defer faster queues and additional venues until justified.

# Idea brief: An unsupported claim about buying both outcomes

Proposed next action: discuss

## 1. Idea and purpose

Practice separating a promotional profit claim from a testable mechanism. The
source currently lacks enough substance to justify a trading experiment.

## 2. Source material

[Synthetic source](source.txt), [provenance](provenance.md). This is not a real
post. Its invented speaker claims "$12k this weekend" and "buys both sides".
There are no actual dates, markets, wallet records, or fills to investigate.

## 3. What the source actually says

The speaker attributes a profit to an AI bot and buying both outcomes while
others are asleep. They withhold the wallet and promise a guide in exchange for
engagement. They do not describe prices, fees, inventory exposure, or execution.

## 4. Our interpretation

Two possible mechanisms are simultaneous purchases whose combined cost is below
their payout, or purchases at different times that leave directional exposure
until paired. Neither is established by the source. Profit could also be an
unverified selective report rather than repeatable behavior. These are alternative
interpretations, not facts about an actual trader. Reposts would not resolve them.

## 5. Connection to our project

[paper.rs](../../../src/lab/paper.rs) and [strategy.rs](../../../src/lab/strategy.rs)
were inspected at `cfd7ded`: they represent Up/Down holdings and purchase intents.
That gives us relevant vocabulary, but the existence of a simulator does not
supply the missing mechanism or validate a claimed profit. No paired-execution
experiment has been implemented for this source.

## 6. Smallest useful next step

Discuss whether to park the lead pending an original guide with named contracts,
timestamped fills, costs, and unsuccessful/unpaired purchases. For this synthetic
fixture, park it; do not invent a wallet investigation or start building a bot.

## 7. How we would assess it

The brief succeeds if it explains precisely why the claim is not yet testable
and distinguishes the two purchase interpretations without choosing one as fact.
No performance baseline or backtest is appropriate until a rule is specified.

## 8. Open questions and decisions

2026-12-03: fixture review recommends parking for insufficient evidence; this is
an example disposition, not a user-approved implementation. Unknowns include
venue, contract equivalence, simultaneous versus sequential execution, costs,
capital at risk, and full loss history. No real evidence is expected for this
synthetic example.

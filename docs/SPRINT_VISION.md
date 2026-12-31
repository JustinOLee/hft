# Sprint vision and plan · January 2027

**Approval.** On 2026-12-31 the user asked the Claude project manager (PM) to write this plan, change the
backlogs of all three departments to match it, have a fresh agent review it, and assign agents to the sprint. The PM may
merge the branches finished in the last sprint and every ticket below, once each passes the PM's review and CI. This is the one
approval record for the sprint. Tickets link here instead of repeating it.

**Not approved:** orders, spending, new accounts, new recordings, cloud storage, X access, or running outside code
(including `restic` and NautilusTrader). The user later approved one isolated outcometick comparison
under the limits in [P-05g](tickets/P-05g-second-opinion.md).

## Where we are going

**A small research platform whose results we can trust, built only where we found nothing that fits.**

We read outside projects without running them and found none that covers our recorder, replay and
simulator together. Much of our planned work also answers questions others have already answered. So this plan:

1. **Fixes trust first.** A simulator defect can change results.
2. **Finishes one path end to end:** a recording goes in, and a checked, structured result comes out with an
   explanation of each fill.
3. **Stops studies with a known or unmeasurable answer.**
4. **Checks prior art before every build.**

The project succeeds when a result can be reproduced and explained. It does not need to be profitable.

## Prior Art

A new role held by the PM. Before a ticket adds a module, tool, format or study, spend up to 15 minutes
looking for existing work, and record the answer in the ticket. Before a study starts, search for
someone who has already run it, including failures. Each sprint ends with one page on what was found and what it
changed. See [Roles](ROLES.md).

## What changes in the backlog

| Change | Item | Why |
| --- | --- | --- |
| **Added** | [P-01b](tickets/P-01b-pm-sequence.md): check Polymarket sequence numbers | 272 updates were not newer than the book. Applying them made our only crossed book |
| **Closed, not built** | [P-05e](tickets/P-05e-late-trades.md): ignore trades that happened before our bid | A made-up case fails, but the feed doesn't behave that way: in the retained recording all 5,983 trade messages came before the book change they caused |
| **Added** | [P-13t](tickets/P-13t-order-history.md): order history | The simulator forgets rejected, cancelled and unfilled orders, so nothing can explain them |
| **Added** | [QR-004c](../quant/tickets/QR-004c.md): score the volatility forecast directly | Needs fewer samples than Yes/No results |
| **Added** | [D11](../discovery/tickets/D11.md): collect ideas from free official feeds into one log | Replaces hand collection |
| **Added, later** | P-08c: price after each fill, and an "always buy the favourite" baseline | Shows whether fills were good without waiting for settlement |
| **Added, later** | QR-002b: a receipt rule that works with real delays | Needed only by a confirmation study, which is not scheduled |
| **Accelerated** | [P-08a](tickets/P-08a-backtest-json.md), [P-08b](tickets/P-08b-sweep-json.md): structured results | Every later comparison needs them |
| **Accelerated** | [P-07d](tickets/P-07d-quant-ci.md): Quant tests in CI | They exist and CI skips them |
| **Accelerated** | [P-13a](tickets/P-13a-explain.md): explain one market in plain text | The best way to learn from a run |
| **Shrunk** | P-14, P-09, P-06c | One page; four callbacks (book, trade, timer, settle); an existing backup tool instead of scripts |
| **Evaluate first** | P-10, P-12, L-01 to L-03 | [NautilusTrader](https://github.com/nautechsystems/nautilus_trader) has Kalshi and Polymarket adapters and a paper mode. Weigh the Rust and networking lessons that adopting it would remove |
| **Cancelled** | D01's planned 60-item ranking of sources, with D10a and D01b | With 30 X and 10 GitHub items, a real 40% against 10% gap would show up 36% of the time. Pooling the other sources helps, but still falls short |
| **Merged** | D10p's blind 12-item double screen | Becomes D11's first real use. It tests whether two reviewers agree, which needs no large sample |
| **Cancelled** | More queue models in P-05 | We have no real fills to compare them with |
| **Cancelled** | New taker-signal studies on 15-minute BTC markets | [Outside](https://github.com/RINNECODER/timestral-research) [work](https://github.com/kailenvyas121/crypto-prediction-market-fair-value) found no reliable edge after fees. KL-01 agrees, under an unverified fee. A priority call, not proof |
| **Not started** | A study of maker profit | Two unreviewed Kalshi projects measured losses with realistic queues ([one](https://github.com/Sadat246/Kalshi-Quote-Control), [two](https://github.com/carsonturnr/manta-markets)). They did not test Polymarket |
| **Closed** | QR-004b, QR-004 confirmation, QR-006 | [QR-004c](../quant/qr004/VOLATILITY_RESULT.md) found about a tenth of the smallest useful gain |

Everything not listed keeps its place in the [Platform](PLATFORM_BACKLOG.md) and [Quant](../quant/BACKLOG.md)
backlogs. Four finished Discovery branches (D01a, D04a, D07a, D09a) sit on a Discovery plan that is not on `main`.
They stay unmerged until the user decides whether to publish that plan.

## This sprint

**Goal:** run one command on a recording and get a structured result we trust, with every order explained.

| Wave | Ticket | Outcome | Size | Owned files |
| --- | --- | --- | --- | --- |
| 1 | P-05d, P-01b | Lost orders counted, outdated updates ignored | M | `sim.rs`, `pmbook.rs`, `audit.rs`, their tests |
| 1 | P-07d | CI finds and runs every Quant test by itself | S | `tests.yml`, `scripts/test_python.sh`, README test commands |
| 1 | QR-004c Stage A | A direct volatility score, tested on made-up data, with the pass rule fixed | M | New files in `quant/qr004/` |
| 1 | D11 | Feed collector and log, tested on handwritten samples | S | `discovery/feeds/` |
| 2 | P-08a | One versioned JSON result per configuration | M | `lab/mod.rs`, `results.rs`, one helper in `audit.rs` |
| 2 | P-13t | A record of what happened to every order | M | `sim.rs`, `paper.rs`, `trace.rs` |
| 3 | P-08b | Sweeps read JSON and reject missing results | S/M | `research/sweep.py` and its tests |
| 3 | P-13a | `hft lab explain` for one market | S/M | `explain.rs`, `lab/mod.rs` |
| 4 | QR-004c Stage B | One scored run on the retained index hours | S | A results page |
| Stretch | P-08c | Prices 1, 10 and 60 s after each fill, and the baseline | M | After P-13a |

**Follow-up after P-13t.** [P-05g](tickets/P-05g-second-opinion.md) measured about 81% taker agreement
against a 99% target. Maker fills remain unvalidated.

**Small data, honest claims.** The retained Polymarket recording is 15 minutes long, with two official results. It can
show that the software works, not that a strategy does. Sweeps are proved on synthetic sessions.

## Waiting for the user

| Question | What it holds up |
| --- | --- |
| Publish Discovery's unpublished plan with its four finished branches? | Merging them |
| Make a second, private copy of the KL-01 data? | Protection against losing the VM |
| A longer Polymarket recording, once its terms are read? | Any comparison of strategies |
| X access, if X permits our use | Automatic collection from X |

## Data terms

Use exchange data for private, **non-commercial** research. Publish code and summary results, **never raw data**. If
either changes, check the terms again first. Retained Kalshi data may be used for QR-004c. Any new recording needs its own
ticket and the user's approval.

## How the sprint runs

- **One status:** the pull request. Draft means in progress, open means in review, merged means done.
- **Short briefs** for small, low-risk tickets. Full acceptance tables for money, fills, event order, settlement and
  file formats.
- **Every change gets a second reviewer who runs code** and calculates expected values separately.
- **Each worker owns its files.** At most three workers at once, one of them building Rust heavily.
- **Combined tests** run before each merge.
- **At the end,** the PM adds the results to [Accomplishments](ACCOMPLISHMENTS.md).

## Done when

1. The sequence defect is fixed, and the retained recording replays with no crossed book.
2. One command produces a JSON result, and a sweep of a synthetic session uses it without reading text tables.
3. A reader can see why a chosen bid did or did not fill, without opening raw data. The user predicts one by hand first,
   then checks it.
4. CI runs every test in the repository.
5. The volatility test's pass rule is fixed before anyone sees a real score.
6. Each new ticket records its prior-art check.

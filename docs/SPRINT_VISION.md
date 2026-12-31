# Sprint vision and plan · January 2027

**Approval.** On 2026-12-31 the user asked the Claude project manager (PM) to write this plan, have it
reviewed by a fresh agent, and assign agents to the next sprint. The PM may merge the two simulator fixes and the
finished sprint branches after a final review. This is the one approval record for the sprint. Tickets link here
instead of repeating it.

**Not approved:** orders, spending, new accounts, new Kalshi recording or bulk downloads, purchases, cloud
storage, X access, or running outside code. Each needs its own answer from the user.

## Where we are going

**A small research platform whose results we can trust, built only where nothing better exists.**

A review of outside projects found none that covers our recorder, replay and simulator together. It also
found that much of our planned work answers questions others have already answered. So this plan:

1. **Fixes trust first.** Two simulator defects can change results.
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
| **Added** | P-01b: check Polymarket sequence numbers | The lab applied 262 updates older than the book, which made our only crossed book |
| **Added** | P-05e: ignore trades that happened before our bid | A late message can fill an order that did not exist |
| **Added** | P-08c: price after each fill, and a naive baseline | Shows whether fills were good or lucky without waiting for settlement |
| **Added** | QR-004c: score the volatility forecast directly | Needs far fewer samples than Yes/No results |
| **Added** | QR-002b: a cutoff rule that works with real delays | Today's `receipt` rule rejects every real market |
| **Added** | D11: collect ideas from free official feeds into one log | Replaces hand collection |
| **Accelerated** | P-08a, P-08b: structured results | Every later comparison needs them |
| **Accelerated** | P-07d: Quant tests in CI | They exist and CI skips them |
| **Accelerated** | P-13, first slice: explain one fill in plain text | Small, and the best way to learn from a run |
| **Shrunk** | P-14 | One page: question, rule fixed in advance, data, baseline, verdict |
| **Shrunk** | P-06c | Try `restic` before writing backup scripts |
| **Shrunk** | P-09 | Four callbacks: book, trade, timer, settle |
| **Evaluate first** | P-10, P-12, L-01 to L-03 | NautilusTrader has Kalshi and Polymarket adapters and a paper mode |
| **Cancelled** | D01 ranking of sources, D10a, D01b | 60 items cannot separate sources: a real 40% against 10% gap would show up 36% of the time |
| **Cancelled** | More queue models in P-05 | Nothing real to compare them with |
| **Cancelled** | New taker-signal studies on 15-minute BTC markets | Several outside efforts and KL-01 found no edge after fees. A priority call, not proof |
| **Not started** | A study of maker profit | Two unreviewed projects already measured losses with realistic queues |
| **Not scheduled** | QR-004 confirmation, QR-006 | Reopen only if QR-004c shows a useful gain |

Everything not listed keeps its place in the [Platform](PLATFORM_BACKLOG.md) and
[Quant](../quant/BACKLOG.md) backlogs.

## This sprint

**Goal:** run one command on a recording and get a structured result we trust, with every fill explained.

| Order | Ticket | Outcome | Size | Depends on |
| --- | --- | --- | --- | --- |
| 0 | Integrate | Seven reviewed branches on `main` | S | CI passing |
| 1 | P-01b, P-05e | Simulator defects fixed | M | P-05d |
| 2 | P-08a | One versioned JSON result per configuration | M | 1 |
| 2 | P-07d | CI finds and runs every Quant test by itself | S | 0 |
| 2 | QR-004c, Stage A | Direct volatility score, checked on made-up data, with the pass rule fixed | M | 0 |
| 2 | QR-002b | Receipt rule that accepts realistic delays | S | 0 |
| 2 | D11 | Feed collector and log, tested on saved samples | M | Nothing |
| 3 | P-08b | Sweeps read JSON and reject missing results | M | P-08a |
| 3 | P-13a | `explain` report for one market | M | P-08a |
| 4 | P-08c | Price 1, 10 and 60 s after each fill; "always buy the favourite" baseline | M | P-08a |

**Stretch:** compare our simulator with outcometick on one script of orders. It means running outside code, so it
needs the user's approval.

## Waiting for the user

| Question | What it holds up |
| --- | --- |
| Kalshi's answer about research use of its data | New recordings, QR-004c on real data, QR-005, cloud backup |
| X's answer about our use | Paid X access |
| May we run outcometick offline, without network or keys? | The comparison above |

## How the sprint runs

- **One status:** the pull request. Draft means in progress, open means in review, merged means done.
- **Short briefs** for small, low-risk tickets. Full acceptance tables for money, fills, event order, settlement and
  file formats.
- **Every change gets a second reviewer who runs code** and calculates expected values separately.
- **Each worker owns its files.** One heavy build at a time on the VM.
- **Combined tests** run before each merge.

## Done when

1. Both defects are fixed, and the retained recording replays with no crossed book.
2. One command produces a JSON result, and a sweep uses it without reading text tables.
3. A reader can see why a chosen bid filled or did not, without opening raw data.
4. CI runs every test in the repository.
5. The volatility test's pass rule is fixed before anyone sees a real score.
6. Each new ticket records its prior-art check.

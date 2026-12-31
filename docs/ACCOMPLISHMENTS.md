# Accomplishments

Everything worth remembering about this project, with evidence, so it can be shortened to one resume bullet or
expanded into an interview answer.

**Covered through:** `c9b9402` (2026-12-31)

**To get bullets:** in Claude Code, type `/resume-bullets 3` (any number from 1 to 5), optionally with a role: `/resume-bullets 2 data engineering`.
**To update:** `/resume-bullets update`. The project manager also does this at the end of every sprint.

## Rules

- Record only merged work or finished results. Every number links to its evidence.
- **Say how it was made.** AI agents wrote most of the code. The user chose the goals and scope, asked for the reviews, and
  decided what was merged or delegated. Bullets say "directed" or "led", not "hand-wrote", unless the entry says otherwise.
- Record failures and negative results too. They are often the strongest stories.
- Never record account details, private data or names.

## Project in numbers

At `c9b9402`, 2026-12-31. Recount before using.

| Measure | Value | How to recount |
| --- | --- | --- |
| Time span | Started 2026-11-20 | `git log --reverse --format=%as \| head -1` |
| Pull requests merged | 21 | `gh pr list --state merged --limit 200 --json number --jq length` |
| Rust, including tests | about 12,700 lines | `git ls-files 'src/*.rs' 'tests/*.rs' \| xargs cat \| wc -l` |
| Automated tests | over 300 | CI logs: Rust, `research/` and `scripts/test_python.sh` |

## Systems and networking

### A01 · Trading client in Rust, from raw TCP up
- **What:** a client for the Kalshi exchange: TLS, WebSocket and REST over an event loop (`mio`), a hand-written HTTP/1.1 layer, Ed25519
  request signing, exact integer prices, order books built from snapshots and changes, and recovery from gaps and disconnects.
- **Result:** placed and cancelled a real one-cent order on the live exchange. The logged actions matched on replay.
- **Evidence:** [Primer](PRIMER.md), steps 1 to 9; [state](PLATFORM_STATE.md); commits `50e442d`, `4bf1302`, `15c3940`.
- **Limits:** one test order, not live trading. TLS and WebSocket framing use libraries.
- **Skills:** Rust, networking, event loops, protocols, cryptographic signing.

### A02 · Order latency cut by measuring it first
- **What:** measured each step of an order, then kept connections warm and polled only while data was arriving.
- **Result:** place-to-cancel time fell from **250 ms to 103 ms**. Internal delay fell from 3.4 to **0.35 ms** for placing and from 1.4 to
  **0.15 ms** for cancelling, at about 2.5% of one CPU core.
- **Evidence:** [Primer](PRIMER.md), steps 7 to 9; commits `15c3940`, `d6d5ab4`, `1ba4fb1`.
- **Limits:** a few runs on one laptop, not a benchmark. The network accounts for most of what is left.
- **Skills:** performance measurement, concurrency.

### A03 · Deterministic replay
- **What:** every input is logged and the program's decisions depend only on the log, so any session can be rerun. A strict mode tells an exact match
  from a partial one.
- **Result:** live and replayed output matched exactly. A 15-minute recording of 360,000 events passed strict replay.
- **Evidence:** [Decision 001](decisions/), [P-07c](tickets/P-07c-strict-actions.md), [state](PLATFORM_STATE.md).
- **Limits:** a cut exactly between two records can't be detected.
- **Skills:** event sourcing, state machines, debugging.

### A04 · Recorder that fails safely
- **What:** records several live exchange feeds to compressed logs. It stops cleanly on Ctrl-C, SIGTERM or a closed terminal, limits how long
  connections can hang, detects silent connections and can recover a cut-off file.
- **Result:** 360,000 events in 15 minutes using 24 s of CPU time and about 6 MB of memory.
- **Evidence:** [P-11a](tickets/P-11a-shutdown-signals.md), [P-11b](tickets/P-11b-core-exit.md), [P-11d](tickets/P-11d-lab-upgrade.md),
  [P-06](tickets/P-06-integrity.md).
- **Limits:** short reconnect gaps at each five-minute market change.
- **Skills:** reliability, Unix signals, failure testing.

## Simulation and correctness

### A05 · Backtester that shows its assumptions
- **What:** simulated orders arrive after a delay, use up the prices they buy, wait in a queue with a hopeful and a cautious case, and pay named
  fees. Official, estimated and unknown results are kept apart.
- **Result:** independent reviewers wrote 176 extra checks. **84 failed at first; all passed after the fixes.**
- **Evidence:** [P-05a](tickets/P-05a-used-depth.md), [P-05b](tickets/P-05b-arrivals.md), [P-05c](tickets/P-05c-queue-bounds.md),
  [review](tickets/PR-10-review.md), [sprint record](PLATFORM_SPRINT.md).
- **Limits:** never compared with real fills. Many of the 84 failures shared a few causes.
- **Skills:** simulation, testing, accounting correctness.

### A06 · Data that can prove it is intact
- **What:** a tool that lists every file in a dataset with its hash and detects damaged, missing, extra or replaced files.
- **Result:** caught all seven kinds of tampering tried in review. The real 570-file dataset passed.
- **Evidence:** [P-06b](tickets/P-06b-retention.md), [runbook](KL01_RETENTION.md), PR #17.
- **Limits:** proves a copy is intact. It is not itself a backup.
- **Skills:** data integrity, tooling.

## Research

### A07 · Worked out exactly how a market settles
- **What:** tested which index values decide Kalshi's 15-minute Bitcoin markets, comparing competing time windows.
- **Result:** the average of 60 one-second values before close matched the published value **to the cent in 423 of 423 markets**. Shifting the window by
  one second matched only 4 of the 302 that could be compared.
- **Evidence:** [Replication](../quant/qr001/REPLICATION.md), [first finding](../experiments/kalshi-binary-feed/E-01a-results.md).
- **Limits:** covers sampled markets from November and December 2026.
- **Skills:** data analysis, hypothesis testing, reproducibility.

### A08 · Tested a trading idea properly, and rejected it
- **What:** tested whether prices react slowly to the index, on **6.26 million trades**, with rules fixed in advance, held-out days and a shifted-time
  check.
- **Result:** a loss of 0.82 cents per contract after fees (95% interval −1.45 to −0.31), so the idea was shelved. A second reviewer reproduced it.
- **Evidence:** [KL-01 results](../experiments/kalshi-index-lag/RESULTS.md).
- **Limits:** depends on an unverified fee. Before fees the result was inconclusive.
- **Skills:** experiment design, statistics, bootstrap intervals.

### A09 · Caught a false discovery
- **What:** a first look at 27 days of data suggested every trading rule made money. The study was repeated on 68 days and 6,490 markets.
- **Result:** the apparent profit of 1.3 to 3.0 cents fell to 0.4 ± 0.7 cents, which is no evidence of an edge.
- **Evidence:** [Research journal](RESEARCH.md), Kalshi section.
- **Skills:** statistical judgement, avoiding overfitting.

### A10 · Compared a pricing model with the market
- **What:** built a probability model for five-minute Bitcoin markets and scored it against market prices on 8,616 markets.
- **Result:** the market was better (Brier 0.132 against 0.145), and adding the model to the market's price did not help.
- **Evidence:** [Research journal](RESEARCH.md), E1 to E7.
- **Skills:** probability, model evaluation.

### A11 · Forecasting tools that cannot see the future
- **What:** builds forecast inputs only from what was known at the time, and scores two forecasts on the same markets with day-level uncertainty.
- **Result:** fixed the pass rule first, then ran once on 423 markets. The faster volatility estimate gained about a tenth of the smallest useful amount, so a
  study planned to take 60 to 180 days was closed. A separate calculation gave the same answer.
- **Evidence:** PRs #13, #14, #15, #25; [method](../quant/qr004/VOLATILITY.md); [result](../quant/qr004/VOLATILITY_RESULT.md).
- **Limits:** exploratory, on data examined before. The study it replaced was planned, not started.
- **Skills:** statistics, leakage prevention.

## Leading AI agents

### A12 · Ran a multi-agent engineering team
- **What:** directed Claude and Codex agents as planners, builders and independent reviewers, with written tickets, separate workspaces, combined testing
  and automated checks.
- **Result:** one sprint finished **11 tickets in about 32 minutes** on a 2-core machine. The seven code branches merged without conflicts.
- **Evidence:** [Roles](ROLES.md), [sprint plan](SPRINT_VISION.md), PRs #13 to #19.
- **Limits:** the time covers building, not planning or later review.
- **Skills:** AI-assisted development, delegation, code review, process design.

### A13 · Made agents check each other, with real catches
- **What:** a second agent reviews by running its own tests instead of only reading the code.
- **Result:** found an order-timing error, a rounding error and a missing warning after the original tests and a first review had passed.
- **Evidence:** [PR #10 review](tickets/PR-10-review.md).
- **Skills:** quality assurance, verification.

### A14 · Checked what already existed, then cut the plan
- **What:** used six agents to study outside projects and research, one of them assigned to disprove the others.
- **Result:** cancelled or postponed several planned studies and found a real defect in our simulator's handling of Polymarket updates.
- **Evidence:** [Sprint plan](SPRINT_VISION.md), [P-01b](tickets/P-01b-pm-sequence.md).
- **Limits:** outside projects were read, not run.
- **Skills:** technical research, prioritization.

### A15 · Automated checks on every change
- **What:** GitHub tests Rust and Python on every pull request, and new Python tests are found without editing a list.
- **Evidence:** [Workflow](../.github/workflows/tests.yml), PR #21.
- **Skills:** CI, developer tooling.

## Ready-made bullets

Checked against the entries above. Each set stands alone.

**One**
- Directed AI agents to build a Rust trading and market-research platform with live exchange connectivity, exact session replay and a tested simulator; used
  6.3M trades to test and reject a trading strategy. (A01, A03, A05, A08, A12)

**Two**
- Directed AI agents to build a Rust exchange client and multi-feed recorder with deterministic replay, cutting place-to-cancel order time from 250 ms to 103 ms. (A01–A04)
- Led market studies covering 6.3M trades; identified the settlement rule to the cent in 423 of 423 markets and rejected a strategy that lost money after fees. (A07, A08)

**Three**
- Directed AI agents to build a Rust exchange client (TLS, WebSocket, REST, event loop) that placed and cancelled a live order, cutting place-to-cancel time from 250 ms to 103 ms. (A01, A02)
- Led research on 6.3M trades using held-out data and bootstrap intervals; matched settlement values to the cent in 423 of 423 markets and rejected an unprofitable strategy. (A07, A08)
- Ran a team of AI planners, builders and reviewers that finished 11 tickets in about 32 minutes; independent review caught errors that existing tests had missed. (A12, A13)

**Four:** the three above, plus
- Built a deterministic record-and-replay pipeline with failure recovery, verified on 360,000 live market events using about 6 MB of memory. (A03, A04)

**Five:** the four above, plus
- Developed a backtester that models delay, order queues and fees; 176 independent checks exposed defects that were fixed before the results were used. (A05)

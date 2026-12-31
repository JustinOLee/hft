# Quantitative Research sprint plan · 2026-12-31

## Claude handoff approval — PENDING APPROVAL

The user owns the decision to include the three proposed Sonnet handoffs
in the next sprint. The prior replication has a separate decision.

| Ticket | Claude handoff approval | Scope and decision owner |
| --- | --- | --- |
| [QR-001b](tickets/QR-001b.md) | **APPROVED** | Prior sprint only. The user and Claude PM confirmed offline replication to Platform. Quant recorded the assignment in `38aef3a` and delivery in `295bf2a`. No restart. |
| [QR-002a](tickets/QR-002a.md) | **PENDING APPROVAL** | User decision on handing off synthetic cutoff and receipt checks. |
| [QR-004 Stage A](tickets/QR-004.md) | **PENDING APPROVAL** | User decision on handing off synthetic settlement math and protocol design. |
| [QR-003a](tickets/QR-003a.md) | **PENDING APPROVAL** | User decision on handing off synthetic paired scoring and day resampling. |
| [QR-004b](tickets/QR-004b.md) | **BLOCKED** | Codex Quant must verify integrated dependencies, the combined fixture, a frozen protocol and private input access before proposing this empirical handoff. |

**Assignment and start.** READY describes ticket completeness. The new
tickets are unassigned. No start instruction has been issued. Codex Quant
records each decision with its scope and source, then separately names the
worker, worktree and exact revisions and issues the launch instruction.

**Merge.** The user decides main integration separately after review.
Neither PR #9 nor the planning PR has merge approval recorded here.

Baseline `main` at `9d0052c0a0a7395d01d0469f032d7edb16846e64`.
Quant owns the research decisions below. Platform coordinates the
[shared registry](../docs/TICKETS.md). This is a planning snapshot.
No worker has been launched by this plan.

## What closed

PR #10 cleared much of the **replay** backlog. Neither of the two registered
Quant assignments on the registry at `be758ee` closed in #10.
Compare `git diff --stat be758ee 9d0052c -- quant` (empty).

| Work | Evidence and decision |
| --- | --- |
| Platform #10, merged | [Review](../docs/tickets/PR-10-review.md) and [state](../docs/PLATFORM_STATE.md). P-05a/b/c account for consumed depth, order timing including disconnect ties, and fractional maker fills under queue scenarios. P-03b names fees and warns on disagreement. P-11b and P-07b cover core timeouts and CI. Real queue placement, exposure during gaps and historical fee applicability remain open. Queue scenarios can change the later trading path. Never interpret them as profit bounds. |
| KL-01 / #6, merged | [Result](../experiments/kalshi-index-lag/RESULTS.md). Shelve the tested 250 ms rule. Held-out markout was −0.815 cents per contract under the assumed fee, +0.296 gross with an interval spanning zero. Trade prints are execution proxies. The fee is unverified. No evidence upgrade from #10. Platform can retire KL-01c after registry reconciliation. |
| QR-001 Stage A | Synthetic reference and review at `138292c:quant/tickets/QR-001.md` on `codex/qr-001`, outside main with no open PR. Platform's prefix correction `f12ca6c` is integrated. Keep the reference pinned. Decide separately whether to bring its tests and historical notes into main. No P1 dependency. |
| [QR-001b](tickets/QR-001b.md) / #9 | P0 IN_REVIEW. Independent Quant review passed on `2cbf724`. PR targets main, mergeable at intake, no GitHub checks reported. Recheck the combined tree and run the explicit Quant tests before seeking user-approved integration. |
| [QR-004](tickets/QR-004.md) | P1 READY, existing mathematical baseline and study design. Still unassigned. |

## Research decision

First ask whether we can reconstruct the information set, then whether faster
volatility adaptation improves a probability estimate, then whether any
improvement adds information beyond a contemporaneous two-sided market.
The last question needs receipt times and usable quotes. A better model of
settlement alone cannot answer it.

Use the 60 whole seconds in [T−60 s, T) as the working KXBTC15M convention.
The [replacement sample](tickets/QR-001b.md) supports a **level 2 historical
relationship** for those values only. It cannot resolve rounding ties or
recover the original eight hours. The volatility hypothesis is **level 1**.
KL-01 has already been examined in both halves. Any new score there is
exploratory, even with a frozen protocol. No strategy advances to paper trading.

## Assignment order

| Priority and state | Ticket and proposed branch | Deliverable and unlock |
| --- | --- | --- |
| P0 IN_REVIEW | [QR-001b](tickets/QR-001b.md) · `claude/qr-001b` | Finish #9 integration checks independently of P1. Its verified loader and published labels are needed for QR-004b. |
| P1 READY | [QR-002a](tickets/QR-002a.md) · `claude/qr-002a` | Reconstruct one forecast input at the cutoff. Prevent unavailable or later observations entering a forecast. |
| P1 READY | [QR-004 Stage A](tickets/QR-004.md) · `claude/qr-004a` | Derive the probability calculation and freeze the study choices before inspecting scores. |
| P1 READY | [QR-003a](tickets/QR-003a.md) · `claude/qr-003a` | Check paired loss and day-level uncertainty independently of the model. |
| P2 BLOCKED | [QR-004b](tickets/QR-004b.md) · `claude/qr-004b` | Reconsider the handoff after #9 and all P1s are integrated, the combined fixture passes, protocol is pinned and retained inputs are accessible. Run a single exploratory comparison. |

After separate launch instructions, P1 workers can run synthetic tests in
parallel with disjoint files.
Prefer Sonnet for each. Escalate a disputed derivation or timing contract
to an independent Opus review if needed. Stagger CPU-heavy checks on the
shared instance. Integrate QR-002a, QR-004, then QR-003a one at a time.
Codex Quant reviews each diff, independently recalculates a boundary case,
and runs all three suites together. Before proposing QR-004b, exercise the
interfaces in memory on a flat path with price equal to strike and official
Yes. Require 31 known, 29 remaining, both probabilities 1, paired loss
difference 0, and no interval for one day. Delay the cutoff tick by 1 ms
in receipt mode and require no forecast. Record the combined SHA and checks.

## Launch and handoff for every P1 and P2 ticket

- Read [AGENTS.md](../AGENTS.md), the assigned ticket, [Units and Rules to
  preserve](../docs/ARCHITECTURE.md), [decision 005](../docs/decisions/005-settlement-assumptions.md)
  and the ticket's named references. Follow the [assignment template](../docs/TICKET_TEMPLATE.md).
- Target main. P1 code base is the full SHA above. Quant supplies a pinned
  ticket revision and one clean isolated worktree per named branch. If
  using an integrated descendant, record its exact SHA and recheck inputs
  and scope before launch. Check status, HEAD, worktrees and local
  instructions first. No cross-worker imports
  in P1. Confirm the registry assignment before work.
- Python 3.12 standard library, offline only. Edit only listed files. No
  credentials, network, acquisition, order activity, shared schema changes,
  storage operations, private inputs in Git or further delegation. P1 uses
  synthetic inputs exclusively. QR-004b has separate read-only conditions.
- Return a focused commit, base and branch, evidence per numbered criterion,
  commands, environment, dirty state, artifact paths, limitations and failures.
  Run the named tests and `git diff --check`. Codex Quant owns review,
  protocol approval, integration checks and recording outcomes. A worker
  cannot approve its own result or merge to main.

## Blocked and deferred

- **Platform.** P-06b covers synthetic retention and restore checks. QR-004b
  needs read-only access to three pinned JSON files and 144 verified compressed
  index hours. The existing local copy suffices if verified. A real restore
  requires separate coordination if it becomes unavailable. No trades needed.
  Platform plans explicit Quant unittest commands in P-07d after #9. The current
  [workflow](../.github/workflows/tests.yml) discovers Python tests under
  `research/` only. Manual checks remain necessary.
- **QR-005 quote availability → QR-006 incremental value.** Inventory existing
  paired BRTI and KXBTC15M book captures first. Require synchronized receipt
  clocks, sequence and gap flags, bid/ask sizes, quote age, coverage by time
  and moneyness, and a precision target before planning any new collection.
  A trade cannot stand in for a missing quote. Defer confirmation until
  untouched observations and a frozen design are available.
- **Discovery.** Seek dated primary evidence for rounding order, half-cent
  treatment, amendments and applicable Kalshi fee rounding before claiming
  general settlement rules or reopening execution research. Carry the
  observational limits back into the decision history. No P1 dependency.
- **Execution and other markets.** Defer maker and cross-venue strategy
  comparisons until gap exposure and reproducible structured results are
  available from Platform. Require separate review of clock alignment,
  liquidity, execution and costs. No purchases, live capture or deployment
  are proposed here.

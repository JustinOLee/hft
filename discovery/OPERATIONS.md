# Discovery engineering ownership

Updated 2026-12-04. The user has assigned this chat engineering management of
discovery: coordinate agents, adjust its backlog, create worktrees, review and
integrate changes, and commit/push as needed. Platform remains independently owned.

## Checkout and integration boundary

Discovery integration branch: `codex/discovery-next`.
Starting revision: `979ed88` on `main`, including the sanitized discovery
foundation and committed repository rules. Development restarted from main after
history was re-authored; do not push obsolete branches containing original commits.
The previous discovery checkout is reused with the new branch. Platform's checkout
and branch remain under its ownership.

Discovery owns `discovery/`. Platform owns its engine, platform tickets, and
architecture. Cross-boundary changes require coordination; avoid shared runtime
dependencies until a concrete handoff demonstrates the need.

Each implementation ticket gets an explicit owner, bounded scope, acceptance
criteria, and its own branch/worktree from a saved discovery revision. Begin with
at most two independent implementations concurrently. Shared formats are settled
before parallel edits. Review can run concurrently with unrelated implementation.

The manager reviews actual diffs and validation results, obtains independent
review for substantive changes, integrates sequentially, checks combined behavior,
and records completion or remaining limitations. Agents do not merge their own
work or redefine scope silently. Push when needed for sharing or review; creation
of a branch does not require immediate publication.

## Current board

| Item | State | Next action |
| --- | --- | --- |
| Foundation and backlog | Integrated into main; verified foundation | Keep templates and fixtures available offline |
| D01 real-source trial | Started: one real lead processed | Add varied unfamiliar sources; record qualitative reviews |
| D03 platform handoff | E-01a findings received | Retain results; platform owns follow-ups |
| D02 repeatable generation | D02a packet preparation integrated | Trial manual synthesis on unfamiliar material before automating |
| D04 capture reliability | Proposed | Scope separately from synthesis; avoid changing source conventions concurrently |

E-01a has returned a useful reframing: settlement-index data is accessible through
JSON, so binary decoding is not necessary for that research. See the handoff's
outcome record. The broader experiment and live-feed validation remain open.
Platform owns the proposed captures and research reruns. Discovery can run D01 trials independently.

## D02a — Offline research packets

Purpose: remove repeated manual context gathering while preserving the ability
to use a human or any assistant. This is preparation for synthesis, not a model
integration and not a generated brief.

Inputs include ordered source and provenance pairs, the current brief
template, evaluation instructions, and explicitly selected optional project context.
Output: a separately stored packet with clear source boundaries, input inventory,
and instructions to create a draft brief. Raw sources must not be rewritten.

Acceptance criteria:

- Works offline with the existing documented environment; no keys or services.
- Includes exactly the selected source/context files and identifies missing inputs.
- Clearly separates untrusted source content from synthesis instructions.
- Preserves original captures and existing briefs; repeated runs cannot silently
  overwrite authored work.
- Records input identities/content hashes so the context can be reconstructed.
- Produces distinct packet versions; failed preparation leaves no packet labeled
  ready. Keep illustrative fixture answers out of synthesis inputs by default.
- Handles spaces in paths, multiple ordered sources, missing files, and source
  text containing shell syntax without executing that text.
- Supports a review against the eight-section template without pretending that
  structural validity establishes semantic correctness.
- Documentation distinguishes packet assembly from future model invocation.

Independent scope review completed 2026-12-04. The reviewer supported D02a and
identified partial-capture recovery and candidate validation as separate gaps.
Do not imply a blank scaffold is completed synthesis or that pinned inputs make
model outputs deterministic.

The two worktrees start at `17337cc`. The packet author on `codex/d02a-packet`
owns only the shell assembler. The test author on `codex/d02a-checks` owns
the independent offline acceptance suite. The discovery manager owns the
[usage contract](README.md#prepare-a-research-packet-d02a), review and integration.
Source and provenance pairs use argument order. A fresh version under
`local/packets/ID/` keeps each run separate from authored briefs.

### Integration evidence

The assembler (`5458f1a`) and tests (`016978c`) were integrated at `768c2b4`.
Manager review added a source ordering assertion and isolated the review rubric
from repository-specific setup instructions. Independent review found no material
issues. Both `sh discovery/scripts/check.sh` and `sh discovery/scripts/test-packet.sh`
passed. The README example verified the real checkout revision, private directory
permissions, ignored output and exact context copy. The original Kalshi lead
was already familiar, so this exercise does not count as a blind D01 trial.

## Communication and outstanding decisions

The user authorized direct project coordination with the platform chat for
handoffs, questions, status and results. Keep durable findings in the repository.

Still open: model access/spending, initial discovery sources, review interface,
and later source retrieval. Those choices do not block saving the foundation or
building an offline context packet. Do not schedule background runs implicitly.

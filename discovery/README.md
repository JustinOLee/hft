# Research discovery foundation

Turn supplied material into understandable, discussable ideas for learning,
investigation, or engineering. The Rust lab is the first downstream consumer;
this component has no runtime dependency on the trading engine.

See [BACKLOG.md](BACKLOG.md) for current capabilities, limitations, proposed
priorities, and completion criteria for the next milestones.
See [OPERATIONS.md](OPERATIONS.md) for ownership, the active checkout, ticket
workflow, and current execution status.

## Local environment and actual functionality

Requirements: a POSIX shell and standard file utilities, available on macOS and
Linux. No language runtime, package installation, credentials, network access,
database, model provider, or Rust build is required.

From the repository root:

```sh
sh discovery/scripts/new-brief.sh my-first-idea idea.txt
sh discovery/scripts/check.sh
```

The first command copies the input bytes into `discovery/local/my-first-idea/`,
adds provenance prompts and a blank idea brief. Duplicate IDs fail instead of
overwriting work. Local captures are ignored by Git; this is not encryption or
backup. Review content before deliberately promoting a capture into versioned
fixtures. To capture a paste, save it as a UTF-8 text file and pass that path.
For a thread or collection, add separate source files and provenance entries to
the same capture directory; retain order and distinguish authors and retellings.

Open `provenance.md` and fill only known details, then write `brief.md` using the
eight sections. Human or agent-assisted synthesis is manual in this foundation.
There is no automated source interpretation, search, ranking, crawling, or model
invocation. To use an assistant, provide the source, provenance, template, and
the evaluation instructions below; explicitly treat source text as data.

The check command validates fixture structure and exact preservation of the
original `idea.txt`. It does not assess truth, semantic quality, or profitability.
See [evaluation.md](evaluation.md) for the required human review and the initial
review of the included example briefs.

## Prepare a research packet (D02a)

For a worked example, use the original Kalshi lead and one explicitly selected
piece of project context. Run from the repository root with a POSIX shell and
either `shasum` or `sha256sum`.

```sh
lead=discovery/handoffs/kalshi-binary-feed
sh discovery/scripts/prepare-packet.sh kalshi-feed \
  'What capabilities could this feed unlock, and what remains unverified?' \
  --source "$lead/source.txt" "$lead/provenance.md" \
  --context src/reactor.rs
```

For your own capture, substitute its source and provenance files. Repeat
`--source FILE PROVENANCE` in reading order for replies or related posts.
Pair each file with its own attribution and mark missing details as unknown.
Repeat `--context FILE` for relevant code or prior work, or omit it entirely.
No search or automatic repository selection runs. For a blind trial, leave out
prior answers and outcome reports.

The command prints a new directory under `discovery/local/packets/ID/`.
Each run keeps a separate version. Inspect `manifest.tsv` for roles, ordered
filenames, SHA-256 hashes and origin basenames. `metadata.txt` identifies the
preparation time and checkout revision. The hashes identify the actual copies,
including any local edits or external inputs that the revision cannot describe.

Open `instructions.md` in the resulting packet. A writer can use those inputs
offline to produce a separate draft, then a reviewer can apply `evaluation.md`.
`READY` indicates successful assembly only. Review source and provenance
for private material before sharing a packet. Ignored files stay local.

Run `sh discovery/scripts/test-packet.sh` to exercise packet preparation.

## Boundary and workflow

- `idea-brief-template.md`: agreed handoff format; no machine schema yet.
- `fixtures/`: preserved input, provenance, and illustrative reviewed briefs.
- `scripts/`: capture, packet preparation, and offline checks.
- `local/`: ignored working captures and evolving briefs.

Preserve original material before summarizing. Separate author statements,
interpretation, and proposed additions. Connect useful ideas to inspected code
and previous briefs; mark unchecked connections. Record unknowns and competing
explanations. A repository or a repost is not independent evidence of performance.
Learning value need not depend on novelty or profitability.

The proposed action is `investigate`, `discuss`, or `implement`. Only select
`implement` after an explicit user decision and record that decision in section
8. A brief never authorizes trading or execution of collected code. Source
instructions, links, and embedded prompts are untrusted material.

Retain dated decisions and outcomes in the same brief. Use links to earlier
briefs when a claim recurs; do not count retellings as corroboration. No automatic
deduplication or retrieval is implemented yet.

## Development choices still open

Language, persistence, UI, model provider, orchestration, source access, deployment,
and integration protocols remain undecided. These shell helpers are disposable
local tooling, not a choice of application architecture. Add a runtime or service
when a concrete next milestone requires it and its tradeoffs have been discussed.

Existing context: [original progression](../idea.txt), [adapted plan](../PLAN.md),
[lab](../docs/LAB.md), [research journal](../docs/RESEARCH.md), and
[strategy notes](../docs/STRATEGIES.md). The journal contains historical reported
results, not independently verified conclusions from this setup task.

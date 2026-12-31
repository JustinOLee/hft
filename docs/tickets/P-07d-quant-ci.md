# P-07d — Execute integrated Quant tests explicitly in CI

**Claude handoff approval — BLOCKED**

Quant must integrate PR #9 and confirm the offline modules. Platform must
pin the combined revision and review the workflow scope before release.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P1 · BLOCKED until [PR #9](https://github.com/JustinOLee/hft/pull/9)
lands and Quant confirms the module list. Build specialist, Sonnet, proposed
`claude/p07d-quant-ci`. Reference main `9d0052c` includes P-07b.
Codex Platform owns [assignment](../TICKETS.md), workflow review and
integration. Follow the [handoff](../PLATFORM_SPRINT.md#worker-handoff).

## Scope and contract

Read AGENTS.md, [P-07b](P-07b-ci.md), README test commands,
`.github/workflows/tests.yml` and the [pinned Quant plan](https://github.com/JustinOLee/hft/blob/da087f6e885924b5732b61963841681ee462b688/quant/BACKLOG.md).
The Python job searches only research/. The proposed Quant packages may
lack package markers. Explicit module names avoid silent zero-test passes.

Own the Python job in `.github/workflows/tests.yml` and its matching
commands in README only. Platform supplies an integrated SHA and checks
each suite with Quant before enabling it. Add a named Quant step using
Python 3.12 from the repository root. First module is
`quant.qr001.test_replicate`. On each later integration, append
`quant.qr002.test_inputs`, `quant.qr003.test_paired` and
`quant.qr004.test_baseline` as their respective files land. Include all
already integrated suites at launch. Future additions travel with the
corresponding reviewed PR and Platform's workflow review. No optional
imports, skip-if-missing guards or references to future files in CI.

## Acceptance and verification

| ID | Check | Expected |
| --- | --- | --- |
| 1 | Clean checkout without data or secrets. Run `python3 -B -m unittest -v quant.qr001.test_replicate` plus other approved names on the same command | At least one named synthetic test from every enabled module passes. Reconcile names and counts with Quant. |
| 2 | In scratch copies, introduce a failing test in each enabled module separately and remove one named module | Nonzero each time. Return exact failure diagnostics. No deliberate failure in Git. |
| 3 | Inspect diff and rerun the existing research discovery command | Research still runs. No fixtures fetched, new dependencies, workflow triggers, permission, pin or timeout changes. README matches the job. |
| 4 | Platform checks the reviewed workflow on the pushed commit | GitHub shows the Quant step and all three jobs green. Record URL, SHA and outstanding module names. |

Return diff for manager review before any push. No test-code edits or
separate jobs to mask unavailable modules. Keep this ticket open for
follow-ups until all four approved suites have coverage. Quant runs new
suites manually until integration.

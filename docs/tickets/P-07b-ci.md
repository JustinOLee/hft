# P-07b — Every pull request runs the offline tests

Manager and specialist: Platform Engineering Manager (Claude); build specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependency integrated: P-07a.
Branch: `claude/p07b-ci`, integrating into `claude/sprint-fills`. The worker commits; the
manager reviews the workflow before pushing it, because a push can start it on GitHub.
Owned files: `.github/workflows/tests.yml` and the setup and testing part of `README.md`.
Read-only: everything else. Do not change code to make a check pass; report it.

## Objective

Tests run only when someone remembers. A pull request should show whether the documented
offline checks pass, from a clean checkout, with no secrets and no exchange access.

## Read first

1. AGENTS.md, "Tests and experiments". README.md. `discovery/scripts/` test scripts.
2. `Cargo.toml`, `Cargo.lock`, `tests/`, `research/test_*.py`.

## Required behaviour

- Runs on pull requests and on pushes to `main`. Superseded runs are canceled.
- Separate jobs run at the same time: Rust `cargo test --locked`; Python
  `python3 -B -m unittest discover -s research -p 'test_*.py'` on 3.12; the discovery
  scripts that AGENTS.md or the docs call offline checks, after reading what they do.
- `permissions: contents: read` only. No secrets. No `pull_request_target`. Third-party
  actions pinned to a full commit hash, each checked against its published tag. Prefer
  no third-party action where a short command does the job.
- Rust version pinned to the one the project is tested with. Each job has a time limit.
- The workflow never runs `hft live`, `lab record`, `scripts/check_replay.sh`, or any
  other command that contacts an exchange.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | A fresh local clone, no `data/`, `logs/` or `secrets/` | Every command in the workflow passes, in order |
| AC2 | A deliberately broken test in each job, in a scratch clone | That job's command exits non-zero |
| AC3 | The workflow file | Parses as YAML; permissions, pins and time limits as above |
| AC4 | A new reader of README.md | Can install and run the same checks with the listed commands |
| AC5 | The reviewed workflow runs on GitHub | Every job passes, or each failure is explained (manager) |

Reading public GitHub pages to check action versions is allowed; nothing else online.
This machine is ARM64 and the default GitHub machine is x86-64, so local passes are not
proof. After review the manager pushes the branch and records the first GitHub run (AC5).

## Verification and handoff

`git diff --check`. Return one commit, not pushed, pass/fail per AC with evidence, and limits.

## Outcome, 2026-12-30

Specialist commit `b7f3f6d`. All criteria pass. The first
[GitHub run](https://github.com/JustinOLee/hft/actions/runs/52695741258) passed its Rust,
Python and discovery jobs on x86-64 in under a minute. There is no build cache.

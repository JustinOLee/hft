# P-11a — A stopped VM or closed terminal still finishes the recording

Manager and specialist: Platform Engineering Manager; Unix process specialist.
Status: done 2026-12-30. Dependency integrated: PR #2 stage A (`main` at `1f47f97`).
Branch: `claude/p11a-signals`, integrating into `claude/sprint-results`.
Owned files: `src/lab/feeds.rs`, `Cargo.toml` and `Cargo.lock` if truly needed.
Read-only: everything else. Offline only: use the fake feeds in the existing tests and
never connect to a venue. Send signals only to processes your tests started.
Report documentation changes in the handoff.

## Objective

Ctrl-C (SIGINT) finishes `hft lab record` files cleanly. Two common endings do not:

- The VM is stopped, including by the idle alarm: processes get SIGTERM.
- The terminal or SSH session closes: SIGHUP.

Both leave a file cut off, which strict replay refuses. Make them stop the recorder in
the same orderly way.

## Read first

1. ARCHITECTURE.md: "Known limits of the design". Decision 004 (recording integrity).
2. PR-2-revisions.md, stage A and "Outcome".
3. `feeds.rs`: the comment above `STOP`, `InterruptHandler`, `record_with`,
   `keep_running`, `poll_resolutions`, and the `interrupt` test module, whose child
   process pattern you should reuse.

## Constraints and known traps

- A signal handler may only store to an atomic. No I/O, allocation or locks.
- **Closing a terminal can deliver SIGHUP more than once** (from the kernel and from
  the shell). A repeated SIGHUP must never force-quit. Two SIGINTs still must, and so
  must two SIGTERMs. A second signal of a *different* kind need not.
- **After a hangup, writing to the terminal fails, and `eprintln!` panics when it
  fails.** Every message the recorder prints while running or stopping must tolerate
  a dead stderr. A lost message is acceptable; a lost recording is not.
- If SIGHUP was already ignored at startup, as `nohup` does, leave it ignored so the
  recording continues.
- Restore every previous signal disposition when `record_with` returns, on every path.
- Installing handlers can fail partway. Restore the ones already installed.
- Preserve: normal deadlines, stopping peers when a worker fails, failure reporting,
  and the message explaining the second Ctrl-C.
- Other commands (`live`, `brti-record`, `replay`) must behave as before.

## Acceptance criteria

| ID | Given / when | Observable expected result | Check |
| --- | --- | --- | --- |
| AC1 | One SIGTERM, with workers streaming, waiting to retry, and polling | Exit success; every feed passes the strict `Source` reader | Child process test |
| AC2 | One SIGHUP, same state | Same as AC1 | Child process test |
| AC3 | Two or more SIGHUPs while a worker is still finishing | Not killed; files finalized | Child process test |
| AC4 | SIGHUP with stderr broken (for example a pipe whose reader is closed) | No panic; files finalized | Child process test that fails if `eprintln!` is used |
| AC5 | Two SIGTERMs with a worker that never returns | The process ends by SIGTERM | Child process test |
| AC6 | SIGHUP ignored before start | Recording continues after a SIGHUP, then stops cleanly on SIGINT | Child process test |
| AC7 | `record_with` returns, normally or with an error | SIGINT, SIGTERM and SIGHUP dispositions equal the originals | Test in a child process |
| AC8 | Existing Ctrl-C tests | Still pass unchanged | `lab::feeds` tests |

Break AC3, AC4 and AC6 on purpose once each and confirm the test fails.

## Verification and handoff

`cargo test --locked --offline`, then run the signal tests 20 times in a row to look for
flakiness; `git diff --check`. Return one focused commit, a pass/fail line for each AC,
your decisions, remaining limits, and docs that are now wrong. Say what still cuts a
file off, such as SIGKILL, power loss, or a worker blocked longer than the system's
shutdown grace period.

Excluded: timeouts for blocking network calls, a health report, `systemd` units, and
the trading core's own shutdown. Those remain in P-11.

## Outcome, 2026-12-30

Specialist commit `76c7d79`. All criteria pass with fake feeds. Not tried on a real VM stop or closed terminal.
SIGKILL, power loss, or a network call blocked past the shutdown grace period still
cut a file off.

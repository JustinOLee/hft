# P-11b — The trading core never hangs on a dead worker or a silent server

Manager and specialist: Platform Engineering Manager (Claude); Rust systems specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependency integrated: P-11a.
Branch: `claude/p11b-core-exit`, integrating into `claude/sprint-fills`.
Owned files: `src/{main,tail,queue,reactor,net,http}.rs` and a new test file if needed.
Read-only: everything else, including `src/lab/`, `src/brti.rs`, `src/sm.rs`.

**Safety.** The core can place real orders. Do not run `hft live`, `balance`, `get`,
`brti-record`, `lab record` or `scripts/check_replay.sh`. Do not read `secrets/`. Tests use
loopback only. Do not add, retry, or reorder any order or cancel.

## Objective

1. **Dead worker.** `live` starts the network thread without keeping its handle. If that
   thread fails, for example on a full disk, the main thread follows the log forever and
   the program neither stops nor reports failure.
2. **Guessed shutdown.** When the strategy finishes, `live` sleeps 500 ms and hopes the
   network thread has written its last lines.
3. **Silent server.** In `net.rs` and `http.rs`, connecting, the TLS handshake, requests
   and writes have no time limit, so a server that says nothing holds a thread forever.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Rules to preserve", "Known limits". Decision 001.
2. `main.rs`: `live`, `run_state_machine`, `ActionSink`. `tail.rs`: `next_line`.
   `reactor.rs`: `run`, especially the `TryRecvError::Disconnected` exit.
3. `net.rs`: `tls_connect`. `http.rs`: `Client::request`. Their callers in `src/lab/` and
   `src/brti.rs`: some set their own socket timeouts after connecting. Keep those working.
4. `docs/tickets/P-11a-shutdown-signals.md` for how signal tests avoid the network.

## Required behaviour

- `live` keeps the network thread's handle. When that thread ends for any reason,
  including a panic, the reader processes every complete line already written, then stops.
  Avoid the race where the last lines are written just before the end is noticed.
- A half-written last line is never parsed as an event. Report it.
- If the network thread failed, `live` returns an error naming the cause, so the exit
  status is not zero. Say plainly that orders may still be open on the exchange; do not
  claim anything was canceled.
- When the strategy finishes or the main thread fails, tell the network thread to stop
  and wait for it with a limit of 5 s instead of sleeping. Actions already sent are still
  logged, at least as reliably as today. If the limit passes, return an error.
- Blocking connections get limits: 10 s to connect across all addresses, 10 s for the TLS
  handshake, 10 s without progress for HTTP reads and writes, and 30 s for a whole HTTP
  exchange. Errors name the step. A timed-out request is never resent automatically, and
  its connection is not reused.
- After `tls_connect` returns, socket timeouts are what callers get today (none).
  DNS has no limit in the standard library; leave it and document that.
- Replay behaviour, the log format, and the state machine's output stay identical.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | The writer fails or panics after some complete lines | All complete lines are processed, then an error, within 1 s |
| AC2 | The last line is incomplete | Never parsed; reported; still ends |
| AC3 | A line lands between the last read and the end signal | Processed. Test it repeatedly or by forcing that order |
| AC4 | The strategy finishes | The thread is joined, with no fixed sleep, and queued actions are in the log |
| AC5 | A worker ignores the stop request | An error after the limit, not a hang |
| AC6 | A loopback server accepts and stays silent; another trickles bytes forever | Handshake and whole-exchange limits fire with an error naming the step |
| AC7 | A normal quiet live log | The reader keeps following and does not stop |
| AC8 | Existing tests, and replay of a synthetic log before and after | Pass; identical output |

AC1 must be shown to hang on the starting commit, using a bounded test. Pass limits in as
parameters so tests take milliseconds. Do not make CPU use of a quiet follower worse.

## Verification and handoff

`cargo test --locked --offline`, new timing tests 20 times in a row, `git diff --check`.
Return one focused commit, pass/fail per AC with evidence, decisions, limits, and docs now
wrong. If a safe design needs a file you do not own, stop and ask.

Excluded: Ctrl-C and SIGTERM for `live`, deadlines inside the reactor for its own
connections and orders (P-11c, L-03), canceling orders on exit, bounded queues.

## Outcome, 2026-12-30

Specialist commit `7c1a42d`. All criteria pass offline. Nothing was run against a live
server. The manager reviewed the order path, reran the combined suite, and compared a
synthetic replay with the build from before this sprint: identical.

No code that builds, sends or retries orders changed. Two timing effects to know:

- If the main thread fails, actions already handed over are now processed before the
  network thread stops. Before, the process exit cut this off at a random point.
- When a strategy finishes, the network thread stops at once. A REST request still
  waiting behind another is not sent. The one current strategy finishes only after its
  order is resolved; a future strategy must do the same (L-01).

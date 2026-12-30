# E-01f — Tell a quiet Kalshi book from a dead connection

Manager and specialist: Platform Engineering Manager; market-data recording specialist.
Status: done 2026-12-30. Dependency integrated: E-01e (`claude/sprint-results` at `efc3ffc`).
Branch: `claude/e01f-liveness`, integrating into `claude/sprint-results`.
Owned files: `src/brti.rs`, `research/brti_capture.py`, `research/test_brti.py`.
Read-only: everything else. Offline only: no network, credentials, or live capture.
Report documentation changes in the handoff.

## Objective

E-01e keeps old quotes, because a quiet book sends nothing. But `listen` ignores read
timeouts and does not log pings, so a connection that dies silently also sends nothing
and still ends with `ok: true`. Its frozen quote would look like Kalshi failing to react
to the index, which is the effect the study is looking for.

## Verified protocol fact

Kalshi's documentation (docs.kalshi.com/websockets/connection-keep-alive, read
2026-12-30): Kalshi sends a Ping with body `heartbeat` after 10 seconds without sending
a data message. Data and heartbeat Pings both restart the timer; Pongs do not. A missing
Ping alone does not mean a dead connection. Neither data nor Pings does.

## Required behaviour

- Log every received Ping as a `ws_ping` event, in the form `src/reactor.rs` uses.
- Fail the capture (`ok: false`) when no data frame or Ping has arrived for 15 s: the
  10 s timer plus 5 s of slack. Name the constant and explain it. Start the clock when
  the subscription is sent, and use a monotonic clock. A Pong does not count.
- Check the silence at the end too: a capture must not finish `ok: true` while already
  over the limit.
- Put the timing rule where it can be tested without a socket or real waiting.
- Offline, recompute the longest silence from the book log, from subscription to
  `capture_end`, and reject a capture over the limit even if it says `ok: true`.
- Leave quotes blank after the last book frame or Ping. Nothing received later confirms
  that the connection was still alive then.
- Captures made before this change have no pings. If their longest silence is over the
  limit, reject them with an error saying liveness cannot be shown.
- Print the longest book silence in the report.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | A quiet book with a Ping every 10 s | Capture succeeds and its quotes are kept |
| AC2 | No data and no Pings for more than 15 s | Capture fails; the message says how long the silence was |
| AC3 | Only Pongs for more than 15 s | Fails like AC2 |
| AC4 | Silence exactly at the limit, and just over | The boundary is defined and tested |
| AC5 | Silence at the very end, longer than the limit | Not `ok: true` |
| AC6 | A synthetic log with `ok: true` and a 20 s silence | Offline reader rejects it, naming the file and duration, before writing a CSV |
| AC7 | Index ticks after the last book frame or Ping | Quotes blank |
| AC8 | A `ws_ping` line anywhere | Does not disturb sequence checks or book contents |
| AC9 | All E-01e tests | Pass. If a fixture needs pings added, say which and why |

AC2 and AC6 must fail on `efc3ffc`.

Correct the comments E-01e added about this limit. State what remains: a stall shorter
than the limit can still delay messages, so `ts` can be late by up to that long.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p test_brti.py`,
`git diff --check`. Return one focused commit, a pass/fail line for each AC, your
decisions, and docs that are now wrong.

Excluded: live capture, reconnecting, client-sent Pings, the study's quote-age rule, and
the lab recorder's own watchdog.

## Outcome, 2026-12-30

Specialist commit `7afd95d`. All criteria pass offline. AC2 could not run on the old code, so the new rule was
disabled instead and its tests failed. The limit bounds silence, not delay: messages
that keep arriving late still pass.

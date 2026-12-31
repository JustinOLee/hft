# P-11d — Bound the lab WebSocket upgrade wait

**Claude handoff approval — PENDING APPROVAL**

The user has requested planning only. The user decides whether to hand
the lab WebSocket upgrade deadline to Claude. Independent stretch work once a worker slot is free.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P1 · READY · Rust networking specialist, Opus recommended for deadline and
buffer ownership. Proposed `claude/p11d-lab-upgrade`. Platform Engineering
owns [assignment](../TICKETS.md) and review. Baseline `9d0052c`, target main.
P-11a/b integrated. Follow the [handoff](../PLATFORM_SPRINT.md#worker-handoff).

## Failure and scope

Read AGENTS.md, decisions 001 and 004, [P-11b](P-11b-core-exit.md) limits,
`src/lab/feeds.rs` functions `ws_connect`, `keep_running`, `ws_read` and
Watchdog, `src/net.rs` Timed, tls_connect and tests::tls_pair. Inspect the
locked tungstenite client API locally. TLS has a deadline. The one-second read
timeout begins only after the upgrade. A peer can finish TLS then never return
a WebSocket response, so the worker cannot observe its stop flag.

Own the lab upgrade and its tests in `src/lab/feeds.rs`. If useful, factor
a private lab helper below `src/lab/feeds/`. Shared `src/net.rs` is read-only
except for a narrowly scoped test helper or reuse of existing deadline logic
approved in review. Keep the `tls_connect` interface and behavior unchanged.
Loopback sockets, temporary files and throwaway test keys only. No external
connections, real recorder commands, exchange credentials, dependency updates,
changes to the live reactor, BRTI, HTTP, DNS or established-session write policy.

## Behavior and checks

Use a ten-second total budget, measured monotonically from just after TLS
until the upgrade completes, including request writes and response reads.
Parameterize the budget for tests. An idle read timeout alone cannot stop a
peer sending a byte at a time. On failure drop that connection, report the
stage and use existing feed_error and backoff handling. Preserve successful
handshake validation, buffered frames, one-second polling and signal handling.
Do not add another retry loop, detached watchdog or per-message thread.

| ID | Loopback or injected case | Required result |
| --- | --- | --- |
| 1 | After TLS, peer reads the request and stays silent | Bounded test on old code requires the server to close to release the client. New client exits through the upgrade deadline first. No ws_open. |
| 2 | Peer trickles a valid response prefix at intervals below the timeout | Total deadline still fires. A blocked request write uses the same budget. Cover the write path with an injected transport if needed. |
| 3 | Valid upgrade with a text frame delivered beside the response | Exactly one ws_open. First frame remains readable once. Quiet reads return control at the normal poll interval. No upgrade deadline leaks into the open session. |
| 4 | Invalid accept header or non-101 response | Existing validation fails. The recorder logs a feed_error with the stage and no private request material. |
| 5 | First attempt times out, fresh loopback connection succeeds. Separately stop during a stalled upgrade | Existing backoff permits recovery without reusing the failed socket. A stop prevents further attempts and the synthetic log finalizes. No claim of bounded DNS or general shutdown. |
| 6 | Signals, read watchdog and earlier timeouts | Existing lab signal, net and HTTP tests pass unchanged. Show the failure cases terminate under a generous outer test deadline even if the fix regresses. |

Run `cargo test --locked --offline --bin hft upgrade` twenty times with small
injected limits, then `cargo test --locked --offline --bin hft` and shared
checks. Return test timing ranges and server evidence for each case. Flag
any public API or dependency change before proceeding. Established WebSocket
writes, core shutdown signals and reactor deadlines remain separate tickets.

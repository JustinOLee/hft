# P-02 — Reject invalid lab inputs and surface errors

Platform Engineering, 2026-12-29. Branch `codex/p02-validation` from `0f541d3`.
[Scope and acceptance](../PLATFORM_BACKLOG.md#p-02--validate-configuration-and-fail-observably-s).

- Validate numeric config at load and after overrides. Reject invalid timing,
  market bounds, quote values, sizes, and unsupported tick precision. The lab
  accepts the current five-minute window format and known control messages.
  Unknown WebSocket payloads fail closed. This can reject older captures with
  other message shapes. Preserve the input and review the schema before use.
- Abort a sweep at the first malformed payload. Report `malformed=1`, connection
  ID (10 Coinbase, 11 Kraken, 20 Polymarket books, 21 market metadata), local
  nanoseconds and reason. Discard any partial export on nonzero exit. Buffered
  write and final flush failures now reach the CLI. CSV disables verbose output.
- Validate feed names, duplicates, destinations and duration before creating
  files. Open all sinks before workers. OS failures during creation may leave
  partial files. Network supervision and recorder shutdown remain P-11.
- Offline verification on ARM64 with `cargo test --locked --offline` passed
  48 tests including capture preflight, invalid config, malformed messages,
  event-time overflow, broken row and flush sinks. No live protocol check.

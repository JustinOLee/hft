# P-07a — Offline lab demonstration

Platform Engineering, 2026-12-29. Branch `codex/p07a-demo` from `39073f1`.
The [root instructions](../../README.md) describe the synthetic inputs,
expected arithmetic, and commands. Run `cargo test --locked --offline --test lab_demo`
to verify CLI output, repeatability and exclusion boundaries on ARM64 Linux.
This stage covers lab backtest and export. CI, core replay action reconciliation
and the remaining [P-07](../PLATFORM_BACKLOG.md#p-07--offline-demonstration-and-repeatable-development-checks-m)
requirements stay open.

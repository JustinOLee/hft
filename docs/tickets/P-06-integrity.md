# P-06 — Lab session integrity and offline audit

Platform Engineering, 2026-12-29. Branch `codex/p06-integrity` from `59bb8ee`.
[Backlog acceptance](../PLATFORM_BACKLOG.md#p-06--session-integrity-run-manifests-and-data-quality-m).

## Format and failure policy

New lab feed logs add `lab_version=1` and a file-local `lab_seq` beginning
at 1 on each event. A sequenced `feed_end` terminates a finalized stream.
The session start declares the expected feeds and `feed_schema=1`. The
terminal marker is metadata only. Exchange payloads and receipt timestamps
stay separate. Core and BRTI recordings keep their existing formats.

Strict replay rejects truncated gzip or JSONL, missing terminal markers in versioned
streams, gaps, mixed versions, empty files, regressing local timestamps,
duplicate streams, and missing declared feeds. Legacy complete lines remain
readable with an explicit warning. Older recordings have no proof of a clean
stop. Interrupted recordings must be preserved separately for investigation.
No salvage or migration rewrites source files.

## Prefix recovery

Only `lab audit`, `lab backtest` and `lab export` accept
`--allow-incomplete`. Pass it after the subcommand. For an interrupted
source, use only complete, validated records. Replay stops at the earliest
affected source's last good event time so that later observations from other
feeds cannot trade against a frozen book. Source coverage can extend past
the replay cutoff. Preserve the original bytes and review the cutoff and
source reasons in the audit before comparing runs.

A recovered run reports `incomplete` in the audit, warns on stderr, and labels
the backtest summary. CSV columns remain unchanged. Keep stderr and the audit
with an export. Discard partial output if the command fails. The flag does not
repair bad checksums, missing declared feeds, malformed complete records,
empty sources, sequence gaps or timestamp regressions. Legacy logs ending
cleanly on a record boundary can still lack evidence of a normal shutdown.

Official market results recorded after the cutoff are not applied, even from an
intact feed. Those markets use the price-based estimate or stay unsettled, so
check the official-result count before using profit figures.

## Reproduction and retention

Run from the checkout used to build the binary on a closed, immutable input
directory. The audit uses backtest window overrides. Save stdout to a new
private file outside that directory and retain only on zero exit.

```sh
cargo run --locked --offline -- lab audit lab/demo lab/demo/config.json
cargo test --locked --offline
```

The synthetic demo intentionally tests legacy compatibility. Expect nine events,
two evaluations missing books, and one ignored delta. The manifest includes
resolved parameters, receipt ranges, exclusions, feed errors and raw file hashes.
The SHA-256 crate was already locked transitively. Direct use adds no packages.
Audit reads files twice for hashes around replay, outside normal backtests.
Checkout revision and dirty state describe the invoking directory when Git
is available. The executable digest identifies the binary separately.

Keep raw files, config and manifest together in private storage. Before deleting
any original, restore a second copy and compare every byte count and SHA-256.
No backup service or live request is part of this ticket. Quant PE-REQ-001
has separate native history and metadata requirements.

## Evidence and open limits

ARM64 offline suite passed 51 unit and two CLI checks including an independently
checked raw hash, sequence failures, a missing gzip trailer, renamed duplicate
and missing declared stream. The audit labels intact versioned files
`sequenced`. This describes recorder continuity only. Feed errors, missing
snapshots and stale inputs can still prevent usable decisions. Review exclusions
and boundaries before use. Inferring venue packet loss, per-market usable ranges,
P-03 outcome assumptions and verified remote retention remain open.

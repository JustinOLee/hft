# P-05g simulator comparison

See the [ticket](../../docs/tickets/P-05g-second-opinion.md) for the rules, limits, input hash and findings.
Only the synthetic tests belong in CI. The test harness injects orders in a disposable copy of Rust
source. It bypasses strategy decisions and limits so both engines see the same requests.

## Offline checks

From the repository root with cached Cargo dependencies, use Bash and a fresh temporary directory.

```bash
set -euo pipefail
cc=research/crosscheck
work=$(mktemp -d)
python3 -B -m unittest research/test_crosscheck.py
python3 -B "$cc/cases.py" "$work/cases"
dirs=$(printf ':%s' "$work"/cases/*)
bash "$cc/run_ours.sh" "$work/copy" "$work/target" "${dirs#:}"
python3 -B "$cc/check_cases.py" "$work/cases"
```

## Private recording

Use only the reviewed recording. Set `recording` to its absolute directory. The converter assumes
one connection per market and cannot handle arbitrary feed gaps. Compare the input hashes and the order
hash with the ticket before proceeding. The converted files, scripted orders and outputs all stay private.

```bash
sha256sum "$recording/polymarket.log.gz"
mkdir "$work/real"
python3 -B "$cc/convert.py" "$recording" "$work/real"
python3 -B "$cc/orders.py" "$work/real" > "$work/real/orders.jsonl"
sha256sum "$work/real/orders.jsonl"
bash "$cc/run_ours.sh" "$work/copy" "$work/target" "$work/real" "$recording"
```

## Independent outputs

The original run is finished. Any new external run must meet the ticket's approval and isolation
requirements. Stop if any protection is unavailable. Never import the engine in the host interpreter.
The comparison below needs only JSON output from that run.

For reproducibility, the original engine inputs and calls were as follows.

- Use an isolated disposable folder outside the checkout and home directories. The sandbox exposes
  `ours`, `engine` and `in` read-only. Only `out` is writable for results. Put the reviewed
  `probe.py` and `other_run.py` in `ours`. Use only the three reviewed files `otengine.py`,
  `otmaker.py` and `otreplay.py` from `outcometick/backtest/_sandbox` at the pinned revision in `engine`.
- Verify the sandbox with `bash "$cc/sandbox.sh" "$box" probe.py "$HOME"`. Check the separate
  unprivileged identity, loopback only, blocked network and home, read-only inputs and no keys.
  The wrapper repeats the probe before running a script.
- For each synthetic case, convert it with `convert.py CASE_DIR CASE_DIR`. Stage only the generated
  events and orders in `in`. Use the call below with a separate output named `case.NAME.matched.jsonl`
  and zero lag. Check with `python3 -B "$cc/check_cases.py" "$work/cases" "$box/out"` before the recording.
- Replace the synthetic inputs with just the converted recording events and orders. The adapter uses
  nanoseconds throughout, including in fields named `*_ms`. Delay is 100,000,000 and lag is either
  zero or 800,000,000. The calls for the recording are

```bash
bash "$cc/sandbox.sh" "$box" other_run.py /engine /in /out/matched.jsonl 0
bash "$cc/sandbox.sh" "$box" other_run.py /engine /in /out/shipped.jsonl 800000000
```

## Compare

Set `outputs` to the directory of the two outside result files. Append `--totals-only` for a faster
check that verifies the four runs and skips testing combinations of rules.

```bash
python3 -B "$cc/compare.py" "$work/real" "$work/real/orders.jsonl" \
  "$work/real/ours-front.jsonl" "$work/real/ours-back.jsonl" \
  "$outputs/matched.jsonl" "$outputs/shipped.jsonl"
```

Keep only the aggregate results. Delete the disposable directories including the outside source,
build copy, converted inputs and individual results. Preserve the original private recording.

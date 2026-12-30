# E-01e — BRTI captures: compressed files, and an honest look at quiet books

Manager and specialist: Platform Engineering Manager; market-data recording specialist.
Status: done 2026-12-30. Dependency integrated: E-01a recorder (`main` at `1f47f97`).
Branch: `claude/e01e-brti`, integrating into `claude/sprint-results`.
Owned files: `src/brti.rs`, `src/eventlog.rs`, `research/brti_capture.py`,
`research/brti_response.py`, `research/test_brti.py`.
Read-only: everything else, including `src/lab/feeds.rs`, which uses `EventLog`.
Offline only: no network, credentials, or live capture.
Report documentation changes in the handoff.

## Objective

Before recording many Kalshi markets near their strike price, fix two problems:

1. `hft brti-record` writes uncompressed files, which are too large to keep.
2. `brti_response.py` ignores any quote more than one second old. An order book sends
   nothing when nothing changes, so a quiet, correct book is thrown away. That favours
   busy moments and could bias a study of whether Kalshi's price lags the index.

## Read first

1. ARCHITECTURE.md: "Life of an event", "Units". Decisions 003, 004 and 005.
2. `experiments/kalshi-binary-feed/BRTI.md`: "Measurement plan" and "Offline
   correction after QR-001 review". The settlement projection there is settled; do
   not change it.
3. `eventlog.rs`: `Sink::Gz`, `finish_lab`. `brti.rs`: `record`, `listen`.
4. `brti_capture.py`: `messages`, `align`. `brti_response.py`: `pairs`, `describe`.
5. `research/test_brti.py` for synthetic fixtures.

## Constraints

- New captures write `book.log.gz` and `brti.log.gz`. The event format, and the
  `capture_end` record as last line, stay the same.
- Finish the gzip trailer explicitly and report a failure to do so. Dropping the
  encoder hides errors. A failed or cut-off capture must never look complete.
- Do not add `lab_seq` or `feed_end` to these logs, and do not change the bytes or
  behaviour of lab or core logs.
- `ts` is taken when a line is logged, so slow compression could delay reading the
  next message and distort timing. Compression runs on the reader threads today;
  measure what it costs (AC4) before proposing anything more complex.
- Python: standard library only, exact `Decimal` prices as now, Python 3.11+.
- Do not choose the study's final quote-age rule. Quantitative Research owns that.
  Show how the answer depends on it.

## Acceptance criteria

| ID | Given / when | Observable expected result | Check |
| --- | --- | --- | --- |
| AC1 | A finished compressed capture log | `gzip -t` accepts it; the last line is `capture_end` | Rust test on the logging path, no network |
| AC2 | The trailer cannot be written | The capture reports failure | Rust test, for example `/dev/full` on Linux |
| AC3 | The same synthetic capture as plain and as gzip | `brti_capture.py` gives identical CSV and printed results | Python test |
| AC4 | A synthetic burst of realistic book messages | Median, p99 and maximum time per logged line, plain against gzip, in a release build. Report numbers and method; no pass threshold | Handoff table; keep the benchmark out of the default tests |
| AC5 | Gzip cut mid-stream, missing trailer, or bad checksum | A clear `ValueError` naming the file, never a partial result | Python tests |
| AC6 | Both `book.log` and `book.log.gz`, or neither | A clear error; never a silent choice | Python test |
| AC7 | A book unchanged for 30 s inside a complete, gap-free capture | Those pairs are kept with no age limit, and excluded at 1 s | Python test with hand-computed counts |
| AC8 | `brti_response.py` on any input | One run prints results side by side for no limit and for 1 s, with eligible and excluded counts and the quote-age median and maximum. `--max-quote-age-ms N` adds one more row | Python test |
| AC9 | No quote yet, a one-sided book, or a crossed or locked book | Still excluded, whatever the age limit | Python test |
| AC10 | A missing sequence number or failed capture | Still rejected before any quote is used. This is what makes a quiet book trustworthy | Existing tests, extended if needed |

AC7 must fail on `1f47f97`; say how you confirmed that.

Explain in the code why an old quote can be valid here, and its limit: a complete
sequence shows no message was lost, not that messages arrived promptly.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p test_brti.py`,
`git diff --check`. Return one focused commit, a pass/fail line for each AC, the AC4
table with machine and method, your decisions, and docs that are now wrong. Other
agents may be building at the same time, so repeat the timing and report the spread.

Excluded: live capture, choosing markets near the strike, retention policy, lag
conclusions, and any order code.

## Outcome, 2026-12-30

Specialist commit `c985dbb`. All criteria pass or are reported. On this 2-core ARM VM, median time per logged line
was 3.0 µs with gzip and 3.3 µs plain, p99 8.7–10.4 against 9.8–12.6 µs, on synthetic
messages. AC10's reasoning was incomplete: a dead connection leaves no sequence gap.
E-01f fixes that. No live capture was made.

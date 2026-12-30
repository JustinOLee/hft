# QR-001b — Settlement values on the KL-01 sample

Stage B of [QR-001](../tickets/QR-001b.md). Offline replication on a replacement
historical sample, run 2026-12-30. Awaiting independent Quant review.

## Result

On this sample the trailing window `T−60 … T−1` reproduces every published
opening strike and expiration value to the cent. The shifted window
`T−59 … T` reproduces 4. The two windows give the same outcome on every market
where both can be computed, so **outcomes do not tell them apart; only values do**.

| Metric | Grid | Comparable | Match | Mismatch | Unavailable |
| --- | --- | ---: | ---: | ---: | ---: |
| Expiration value | trailing | 423 | 423 | 0 | 0 |
| Expiration value | shifted | 302 | 4 | 298 | 121 |
| Opening strike | trailing | 423 | 423 | 0 | 0 |
| Opening strike | shifted | 423 | 4 | 419 | 0 |
| Outcome against official strike | trailing | 423 | 423 | 0 | 0 |
| Outcome against official strike | shifted | 302 | 302 | 0 | 121 |

No market was invalid or unreviewable. Where both grids are complete:

| Metric | Both complete | Grids predict the same | Only trailing matches | Only shifted matches | Neither |
| --- | ---: | ---: | ---: | ---: | ---: |
| Expiration value | 302 | 4 | 298 | 0 | 0 |
| Opening strike | 423 | 4 | 419 | 0 | 0 |
| Outcome | 302 | 302 | 0 | 0 | 0 |

In each value row the 4 markets where both match are the 4 where the grids give
the same cents. Shifted closes are unavailable when `T` is on the hour and the
next hour is not in the sample. No value was filled in.

## Coverage

| Item | Count |
| --- | ---: |
| Index hours expected / hash-verified | 144 / 144 |
| Closes scheduled | 432 |
| Markets present and scored | 423 |
| Markets absent | 9 |
| Markets excluded (duplicate, wrong series or duration, not finalized) | 0 |
| Markets outside the schedule | 0 |

The schedule rebuilt from the seed equals `sample.json`.

**The `:15` closes.** KL-01 draws four UTC hours a day and takes the closes at
`hh:30`, `hh:45` and `(hh+1):00`. The `hh:15` close was left out by design so
that one index hour covers each market with volatility warm-up; its opening
window also lies in the previous hour. These 144 closes were never scheduled.
They are not among the nine absences and nothing is claimed about them.

**Absent closes (UTC).** 2026-11-26 09:30, 09:45, 10:00; 2026-12-03 08:30,
08:45, 09:00; 2026-12-24 08:30, 08:45, 09:00. All are Thursdays. The KL-01
report says they were never listed. These files only show that no record is
present; they do not establish why, or that no market existed. No replacement
was drawn and absence is not counted as a No.

## Rounding, comparison order and ties

For the trailing grid:

| | Opening means | Closing means |
| --- | ---: | ---: |
| Comparable | 423 | 423 |
| Exact half-cent means | 6 | 3 |
| Of those, half-up and half-even differ | 0 | 0 |
| Published value matched, half-up | 423 | 423 |
| Published value matched, half-even | 423 | 423 |
| Published value matched, unrounded | 6 | 5 |

- **Half-up against half-even is not tested by this sample.** Every observed
  half-cent mean has an odd lower cent, where both policies round up. The
  synthetic test separates them: USD 100.005 gives 100.01 or 100.00.
- **Unrounded against rounded values.** Rounding is needed to match published
  cents. For outcomes, comparing the unrounded or the rounded closing mean with
  the strike gave the same answer on all 423 markets, so comparison order is
  not tested either. The synthetic 99.999 against 100.00 case separates them.
- **Ties.** No published expiration value equals its strike, and no rounded or
  unrounded mean does. The rule that equality pays Yes is not tested.
- Published fields agree with each other: the result follows
  `expiration_value >= strike` on 423 of 423 markets.

For the shifted grid, 4 closing and 5 opening half-cent means would separate
the two policies, but the published value equals neither rounding in all 9.

## Reconciliation with prior manual counts

Compared after the first run. All agree: 144 hours, 432 scheduled, 423 present,
9 absent; trailing 423/423 for opening strikes, expiration values and outcomes;
shifted closes 302 complete, 121 unavailable, 4 value and 302 outcome matches;
6 opening and 3 closing half-cent means that distinguish neither policy; no
published ties. No method change followed the comparison.

## Method and interpretation

- All three pinned SHA-256 values and all 144 compressed index hashes are
  checked before anything is parsed. Any difference or missing file stops the
  run with exit status 2 and no scores. Index hours come from the schedule and
  their hashes from the pinned manifest. Trade files are not read.
- Prices are integer USD cents and means are exact (`sum / 60`). The code is
  independent of the KL-01 averaging code and does not read the manifest's own
  `final_average_check`. The fetcher was not run.
- A window needs all 60 whole seconds. Opening and closing windows are built
  the same way, the opening boundary being `close − 900 s`.
- Value metrics compare half-up cents. The outcome is Yes when the rounded
  closing mean is at or above the published strike.

**Interpretation of the ticket: spacing defects disqualify seconds, not hours.**
The ticket asks to validate 200 ms spacing within each expected hour and also
says a missing `T` alone leaves the trailing grid usable. Rejecting a whole hour
for one missing row would contradict the second. So defects are counted per
hour, and only an affected whole second is unusable: absent means
*unavailable*, duplicated (even with equal prices) or badly priced means
*invalid*. An off-grid row is counted and ignored. A file that cannot be parsed
yields no prices. On this data the choice makes no difference: **0 hours have a
spacing defect, and 0 markets would lose a window on either grid if whole hours
were rejected instead.** There were also no invalid prices.

## Provenance and reproduction

From the repository root with Python 3.12, standard library only, where
`KL01_HISTORY` is the private history directory:

```sh
python3 -B -m unittest -v quant.qr001.test_replicate
python3 -B -m quant.qr001.replicate --history "$KL01_HISTORY"
git diff --check
```

Recorded run: CPython 3.12.3, base `efe23a8`, worktree **dirty** (the three new
QR-001b files were not yet committed). `replicate.py` SHA-256
`f0ab5d4f4d20e6a8c34a3882da209b8dbc25e1f9ba4352311a1f10c7321d5db9`, which
identifies the code whatever the commit. 23 tests passed. Two runs printed
byte-identical JSON; one takes about 16 s. The `run` block of the output
changes with the commit and worktree state; the results do not depend on it.

| Input | SHA-256 |
| --- | --- |
| manifest.json | `3bf8e7888df178cae17e10ea67533f287954f6fb121398cba63c369f51718bc0` |
| markets.json | `9014d7493b09a40dc4481a129418e2760012f38676d449436e535f9e3c5199d1` |
| sample.json | `bb1614310efc8901d35a78f5e4a66cbbf1821d9c0cee1ab5ebdaf380ee9cac31` |

The data was fetched by KL-01 at code revision `56f00d9`; the manifest is dated
2026-12-30T02:20:48Z. Shifted-grid mismatches are the only counterexamples; they
are reproducible from the private inputs and are not copied into Git.

## Limits and unresolved assumptions

- **Retention.** The inputs are an ignored directory outside Git. No verified
  backup or restore is known to this replication. If it is lost, the hashes
  can confirm a recovered copy but cannot recreate it.
- **Normalized exports.** No raw response bytes, no receipt times, no amendment
  times, no per-market rule text or versions, and no review flags. A historical
  value may have been amended after settlement, and nothing here shows what a
  trader had available at any moment.
- **Selected sample.** 36 days, late November to December 2026, KXBTC15M only,
  no `:15` closes. It is a replacement: the original eight hours and their four
  closes per hour remain unreproduced.
- **Rules.** The match is strong empirical support for the sampling window, not
  a statement of the venue's rule. Half-cent ties, comparison order, tie payout
  and missing-data handling remain open.

## Decision

**Retain** `[T−60, T)` whole-second calculation times, mean rounded to cents, as
the working settlement value for offline KXBTC15M work. This adds support to
[decision 005](../../docs/decisions/005-settlement-assumptions.md). Scope it to
this series and period, and keep the live running field (the shifted window)
out of settlement calculations. **Defer** the rounding tie-break, comparison
order and tie payout until data or rule text can distinguish them. Nothing here
concerns forecasting, latency or profit.

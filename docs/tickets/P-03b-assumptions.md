# P-03b — Every result names its fee and contract assumptions

Manager and specialist: Platform Engineering Manager (Claude); lab specialist.
Registry: [TICKETS.md](../TICKETS.md). Dependencies integrated: P-03a, P-05a, P-05b, P-05c.
Branch: `claude/p03b-assumptions`, integrating into `claude/sprint-fills`.
Owned files: `src/lab/{config,sim,audit,mod,feeds}.rs`, a new `src/lab/assumptions.rs`,
`research/{sweep,test_sweep}.py`, a new `tests/assumptions.rs`.
Read-only: everything else, including existing files in `tests/`, whose expectations must
pass unchanged. Offline only: no network, credentials, or recordings.

## Objective

Profit depends on the fee, and today the fee is a bare number: `fee_rate` 0.05. A result
does not say which venue it belongs to, where it came from, or when it was checked.
Someone could copy a config to another venue, or replay a recording from before a fee
change, and get a wrong profit with no sign of it. Make each run name its assumptions,
and notice when the recording disagrees with them.

## Read first

1. ARCHITECTURE.md: "Rules to preserve". Decision 005. Backlog P-03.
2. `config.rs`; `sim.rs`: where `fee_rate` and `maker_fee_rate` are used, the `market`
   event, `Report::row`; `audit.rs`; the market lookup in `feeds.rs` and its tests.
3. `research/sweep.py` and its tests.

## Verified facts (read by the manager's research agent on 2026-12-30)

| Fact | Source | State |
| --- | --- | --- |
| Polymarket BTC 5- and 15-minute Up/Down: taker fee = shares × 0.05 × p × (1 − p), in USDC. Makers pay 0 | docs.polymarket.com/trading/fees | Verified. No effective date shown |
| Polymarket rounds fees to 5 decimals | same page | Verified; the lab does not round |
| Market details carry `feesEnabled` and `feeSchedule {rate, exponent, takerOnly, rebateRate}` | docs.polymarket.com/market-data/market-details | Documented; not seen live by us |
| `fee_rate_bps` was `"0"` in all 5,983 trade messages of one recording | our recording | Meaning unknown. Do not use it as the fee |
| Kalshi: 0.07 taker with the same formula | an earlier note in this repo | **Unverified**: the fee schedule could not be downloaded |

## Required behaviour

**Named fee schedules.** `assumptions.rs` holds a small table. Each entry has an id, venue,
contract, taker rate, maker rate, source, and the date it was checked.

- One entry now: `polymarket-btc-updown-2026-12-30`. Do not add a Kalshi entry: the lab
  supports no Kalshi contract, and its rate is unverified. A changed fee means a new
  entry; never edit an old one.
- New lever `fee_schedule`, default that entry. An unknown id is an error at load that
  lists the known ids.
- `fee_rate` and `maker_fee_rate` stay as optional overrides. If either is given, the
  run is labelled `custom`, even if the numbers match. Existing configs keep working,
  and default results do not change.

**Every result names them.** Append `fees=<id>` or `fees=custom` to the row. The audit gets
an `assumptions` object: the full schedule entry, the rates used, whether they were
overridden, the contract, the settlement model, and the payout per share.

**Contract check.** The lab supports only five-minute BTC Up/Down. A `market` record that
does not last 300 seconds, or has a slug that does not start with `btc-updown-5m-`, stops
the run with an error naming the market. A record without a slug is accepted (older and
synthetic data).

**The recording as evidence.** The recorder adds `fees_enabled` and `fee_schedule` to the
`market` record, copied unchanged from the venue's reply, and leaves each out when the
reply has none. Nothing else in the recording changes. In a replay, compare them with
the run's rates, treating `fees_enabled: false` as a zero rate. Count each market that
disagrees once, in `fee_mismatch=` on the row and in the audit, and print one warning. A
schedule we cannot interpret (such as an exponent other than 1) counts as a mismatch. Do
not change the fee charged. With no recorded fee, say so in the audit (`fee_evidence`:
markets confirmed, mismatched, and without evidence).

**`sweep.py`.** Show `open_cost` for the train and test halves next to `est`, so a setting
with much unsettled money no longer looks flat.

## Acceptance criteria

| ID | Given / when | Observable expected result |
| --- | --- | --- |
| AC1 | Default config; every file in `lab/configs`; `lab/demo` | Same profit, fills and fees as the starting commit. Only new fields differ |
| AC2 | Unknown `fee_schedule` | Error at load, listing known ids |
| AC3 | Only `fee_rate`; only `maker_fee_rate`; both equal to the entry | `fees=custom`, and the audit shows the rates used |
| AC4 | A fee change: the same session under two entries (one a test-only entry) | Each result names its entry; fees match hand calculation |
| AC5 | A 15-minute market; another slug; no slug | Error naming the market; error; accepted |
| AC6 | Recorded fee equal, different, disabled, exponent 2, malformed, absent | Confirmed; mismatch ×4; without evidence. The fee charged never changes |
| AC7 | The same market recorded several times, and later with a changed fee | Counted once; a disagreement at any time makes it a mismatch |
| AC8 | Recorder with a fake reply, with and without the fee fields | Fields copied unchanged; left out. The old reader accepts the new file |
| AC9 | `sweep.py` with fake output including `open_cost` | Both halves shown, columns aligned |
| AC10 | Two identical runs | Identical output |

Expected values by hand. Show that AC4 to AC9 fail on the starting commit where the old
code can express them. If existing tests use a market that breaks the contract check, ask
the manager instead of changing them.

## Verification and handoff

`cargo test --locked --offline`, `python3 -B -m unittest discover -s research -p 'test_sweep.py'`,
`git diff --check`. Return one focused commit, pass/fail per AC with evidence, decisions,
limits, docs now wrong.

Excluded: fee rounding, maker rebates, fees that change inside one run (split it with
`first_window`/`last_window`), Kalshi support, the core, and any live request.

## Outcome, 2026-12-30

Specialist commit `accec60`. All criteria pass. The manager reviewed the change and reran
the combined suite. On the real recording, five configs gave the same output as before
apart from the new fields.

The new row fields sit before `maker_queue=`, because an existing test requires that field
last. Limits: the venue's fee fields have never been seen in a live reply, so the first new
recording should be checked for them. Older recordings hold no fee evidence. Reusing the
`config` block of an audit labels the run `custom`.

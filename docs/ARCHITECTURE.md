# Architecture

How this revision's code works, for someone about to change it. Last checked on
2026-12-30. The source wins if they disagree; fix
this page in the same change. For what is finished, broken, or awaiting review, see
[PLATFORM_STATE.md](PLATFORM_STATE.md). For why, see [decisions/](decisions/).

## Two programs in one binary

`hft` contains two systems that share the log format and a few low-level modules.

| | Trading core | Lab |
| --- | --- | --- |
| Purpose | Watch Kalshi, place and cancel real orders | Record public feeds, test ideas with paper money |
| Code | `src/*.rs` | `src/lab/*.rs` |
| Venues | Kalshi (signed) | Coinbase, Kraken, Polymarket (public, read-only) |
| State machine | `sm.rs`, `StateMachine::update` | `lab/sim.rs`, `Sim::update` |
| Output | Printed quotes, orders, and `Action`s | Printed results table, CSV export |
| Prices | Exact integers | Integer ticks for book levels, `f64` elsewhere |
| Can send orders | **Yes, with real money in prod** | No. It has no order code |

The core has no pricing model. The lab cannot trade, and there is no live paper
mode: the lab records first and backtests afterwards.

## Data flow

```text
TRADING CORE (hft live)                       two threads, one log file

  Kalshi <--> reactor.rs --append--> logs/<time>.log --follow--> sm.rs
                  ^                                                |
                  +------ channel of Action + wake-up <------------+

  hft replay: the finished log goes through sm.rs only. Actions are
  printed and compared, never sent.

LAB (hft lab record, then hft lab backtest)

  Coinbase   --> coinbase.log.gz   --+
  Kraken     --> kraken.log.gz     --+--> merge.rs --> sim.rs --> report / CSV
  Polymarket --> polymarket.log.gz --+      (source.rs, |  ^
                 (one thread each)         validate.rs) v  |  View / Intent
                                                   strategy.rs
```

The loop through the log is the main idea. The core's state machine learns about
its own orders the same way it learns about the market: by reading events. The
reactor logs each action *before* carrying it out.

## Module map

### Shared

| File | Responsibility | Start at |
| --- | --- | --- |
| `eventlog.rs` | Append one JSON line per event, plain or gzip. Stamps local time | `EventLog::write` |
| `event.rs` | Turn a line back into a typed event | `Event::parse`, `Kind` |
| `queue.rs`, `tail.rs` | `EventWriter` / `EventReader` traits; reading a growing file | `FileReader` |
| `net.rs`, `http.rs` | Blocking TCP + TLS; HTTP/1.1 framing | `tls_connect`, `parse_response` |

### Trading core

| File | Responsibility | Start at |
| --- | --- | --- |
| `main.rs` | Commands; wires the two threads together | `live`, `run_state_machine` |
| `reactor.rs` | Non-blocking network loop: sockets, reconnects, REST queue | `Reactor::run`, `drive` |
| `sm.rs` | Books, order status, sequence gaps, the place/cancel exercise | `StateMachine::update` |
| `book.rs`, `fixed.rs` | Kalshi book (bids only); exact price and quantity integers | `Book::apply_delta`, `parse` |
| `action.rs`, `kalshi.rs` | What may be requested; signing and REST request shapes | `Action`, `Credentials` |
| `brti.rs` | Read-only `.log.gz` capture of one Kalshi book plus the BRTI index; fails after 15 s with no data or ping | `record`, `follow` |

### Lab

| File | Responsibility | Start at |
| --- | --- | --- |
| `lab/mod.rs` | `record`, `backtest`, `export`, `audit`, `explain` commands | `cli` |
| `lab/feeds.rs` | One recorder thread per feed, watchdog, market lookup, clean stop on SIGINT, SIGTERM, SIGHUP | `record`, `stopping` |
| `lab/source.rs` | Read one file strictly: order, sequence, end marker, cut-off tails | `Source::next` |
| `lab/merge.rs` | Merge a session's files into one time-ordered stream | `MergedReader` |
| `lab/validate.rs` | Reject malformed messages before the simulator sees them | `message` |
| `lab/results.rs` | Write `backtest --json`: one versioned object with a full-precision result per config. Its header lists every field | `write` |
| `lab/explain.rs` | Tell one market's orders in plain sentences, from `trace.rs` only | `explain` |
| `lab/audit.rs` | Print a manifest: file hashes, settings, coverage, exclusions | `run` |
| `lab/sim.rs` | Simulator: spot, windows, simulated orders, scoring | `Sim::update_parsed`, `evaluate` |
| `lab/assumptions.rs` | Named fee schedules, the one supported contract, comparing recorded fees with the run's | `Fees`, `check_contract` |
| `lab/trace.rs` | Optional record of what happened to every order. The simulator writes it and never reads it | `OrderEventKind` |
| `lab/pmbook.rs`, `lab/paper.rs` | Polymarket book; cash, fills, fees, payouts | `PmBook`, `Paper::buy` |
| `lab/model.rs`, `lab/vol.rs` | P(Up) and the volatility estimate | `prob_up_avg`, `Vol` |
| `lab/strategy.rs`, `lab/config.rs` | Strategies; every setting and its default | `Strategy`, `Config` |

`research/` holds separate Python scripts. They fetch history or read the lab's
CSV; the `brti_*.py` scripts read `brti-record` captures; `kl01_*.py` download and analyze
Kalshi's trade and index history. `research/sweep.py` runs the release binary with `--json` and refuses
any missing or invalid result, so change that format only with a new schema version.

## Life of an event

```json
{"ts":1763661180123456789,"conn":1,"kind":"ws_in","data":"..."}
```

`ts` is **local** time in nanoseconds since 1970, taken when the line is logged.
`data` holds the message as received; exchange timestamps stay inside it.

| `conn` | Meaning |
| --- | --- |
| 0 | Not tied to a connection |
| 1, 2 | Kalshi WebSocket, Kalshi REST |
| 10, 11 | Coinbase, Kraken |
| 20, 21 | Polymarket WebSocket, Polymarket REST |

Lab feed files also carry `lab_version` and `lab_seq` (1, 2, 3...) on every line and
finish with a `feed_end` line. Core and BRTI logs do not. Older lab files without
these fields still replay, with a warning.

Unknown `kind`s become `Kind::Other` instead of failing, so older readers survive
newer logs. The core's `start` event carries the session settings because replay
needs them. The lab's settings come from a separate config file.

**In the core**, `update` applies one event, runs the strategy, and returns actions.

**In the lab**, each event is handled in this order:

1. Play out what happened before this event, in time order: simulated orders and
   cancels arriving, markets closing, and the spot price going stale, each at its own
   time and on the books that earlier events left.
2. Check the replayable events at this timestamp for connection boundaries.
   An order already on its way cannot arrive at the instant a required feed
   disconnects, even if a heartbeat or another feed's update comes first.
   Other arrivals see the pre-event book. A zero-latency decision takes
   effect immediately after the event that prompted it.
3. Apply each recorded event in merge order. A disconnect invalidates the
   affected prices or books at its recorded position. A snapshot before a
   disconnect cannot restore the book after it. Outdated Polymarket updates are ignored, and a skipped
   update number resets the book. A crossed book is excluded
   until its next snapshot, and orders in that market are dropped. A market's first
   official result pays out its shares at once.
4. If `eval_ms` has passed, ask the strategy for `Intent`s. Skip and count the
   evaluation if spot, either book, or the reference price is missing. Each order is
   cut to fit `max_shares` and unreserved cash, counting orders still on the way.

At the end, `finish` classifies each market as official, estimated, conflicting, or
unknown, and keeps their money apart ([rules](tickets/P-03a-outcomes.md#definitions)).

The strategy is asked only when an event comes, so a quiet period delays decisions. It
does not delay orders already sent ([P-05b](tickets/P-05b-arrivals.md)).

## Offline ways to run it

`lab/demo/` is a small synthetic session; see the [README](../README.md) for the
backtest, export, and audit commands. Recorder tests in `lab/feeds.rs` use fake feeds.
There is no offline mode for `hft lab record` itself: it connects to live venues.

## Rules to preserve

1. **No hidden inputs in a state machine.** `sm.rs` and `lab/sim.rs` never read the
   clock, the network, or randomness. "Now" is `ev.ts`.
2. **Ordered collections.** Use `BTreeMap`; `HashMap` order varies between runs.
3. **Ties are deterministic.** The merge orders by `ts`, then by file path.
4. **Log before acting.** Write an outgoing action or message before sending it.
5. **Never guess after a gap.** The core drops its books on a sequence gap or
   disconnect and waits for new snapshots; the lab also excludes untrusted data and
   counts it in `Exclusions`. No reply to an order means `Unknown`.
6. **One writer per log file.**
7. **Secrets stay out of logs.** Mark such headers with `Header::secret`.

## Units

| Quantity | Core | Lab |
| --- | --- | --- |
| Price | `i64`, 1 = $0.0001 | `f64` dollars; book keys `i64`, 1 = $0.001 |
| Quantity | `i64`, 1 = 0.01 contract | `i64` hundredths for simulated fills and resting quantities, `f64` shares for holdings and reports |
| Time | `u64` nanoseconds | Event time in ns; windows in Unix **seconds**; settings in ms |
| Volatility | none | Typical log move per square-root second |

`fixed::parse` rejects extra decimals instead of rounding. Kalshi lists bids only:
best YES ask = $1 − best NO bid.

## Where to extend

| To add | Change | Watch for |
| --- | --- | --- |
| A lab strategy | `lab/strategy.rs`: implement `Strategy`, add a line to `build` | It may use only what is in `View` |
| A lab setting | `lab/config.rs`: field and default | Unknown JSON keys are errors |
| A signal | `View`, computed in `Sim::evaluate` | Use only data already received |
| A public feed | `lab/feeds.rs`: `ALL_FEEDS` and a new `conn`; handle it in `lab/sim.rs` | Needs the watchdog; ask before running it live |
| A core action | `action.rs`, `Reactor::execute`, `sm.rs` | Can move real money; needs explicit scope |
| An event kind | `Kind` in `event.rs` | Old recordings must still parse |

## Known limits of the design

- The core's threads communicate through a file. If either thread fails, `live` stops
  with an error. Orders already handed to the network thread may still be sent, and
  nothing is canceled: check the exchange (L-01).
- The core prints fills but keeps no positions, and does not see orders left
  open by an earlier run (L-01). It has no central risk limits (L-02).
- The lab is built around five-minute BTC Up/Down markets (P-09, P-12).
- Maker fills assume first place in line unless `maker_queue` is `back`, and neither case
  is a limit on what would really happen ([P-05c](tickets/P-05c-queue-bounds.md)).
- Lab money is floating point (P-04).
- Binary WebSocket messages are logged as a length only.
- Blocking connections have time limits (`net.rs`), except DNS and the lab's WebSocket
  upgrade and writes. A silent server can still hold a lab recorder thread there, so a
  second Ctrl-C or SIGTERM force-quits. SIGKILL and power loss still cut a recording off.

Ticket IDs refer to the [backlog](PLATFORM_BACKLOG.md).

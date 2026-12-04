# Primer: what we've built so far

This is a step-by-step recap of the project up to the start of step 4. It
explains each piece in plain words. You don't need to read any code to follow
it, but each section says which file to look at if you want to.

---

## The big idea in one picture

```
   Kalshi's servers
         │
         │  messages come in over the internet
         ▼
 ┌───────────────────┐
 │  network thread   │   talks to Kalshi, and writes down EVERYTHING
 └───────────────────┘
         │
         ▼
   logs/<time>.log      a file: one line per thing that happened
         │
         ▼
 ┌───────────────────┐
 │   state machine   │   reads the file, line by line, and keeps track
 └───────────────────┘   of what the market looks like right now
         │
         ▼
   prints prices (later: decides to buy or sell)
```

Three rules hold everything together:

1. **Write everything down.** Every message in and out goes into the log file
   the moment it happens.
2. **The state machine only reads the log.** It never touches the network or
   the clock.
3. **So we can replay.** Feed an old log file back into the state machine and
   you get exactly the same result, every time. That's how you debug a
   trading system: re-run the exact moment something went wrong.

---

## Step 0: Setup

**What we did:**
- Installed Rust, the programming language we're using. `cargo` is its tool
  for building and running code.
- Made a git repository (a history of every change) and put it on GitHub at
  `github.com/JustinOLee/hft`. **The repo is public**, so anyone can see it.
- Told git to **ignore** secret files (`secrets/`, `*.pem`, `.env`) and log
  files (`*.log`), so they can never be uploaded by accident.

**Commands you'll use:**
```
cargo build                 # compile the program
cargo test                  # run the automatic checks
cargo run -- live <TICKER>  # run it for real
git status                  # see what changed
```

---

## Lesson 1: Talking to a server by hand

**File:** git history, commit "Lesson 1"

**What we did:** you wrote a program that opened a connection to
`example.com` and sent this, as plain text:

```
GET / HTTP/1.1
Host: example.com
Connection: close
(blank line)
```

The server answered with a web page.

**What you learned:**
- **TCP** is a pipe for bytes between two computers. You write bytes in one
  end and they come out the other end, in order.
- **HTTP** is just text sent through that pipe. The blank line at the end
  means "my request is done." Without it, both sides wait for each other
  forever, which is what you saw when your program hung.
- **A read returns whatever has arrived so far**, not "one message." You got
  932 bytes in one read, but it could just as easily have come in 10 pieces.
  So you always collect bytes into a buffer and look for where a message ends.
  This idea comes back over and over. It's called **framing**.
- There are three ways HTTP marks where a response body ends:
  `Content-Length: N`, chunked encoding (size, data, size, data, 0), or the
  server hanging up.

---

## Step 1: Connect and log everything

**Files:** `src/ws.rs`, `src/eventlog.rs`

**What it does:** opens a live connection to the exchange and writes every
event to a log file.

**The layers of a connection**, from the bottom up:

| Layer | What it does | Who handles it |
|---|---|---|
| TCP | the byte pipe | Rust's standard library |
| TLS | encrypts the pipe and checks we're talking to the real server | `rustls` library |
| HTTP upgrade | one request that says "let's switch to websocket" | we wrote this by hand |
| WebSocket | splits the pipe into separate messages | `tungstenite` library |

Each layer costs time. It took about 0.6 seconds before the first message
arrived. That's why trading systems open connections once and keep them open.

**The log file** (`logs/<time>.log`) has one line per event, written as JSON:

```
{"ts":1795288777989465000,"conn":1,"kind":"ws_in","data":"..."}
```

- `ts`: when it happened, in nanoseconds (billionths of a second) since 1970
- `conn`: which connection
- `kind`: what happened (`tcp_open`, `http_request`, `ws_in`, `ws_out`, ...)
- `data`: the exact message

**Two rules for writing the log:**
- Incoming messages: write them down the moment they arrive.
- Outgoing messages: write them down *before* sending.

That way, if the program crashes, the log never claims we sent something we
didn't, and never misses something that arrived.

**Libraries rule:** we only use libraries that do pure computation (encryption,
message framing, JSON). We open sockets and decide when to read and write
ourselves. These are called "sans-io" (French for "without input/output")
libraries.

---

## Step 2: A state machine that tracks the market

**Files:** `src/sm.rs`, `src/tail.rs`, `src/event.rs`, `src/main.rs`

**What it does:** two threads (two things running at once):
- the **network thread** talks to the exchange and writes the log
- the **main thread** reads the log as it grows and feeds each line to the
  state machine

They share nothing except the file.

**State machine** sounds fancy but it's simple: a thing that remembers some
facts (connection status, the order book) and updates them one event at a
time, through one function: `update(event)`.

**The golden rule:** `update` may only use the event it's given and what it
already remembers. No reading the clock, no network, no random numbers. When
it needs "the current time," it uses the event's `ts`.

**Reading a growing file** (`tail.rs`): when we reach the end of the file, the
other thread may be halfway through writing a line. So we keep the half-line
and wait for the rest. It's the same framing problem as Lesson 1, using the
end of a line as the boundary.

**Small details that matter:**
- We use `BTreeMap` instead of `HashMap`. A HashMap lists its contents in a
  different order every time the program runs, which would quietly break
  replay.
- If the connection drops, we **throw away the order book**. The real market
  keeps moving and ours wouldn't. A stale book is worse than no book.

---

## Step 3: Replay

**Files:** `src/main.rs`, `scripts/check_replay.sh`

**What it does:** `hft replay <file>` runs the state machine over an old log
file, with no network.

**The test:** run live for 30 seconds, then replay the file it wrote. The
printed output must be **exactly identical**, byte for byte.

```
scripts/check_replay.sh 30 <TICKER>
```

It passed on the first try because steps 1 and 2 followed the rules. To prove
the test catches the mistake it's meant to catch, we made the state machine
read the clock on purpose. Every line came out different. Then we undid it.

**Why this matters:** later, when the program does something strange with
real money, you can replay that exact session, add print statements, and
step through it until you find the bug. Without replay, the bug may never
happen again in front of you.

---

## The switch to Kalshi

We started on Hyperliquid (a crypto exchange). Its rules don't allow people
in the US, and you're in Texas. So we switched to **Kalshi**, a US-regulated
exchange for yes/no questions ("Will player X win this match?"). Everything
above stayed the same. Only the parts that talk to the exchange changed.

### How Kalshi markets work

- Each market is a yes/no question.
- A **YES contract** pays **$1** if the answer is yes, and $0 if not.
- A **NO contract** pays $1 if the answer is no.
- So a price is also a probability: YES at $0.20 means the market thinks
  there's about a 20% chance.

### The order book

The **order book** is the list of everyone's offers to buy and sell.

- **Bid** = an offer to buy. **Ask** = an offer to sell.
- **Best bid** = the highest offer to buy. **Best ask** = the lowest offer to
  sell. The gap between them is the **spread**.
- **Mid** = halfway between the best bid and best ask.

Kalshi only lists bids, on both sides: "buy YES at 20¢" and "buy NO at 79¢".
Buying NO at 79¢ is the same as selling YES at 21¢, because YES + NO always
equals $1. So:

```
best YES ask = $1.00 − best NO bid
```

**File:** `src/book.rs`

### Exact prices (no decimals in the computer)

Computers store normal decimal numbers ("floats") slightly inaccurately:
0.1 + 0.2 comes out as 0.30000000000000004. That's not acceptable for
prices. So we store prices as **whole numbers of tiny units**:

```
$0.5600   →  5600   (units of $0.0001)
300.00 contracts  →  30000   (units of 0.01 contracts)
```

Whole-number math is exact, and it gives the same answer on every computer.

**File:** `src/fixed.rs`

### Snapshot, then changes

Kalshi sends the full order book once (a **snapshot**), then only the
**changes** (**deltas**): "the quantity at 56¢ went down by 3."

Each message has a **sequence number**: 1, 2, 3, 4... If we ever see 5 right
after 3, message 4 got lost, and our copy of the book is now quietly wrong.
When that happens we throw the book away until a fresh snapshot arrives.

### Proving who we are (signing)

Kalshi needs to know it's really you, even just to watch prices. You made a
**key pair** on Kalshi's website:
- Kalshi keeps the **public key**.
- You keep the **private key** (`secrets/kalshi-prod.pem`). **Never share it.**

When we connect, we take the current time plus the request, for example
`1795288777989GET/trade-api/ws/v2`, and **sign** it with the private key. Kalshi
checks the signature with the public key. The time is included so that an old
signature stops working after 30 seconds.

The log file shows `<redacted>` in place of the key ID and signature, so the
log can never leak them.

**Files:** `src/kalshi.rs`, `secrets/kalshi.env` (your settings),
`kalshi.env.example` (the blank template that goes on GitHub)

### Checking our own work

On the first real run, we got 653 book changes but only 3 printed lines. That
looked like a bug. So we rebuilt the books with a completely separate Python
script. It agreed: the best prices just hadn't moved. All the activity was
deeper in the book. **Checking a result with a second, independent method** is
a habit worth keeping.

---

## Step 4: The state machine can act

**Files:** `src/action.rs`, `src/http.rs`, `src/net.rs`, `src/main.rs`, `src/sm.rs`

**What it does:** `update(event)` now returns a list of **actions**:

| Action | Meaning | Sent over |
|---|---|---|
| `place` | put an order in the book | REST (an HTTP request) |
| `cancel` | take an order out | REST |
| `resync` | "send me fresh order books" | websocket |

Usually the list is empty.

**How an action travels:**
```
state machine ──(channel)──► network thread ──► writes "action" to the log
                                             └─► sends it to Kalshi
```
A **channel** is a queue between two threads: one end puts things in, the
other takes them out.

**The state machine learns what happened the same way it learns everything:
from the log.** It sees its own `action` line come back, so it knows the
order is **pending** (asked for, not yet confirmed). Then Kalshi's answer
arrives, and the order becomes accepted, resting, canceled and so on.

**A hand-written HTTP client** (`http.rs`). Kalshi takes orders as normal
HTTP requests. We keep the connection open between requests ("keep-alive")
to save setup time, which means we must find where each response ends using
`Content-Length` or chunked encoding: Lesson 1 again. The tests feed it
responses 3 bytes at a time to prove it doesn't assume a whole message
arrives in one read.

**A stopgap in the network loop.** The network thread used to wait forever
for the next websocket message. Now it waits at most 5 milliseconds, then
checks for actions, then goes back to waiting. Step 7 replaces this with a
proper design.

**Settings are inputs too.** The first line of the log (`start`) now records
the session's settings. Replay reads them from there, so it always uses
exactly what the live run used.

**How we tested it without spending money:**
- `hft balance` sends one signed request ("what's my balance?") and prints
  the answer.
- `hft live --test-resync <TICKER>` makes the state machine ask for fresh
  order books once, right after the first one arrives. That sends a real
  action through the whole path, and replay still matches.

---

## Step 5: The first real order

**Files:** `src/sm.rs` (the `run_place_cancel` function), `src/main.rs`

**What it does:** `hft live --place-cancel <TICKER>` runs a tiny strategy:

1. Wait until we can see the market's order book.
2. Place a **post-only bid for 1 YES contract at 1¢**. "Post-only" means:
   if this order would trade immediately, reject it instead. 1¢ is far
   below the market, so the order just sits in the book. Even in the worst
   case it would cost one cent.
3. When Kalshi says the order is **resting** (sitting in the book), cancel it.
4. When Kalshi says it's **canceled**, stop.

**A trap we avoided: asking twice.** After the state machine decides to
cancel, it takes a moment for its own `cancel` action to come back through
the log. Other events (book changes) can arrive in between. If the strategy
only looked at "what does Kalshi say the order's status is?", it would see
"still resting" and send another cancel, and another. So the strategy keeps
its own note of **what it has asked for** (`Placed`, `Canceling`), which
runs ahead of **what Kalshi has confirmed**. Remembering both is a big theme
of trading systems.

**Another trap: news arriving out of order.** Kalshi tells us about our
order on two different connections: the REST reply ("accepted") and the
websocket feed ("resting"). They can arrive in either order. So an order's
status only ever moves **forward**: once we know it's resting, a late
"accepted" doesn't drag it back.

**Testing it before using real money:** `hft replay --place-cancel <old log>`
runs the strategy on a log recorded *without* it. It printed exactly one
`place` action and then waited (that old log never confirms the order). Good.

**The real run** (Kalshi production, real account):

| Time | What happened |
|---|---|
| 0.00 s | start |
| 0.19 s | websocket open, subscribed to the book and to our own orders |
| 0.24 s | state machine: **place** (buy 1 at $0.01) |
| 0.24 to 0.37 s | open the REST connection (TCP, then TLS) |
| 0.43 s | Kalshi: **201 Created**, here's the order ID |
| 0.44 s | private feed: order is **resting** |
| 0.45 s | state machine: **cancel** |
| 0.49 s | Kalshi: **200 OK**, reduced by 1.00 |
| 0.50 s | private feed: order is **canceled**. Done. |

A whole round trip, place to cancel, took a quarter of a second. Balance
afterwards: unchanged at $20.01.

**Checking it with replay:** `hft replay --check-actions <log>` compares the
actions the state machine produces during replay with the actions the live
run wrote to the log. Both had exactly the same 2 actions (place, cancel),
and the printed output was byte-for-byte identical. `scripts/check_replay.sh`
now does both checks automatically.

**What the program prints** for an order:
```
ACTION {"action":"place", ... "price":100,"count":100,"post_only":true}
ORDER hft1795298319-1 KXAAAGASD-26NOV22-3.6450 Pending -
ORDER hft1795298319-1 ... Accepted 01a2001e-...
ORDER hft1795298319-1 ... Resting  01a2001e-...
ACTION {"action":"cancel", ...}
ORDER hft1795298319-1 ... CancelPending 01a2001e-...
ORDER hft1795298319-1 ... Canceled 01a2001e-...
DONE place_cancel: placed and canceled hft1795298319-1
```
`hft1795298319-1` is **our** order ID (session number + counter). The long
one is **Kalshi's**. We pick our own so we can recognize the order in every
message without waiting for Kalshi to tell us its ID.

**Privacy note:** the log contains your Kalshi user ID (Kalshi includes it in
order messages). Logs are never committed to git, so it stays on your
computer.

---

## Step 6: Stop and look at what we have

This is a basic trading system:

```
packets in  →  state machine  →  packets out
```

- Everything unpredictable (the network, the clock) is at the **edges**: the
  network thread.
- The middle (the state machine) is **predictable**. Same log in, same
  output and same actions out, every time.
- So whenever something goes wrong, we can replay the exact session and find
  out why.

**What's still rough** (the next steps fix these):

| Problem | Why it matters | Fixed in |
|---|---|---|
| The network loop polls every 5 ms, and blocks during REST requests | wastes time, adds delay | step 7 |
| No timer: the state machine only runs when a message arrives | can't act in a quiet market | step 7 |
| If the connection drops, the program just sits there | can't run for long | step 7 |
| We don't know how long messages wait before we read them | can't measure speed | step 8 |
| Threads talk through a file on disk | slow, a hack | step 9 |

---

## Step 7: A proper network loop (the "reactor")

**Files:** `src/reactor.rs` (new, replaces the old network code), `src/http.rs`

**The problem:** the old network thread used three hacks:
- it waited up to 5 ms on the websocket, then checked for actions, over and over
- while an order request was out, it couldn't read the websocket at all
- if a connection dropped, it just stopped

**The fix: an event loop.** One loop, one thread, that never waits on any
single thing:

```
loop:
    ask the operating system "which connections have something for me?"
        (sleep until one does, OR the next timer tick, OR the state
         machine wakes us up because it has an action)
    for each ready connection: read everything, write what we can
    send any actions the state machine queued
    every second: write a "timer" event
    reconnect anything that dropped
```

This design is called the **reactor pattern**. "Ask the operating system" is
a feature called **kqueue** on Mac and **epoll** on Linux. The `mio` library
gives both one interface.

**New ideas in this step:**

- **Non-blocking sockets.** A read with nothing to read returns the error
  `WouldBlock` right away instead of waiting. That "error" is normal. It
  just means "nothing yet, come back later".
- **Edge-triggered.** The operating system tells us once when a connection
  *becomes* ready. So every time we touch a connection we read until
  `WouldBlock`. Otherwise leftover data could sit there with no second
  reminder.
- **Each connection is its own little state machine:**
  ```
  TcpConnecting → TlsHandshaking → (websocket only: Upgrading) → Open
  ```
  Each time the operating system says a connection is ready, we move it
  forward as far as it can go without waiting.
- **The waker.** When the state machine sends an action, it also "wakes" the
  reactor, so the action goes out immediately instead of at the next timeout.
- **The timer.** Every second the reactor writes a `timer` event to the log.
  The state machine can use it to act when the market is quiet. Because it
  goes in the log, replay sees the same ticks.
- **Reconnecting with backoff.** If a connection drops, wait 1 second and
  reconnect. If that fails, wait 2, then 4, 8 and so on up to 30 seconds.
  Hammering a struggling server makes things worse, and Kalshi turns away
  clients that reconnect too fast. After reconnecting we subscribe again,
  because subscriptions don't survive a reconnect.
- **HTTP framing as a pure function.** `parse_response(bytes)` answers either
  "here's a complete response, and it used N bytes" or "not complete yet".
  It never reads from the network itself, so the reactor and the simple
  `hft balance` tool share the same code and tests.

**Something the logs taught us.** The first run showed this line:
```
10.248s  conn2  tcp_close  connection closed by server
```
**Kalshi closes a REST connection after 10 seconds without a request.** That
hides a real danger: if we send an order at the exact moment Kalshi hangs up,
we get an error and **don't know whether the order went through**. Two fixes:
1. We replace the REST connection ourselves after 8 seconds idle, before
   Kalshi does it. A warm connection is always ready.
2. A new order status, **`Unknown`**: "the request failed with no reply, so
   we don't know." The private order feed tells us the truth later. The old
   code would have said "Rejected", which could have been false while the
   order was actually live.

**A Rust lesson: the borrow checker.** The first version didn't compile:
`cannot borrow conn.inbuf as mutable more than once at a time`. The code tried
to use the connection's encrypted stream and its buffer, both mutably, at the
same time. Rust refuses two mutable references to the same thing at once,
because that's how data races and memory corruption happen in other
languages. The fix was to move the buffer out of the connection, use it, and
put it back (`read_into_inbuf`).

**Tests on the real exchange:**

1. **Watching for 20 s:** both connections opened *side by side* (no more
   waiting in line), 20 timer events, and Kalshi's ping was answered
   automatically. Replay was identical.
2. **A forced disconnect** (`--test-disconnect` drops the websocket 10 s after
   it opens):
   ```
   10.14 s  websocket: tcp_close "test: forced disconnect"
            state machine prints "- - -"  (no book: better than a stale one)
   11.14 s  reconnect (after the 1 s backoff)
   11.35 s  subscribed again, fresh snapshot, prices back
   ```
   The REST connection was recycled every 8 s throughout. Replay was
   identical.
3. **The real order again:**

   | | Step 5 | Step 7 |
   |---|---|---|
   | decide to place → request sent | 130 ms (had to open a connection) | **1.3 ms** (warm connection) |
   | place → canceled, total | 250 ms | **103 ms** |

   What's left is almost all network travel: about 45 ms each way to
   Kalshi. Balance unchanged at $20.01. Replay actions matched.

---

## Step 8: Where does the time go?

**Files:** `scripts/latency.py` (new), `src/main.rs` (`replay --check-actions`)

**The plan's idea:** ask the operating system to stamp every network packet
with the exact moment it arrived (a **kernel timestamp**). Comparing that with
the moment our loop read it shows how long data waits for us.

**What we found: macOS can't do this for TCP.** We tested before building
anything. A small script turned on the `SO_TIMESTAMP` option, read from a web
server, and got no timestamps back. The macOS header file says why: the
option is for "dgram traffic", meaning UDP only, while our connections are
TCP. Linux supports it for TCP, so this is for later, on a Linux machine.
**Lesson: test the risky assumption first, with the smallest possible
experiment.**

**What we measure instead**, all from the log:

| What | How | Result |
|---|---|---|
| Kalshi → us | Kalshi stamps some messages with `sending_ts_ms`. Our receive time minus that. | about **−42 ms**, varying by only **2 ms** |
| REST round trip | request written → response complete | **42–48 ms** |
| Our own delay | trigger event arrives → action reaches the network thread | **1.4–3.4 ms** |

**How to read these:**
- **Kalshi → us is negative.** That's impossible as a travel time, so it
  means **our clock is behind Kalshi's**. Two computers' clocks never agree
  exactly, and the difference here is bigger than the travel time. The
  useful part is the *spread*: it barely changes (2 ms), so the network path
  is very steady.
- **About 45 ms each way** to Kalshi's servers. That's most of our total
  delay, and it comes from physical distance. Professional traders rent
  computers in the same building as the exchange to shrink it.
- **Our own 1 to 3 ms** is mostly the file-reading loop, which sleeps 1 ms
  whenever it reaches the end of the file. That's what step 9 is about.

**Commands:**
```
python3 scripts/latency.py logs/<file>.log
cargo run -- replay --check-actions logs/<file>.log
```

---

## Step 9: A queue between the threads

**Files:** `src/queue.rs` (new), `src/tail.rs`

**What it does:** the two threads now talk only through two small
**interfaces** (Rust calls them **traits**):

```
network thread ──[EventWriter]──► the log ──[EventReader]──► state machine
state machine  ──[ActionSink]─────────────────────────────►  network thread
```

A trait is a promise: "any type that implements `EventWriter` has a `write`
method." The reactor only knows it has *some* `EventWriter`. Today that's the
log file. Tomorrow it could be something much faster, and the reactor and
state machine wouldn't need to change at all.

**The faster version, for later.** `queue.rs` has a TODO describing how to
build your own version of **Chronicle Queue**, a well-known open-source
queue: share memory between the threads instead of going through the disk,
store events in a compact binary format instead of JSON, and have the reader
watch a counter that the writer bumps after each event. That makes a hop
take well under a microsecond, and replay still works because the shared
memory is backed by a file.

**A small experiment: busy-polling.** Step 8 showed our internal delay was
1 to 3 ms, mostly because the file reader slept 1 ms whenever it caught up.
Real trading systems **busy-poll**: a thread checks for new data in a tight
loop and never sleeps. That's fast, but it keeps a CPU core 100% busy. We
did a middle ground: spin for 100 ms after the last new data, then go back
to sleeping.

| | Sleep 1 ms (step 8) | Spin while active (step 9) |
|---|---|---|
| place: trigger → network thread | 3.4 ms | **0.35 ms** |
| cancel: trigger → network thread | 1.4 ms | **0.15 ms** |
| CPU use | – | about 2.5% of one core |

**10 times faster** for almost no CPU. Our own delay is now tiny next to the
~45 ms of network travel to Kalshi.

---

## Checkpoint, then skipping ahead to the lab (step 15 and beyond)

Steps 1–9 are tagged in git as **`checkpoint-1-trading-core`**. To look at
the code exactly as it was then: `git checkout checkpoint-1-trading-core`
(and `git checkout main` to come back).

Instead of going straight to step 10 (market making with real money), we
jumped ahead to the *thinking* part: **how do you predict a market at
all?** The plan is in [LAB.md](LAB.md), and a map of the main kinds of
strategy is in [STRATEGIES.md](STRATEGIES.md).

### Why a "lab"?

To learn what moves a market, you want to try lots of ideas quickly,
on real data, without risking money. So the lab:

1. **records** real public data to files, once, and
2. **backtests**: replays those files through a fake ("paper") trading
   account as often as you like, with different settings.

Because the backtest follows the same rules as our trading state machine
(no clock, no randomness, "now" = the event's time), the same data and the
same settings always give the same answer. So when you change one setting
and the result changes, you know that setting caused it.

### The market: Bitcoin up or down in 5 minutes

Polymarket opens a new market every 5 minutes: *"Will Bitcoin end this
window at or above where it started?"* Up and Down each pay $1 if they win.

We record two things:
- **Coinbase BTC-USD** (the "spot" price: what Bitcoin costs right now)
- **Polymarket's order books** for the current and next window, plus
  which market is which, and how each one ended

Polymarket doesn't let US residents trade, so we only *read* its public
data. Kalshi has a similar market every 15 minutes (`KXBTC15M`), which is
where real money could go later.

### The simplest model that makes sense

If BTC moves randomly, the chance it ends up depends on three things:
how far it is above or below the start price, how much time is left, and
how jumpy it is. With a jumpiness of `sigma` per second, in `t` seconds
BTC typically moves about `sigma × √t`. So:

```
P(up) = Phi( ln(spot / open) / (sigma × √seconds_left) )
```

`Phi` turns "how many typical moves above the start" into a probability:
0 → 50%, +1 → 84%, −2 → 2%. Code: `src/lab/model.rs`.

The jumpiness (**volatility**) is measured from the last few minutes of
Coinbase prices (`src/lab/vol.rs`).

### The paper account

`src/lab/paper.rs` pretends to buy against the **real recorded order
book**: cheapest sellers first, never more shares than were actually
offered, minus a fee. It also waits `latency_ms` before filling, using the
book as it was *then*, because real orders take time to arrive. When the
window ends, each winning share pays $1.

### How we score a forecast

The **Brier score** is the average of `(forecast − outcome)²`. Zero is
perfect, 0.25 is a coin flip. We score our model **and the market's own
price** at the same moments. If the market scores better, it knows more
than our model does, which is what you'd expect at first.

### A surprise: how chatty the feed is

Polymarket sends about **600 order book changes per second** for these
two markets. The traders quoting them adjust constantly. That's about
**1.5 GB per hour** of raw log. Fine for sessions of an hour or two;
long recordings will need compression.

### Research round 1: what 30 days of history taught us

Full write-up: [RESEARCH.md](RESEARCH.md). The lessons, in short:

1. **Read the fine print, with data.** The rules say the market settles on
   a "TWAP" (time-weighted average price), without saying exactly which
   one. We tested six possible rules against 8,600 official results. The
   winner, matching 95% of the time, compares two one-minute averages: the
   last minute of the window vs the minute *before* it began. Fixing the
   model to use that rule helped more than anything else we tried.
2. **The market is hard to beat.** Its prices match reality closely, and
   our model adds nothing the price doesn't already know.
3. **Timing is most of the gap.** Our history only has a BTC price once a
   minute. When that price happened to be fresh, the model was almost as
   good as the market.
4. **Overfitting is real.** A small price bias looked profitable on 20 days
   and lost money on the next 10. Always test on data you didn't tune on.

### Tools added along the way

- **Compressed recordings** (`.log.gz`): ~11× smaller, read back directly.
  Same backtest output, byte for byte.
- **One-pass sweeps:** the backtest reads a session once and feeds every
  config, so trying 20 settings costs little more than one.
- **`hft lab export`:** one CSV row per evaluation, for analysis in Python.
- **`research/`:** Python scripts (standard library only) to download
  history and run the experiments. Rust stays for the trading code; Python
  is quicker for one-off questions about data.

### A lesson from the 8-hour recording: silence isn't success

Half an hour into an 8-hour recording, both BTC price feeds (Coinbase and
Kraken) went silent at the same moment, probably after a brief network
blip. Their connections never closed. They just stopped delivering
anything, and the recorder waited politely for hours. Polymarket's feed
survived only because it reconnects every 5 minutes anyway.

From the inside, **a dead connection looks exactly like a quiet market.**
Real trading systems guard against this in two places, and now so do we:

1. **Watchdog (recorder):** if a feed has been quiet for 5 s, send a ping;
   if nothing at all comes back for 20 s, assume it's dead and reconnect.
2. **Stale-data guard (simulator):** if the BTC price is more than 5 s old,
   don't trade, and cancel resting orders. A bot trading on a frozen price
   is a classic way to lose money fast.

### A bug in that guard, caught by another agent's review

Another agent (Codex) reviewed the code and found a hole in the guard.
There was one shared "last updated" time for the BTC price, and *both*
exchanges reset it. So with the price taken from Coinbase, a healthy
Kraken feed kept saying "fresh!" even while Coinbase was dead. That's the
exact outage above, and the guard would have missed it.

The fix: each exchange keeps its own clock, and the price is only as fresh
as the oldest exchange it's built from. A new test kills each feed in turn
and checks that trading stops. It fails on the old code and passes now.
Lesson: **a safety check needs its own test**, run against the failure it's
meant to catch.

### A tweet, a hunch, and the exact settlement price

A tweet said Kalshi's new binary data format "handed everyone a free $1000
check". The agents' first plan was to measure whether binary messages are
faster to read than JSON. At our size that hardly matters: microseconds.

Reading Kalshi's docs turned up something better. The same page lists
**external feeds**, including **BRTI**, the exact Bitcoin index that Kalshi's
15-minute markets settle on. Until now we used Coinbase as a stand-in, which
gets the result right 97% of the time. Kalshi also serves the index's
**history**.

We checked: averaging BRTI over the last 60 seconds (one value per second)
gives Kalshi's official settlement price **to the cent**, 7 times out of 7.
Lessons: **check what the data *is* before optimizing how fast you read
it**, and read the primary source, not just the tweet about it.

New command: `hft get /trade-api/v2/...` makes one signed, read-only request.

---

## Where we are

| Plan step | Status |
|---|---|
| 1. Connect and log everything | ✅ |
| 2. State machine tracks the book | ✅ |
| 3. Replay gives identical output | ✅ |
| 4. The state machine can act | ✅ |
| 5. Place one real order and cancel it | ✅ |
| 6. Look at what we have | ✅ |
| 7. A proper network loop | ✅ |
| 8. Measure waiting time | ✅ (Mac version; see below) |
| 9. A queue between the threads | ✅ |
| 10. Market making | ⏳ later (needs startup sync + cancel-on-exit first) |
| 15+. The lab: real data, paper money | 🧪 stage 0 (skeleton) done; see LAB.md |

## Review guide: a good place to stop and dig in

Parts 1 to 3 of the plan are done: a small, solid trading system that can
watch markets, place and cancel real orders, survive disconnects, and replay
any session exactly. Part 4 (an actual strategy) builds on all of it, so this
is the best moment for a deep review.

**Size:** about 2,800 lines of Rust in 13 files, 25 automatic tests.

### Suggested reading order

Read top to bottom. Each file builds on the ones above it.

| # | File | Lines | What to look for |
|---|---|---|---|
| 1 | `src/eventlog.rs` | 56 | one line per event, written immediately; the only place the clock is read |
| 2 | `src/event.rs` | 82 | turning a log line back into a Rust `enum` |
| 3 | `src/fixed.rs` | 107 | exact prices as whole numbers; read the tests at the bottom |
| 4 | `src/book.rs` | 100 | YES and NO bids; `best_ask = $1 − best NO bid` |
| 5 | `src/action.rs` | 64 | the three things the state machine can ask for |
| 6 | `src/sm.rs` | 751 | **the heart.** `update()` at the top; the place-cancel strategy near the bottom; tests at the very end |
| 7 | `src/queue.rs`, `src/tail.rs` | 139 | the interfaces between threads; reading a growing file |
| 8 | `src/kalshi.rs` | 207 | signing requests; turning actions into REST calls |
| 9 | `src/http.rs` | 306 | HTTP framing (`parse_response`); tests with 3-byte reads |
| 10 | `src/net.rs` | 84 | TCP + TLS for the simple blocking tool |
| 11 | `src/reactor.rs` | 659 | **the event loop.** `run()` first, then `drive()` |
| 12 | `src/main.rs` | 252 | the commands; how the two threads are wired together |

### Things to try yourself

```
cargo test                                        # all 25 tests
cargo run -- balance                              # one signed request
cargo run -- live <TICKER>                        # watch a market (Ctrl-C to stop)
cargo run -- live --test-disconnect <TICKER>      # watch it reconnect after 10 s
cargo run -- replay logs/<file>.log               # replay any session
cargo run -- replay --check-actions logs/<file>.log
scripts/check_replay.sh 60 --place-cancel <TICKER>   # real order: place, cancel, verify
python3 scripts/latency.py logs/<file>.log        # where the time goes
```

To find an active market: look on kalshi.com, or ask me. The ticker is in
the market's URL.

### Questions worth asking while you read

- In `sm.rs`, where could a bug make the program think it has no order when
  it really has one? (Hint: what happens to orders from a *previous* run?)
- In `reactor.rs`, what happens if Kalshi is slow to answer an order and the
  state machine sends a second one?
- Why does `update()` return actions instead of sending them itself?
- What would break if two threads both wrote to the log?

### Known limitations (honest list)

| Limitation | Why it matters | When to fix |
|---|---|---|
| **Orders from earlier runs are invisible.** On startup we don't ask Kalshi which orders are already open | a crashed run could leave an order resting | before step 10 |
| **Open orders aren't canceled on exit or crash** | same as above | before step 10 |
| No fills or position tracking yet (fills are printed, not counted) | a strategy needs to know what it holds | step 10 |
| A sequence gap on the private order feed only prints a warning | an order update could be missed | step 10/11 |
| Kernel timestamps don't work on macOS | can't measure exactly when packets arrive | on a Linux machine |
| DNS lookups block the event loop briefly | only when (re)connecting | later |
| The event queue is still a file | 0.15–0.35 ms per hop | later (Chronicle-style queue) |
| Only Ed25519 API keys are supported | RSA keys from Kalshi won't load | if ever needed |

### What's next: step 10, market making

Quote a bid and an ask around the mid on one market, with a maximum
position and the "lean" from PLAN.md. That's the first strategy that will
actually trade (and could lose money), so first:
1. On startup, load open orders and positions from Kalshi, and on exit,
   cancel everything (the first two limitations above).
2. Track fills and our position in the state machine.
3. Pick the market and limits together: spread, size, maximum position.

---

## Words to know

| Word | Meaning |
|---|---|
| **TCP** | a reliable pipe for bytes between two computers |
| **TLS** | encryption for that pipe (the "s" in https) |
| **WebSocket** | a long-lived connection where both sides send messages any time |
| **Framing** | figuring out where one message ends and the next begins |
| **Event log** | the file where we write down everything that happens |
| **State machine** | code that remembers facts and updates them one event at a time |
| **Deterministic** | same input → same output, every single time |
| **Replay** | running the state machine over an old log file |
| **Order book** | everyone's current offers to buy and sell |
| **Bid / Ask** | offer to buy / offer to sell |
| **Spread** | the gap between the best bid and the best ask |
| **Mid** | halfway between the best bid and the best ask |
| **Snapshot / Delta** | the whole book / one change to it |
| **Sequence number** | a counter on each message, used to detect lost messages |
| **Private key** | your secret, used to sign requests. Never share it. |
| **Thread** | one line of work in a program. Two threads run at the same time. |
| **Backtest** | running a strategy over recorded data to see how it would have done |
| **Paper trading** | trading with pretend money (against real prices) |
| **Spot price** | what the thing itself costs right now (here: BTC on Coinbase) |
| **Volatility** | how jumpy a price is; how far it typically moves in a given time |
| **Fair value** | what a model thinks a contract is really worth |
| **Edge** | fair value minus the price you pay; your expected profit per contract |
| **Taker / Maker** | taker = trades right away against a resting order; maker = leaves an order resting |
| **Brier score** | how good probability forecasts are; 0 is perfect, 0.25 is a coin flip |
| **Basis** | the gap between two prices for the same thing (Coinbase vs Chainlink) |
| **Overfitting** | tuning settings until they fit past luck instead of a real pattern |

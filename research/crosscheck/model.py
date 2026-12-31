"""A third, small simulator in which every rule the other two disagree on is a switch.

With one setting it must give our simulator's fills, with the other outcometick's. Then
changing one rule at a time shows which rule moved which order. It was written from both
programs' stated rules. It shares no code with either.

Sizes are whole millionths of a share, prices ticks of $0.001, times nanoseconds.
"""

import bisect
import json
from dataclasses import dataclass, replace

LATENCY = 100_000_000
UNIT = 1_000_000
CENT = 10_000  # a hundredth of a share


@dataclass(frozen=True)
class Rules:
    """Ours first, then theirs."""
    refill: bool = False  # shares we bought stay bought; or any new size of the level is all for sale
    exact: bool = False  # sizes in the data rounded down to whole hundredths; or as recorded
    queue: str = "back"  # who is ahead on joining: "front" nobody, "back" everyone at our price or
    #                      better and at least the best bid, "level" those at exactly our price (then, with
    #                      own_gone, less what we bought)
    shorten: bool = False  # only sellers shorten the queue; or it is never longer than what the level shows
    own_gone: bool = False  # the queue of a Down bid is the Up offer at 1 - p, seen from the other side. Buying
    #                         that offer leaves the queue as recorded; or takes our purchase out of it
    walk: bool = False  # better bids of others are charged once, on joining; or by each sale, which starts at
    #                     the best level (and so also serves our own bids by price)
    price_first: bool = False  # a sale serves our own bids by age; or the better price first
    offers: bool = True  # an offer at or below our bid fills it; or never does
    own_cross: bool = False  # Up and Down bids that add up to $1 may both rest; or the second is refused
    cancel_wins: bool = True  # at the same instant an arrival beats a message; or the reverse
    window: int = 0  # a bid ignores sales for so long after arriving, and meets them so long after leaving


FRONT = Rules(queue="front")
BACK = Rules()
OTHER = Rules(refill=True, exact=True, queue="level", shorten=True, own_gone=True, walk=True,
              price_first=True, offers=False,
              own_cross=True, cancel_wins=False)
SHIPPED = replace(OTHER, window=800_000_000)


class Order:
    def __init__(self, o):
        self.id, self.t, self.cancel, self.maker = o["id"], o["t"], o.get("cancel"), o["maker"]
        self.side, self.price, self.left = o["side"], o["price"], o["size"] * CENT
        # One line for both outcomes: a Down bid at p is an Up offer at 1 - p.
        self.kind, self.at = ("bids", self.price) if self.side == "UP" else ("asks", 1000 - self.price)
        self.state, self.ahead, self.counted, self.live_at, self.gone_at = "coming", 0, 0, None, None
        self.fills = []


class Books:
    """The books as recorded. Shared by every set of rules."""

    def __init__(self):
        self.sizes = {s: {"bids": {}, "asks": {}} for s in ("UP", "DOWN")}
        self.prices = {s: {"bids": [], "asks": []} for s in ("UP", "DOWN")}

    def set(self, side, ladder, price, size):
        sizes, prices = self.sizes[side][ladder], self.prices[side][ladder]
        if size > 0:
            if price not in sizes:
                bisect.insort(prices, price)
            sizes[price] = size
        elif price in sizes:
            del sizes[price]
            prices.remove(price)


class Sim:
    def __init__(self, rules, books, orders, end=None):
        self.r, self.b, self.end = rules, books, end
        self.orders = {o["id"]: Order(o) for o in orders}
        self.jobs = []
        for o in self.orders.values():
            self.jobs.append((o.t + LATENCY, 1, o.id))
            if o.maker and o.cancel:
                self.jobs.append((o.cancel + LATENCY, 0, o.id))
        self.jobs.sort(reverse=True)
        self.taken = {"UP": {}, "DOWN": {}}
        self.resting = []  # live, or canceled and still inside the window; in order of arrival
        self.stale = False  # a level we bought from has changed
        self.uncapped = False  # a queue may be longer than its level for another reason than a change of it
        self.drops = []  # what left the Up book within the window: [time, ladder, price, size]

    # ---- what the book shows us

    def round(self, size):
        return size if self.r.exact else size // CENT * CENT

    def offered(self, side, limit):
        """(price, size) we can still buy, cheapest first, up to `limit`."""
        sizes, taken = self.b.sizes[side]["asks"], self.taken[side]
        for p in self.b.prices[side]["asks"]:
            if p > limit:
                return
            n = self.round(sizes[p]) - taken.get(p, 0)
            if n > 0:
                yield p, n

    def level(self, ladder, price):
        """What the Up book shows at one price, for a queue."""
        size = self.b.sizes["UP"][ladder].get(price, 0)
        return max(0, size - (self.taken["UP"].get(price, 0) if ladder == "asks" and self.r.own_gone else 0))

    # ---- arrivals

    def advance(self, t, inclusive):
        while self.jobs and (self.jobs[-1][0] < t or inclusive and self.jobs[-1][0] == t):
            due, new, i = self.jobs.pop()
            o = self.orders[i]
            if self.end is not None and (due >= self.end if self.r.cancel_wins else due > self.end):
                continue
            if not new:
                self.leave(o, due)
            elif not o.maker:
                self.take(o, due)
            else:
                self.join(o, due)

    def leave(self, o, now):
        if o.state == "coming":
            o.state = "cancelled"
        if o.state == "live":
            o.state, o.gone_at = "leaving", now
            if self.r.cancel_wins and not self.r.window:
                self.drop_gone(now + 1)

    def drop_gone(self, now):
        for o in self.resting:
            if o.state == "leaving" and o.gone_at + self.r.window < now:
                o.state = "cancelled"
        self.resting = [o for o in self.resting if o.state in ("live", "leaving")]

    def take(self, o, now):
        got = cost = levels = 0
        for p, n in list(self.offered(o.side, o.price)):
            n = min(n, o.left)
            if n == 0:
                break
            self.taken[o.side][p] = self.taken[o.side].get(p, 0) + n
            o.left -= n
            got, cost, levels = got + n, cost + n * p, levels + 1
        self.uncapped = True
        o.state = "done"
        if got:
            o.fills.append([now, got / UNIT, cost / got / 1000, levels])

    def join(self, o, now):
        if self.r.own_cross and any(x.state == "live" and x.kind != o.kind
                                    and (x.at <= o.at if o.kind == "bids" else x.at >= o.at) for x in self.resting):
            o.state = "own cross"
            return
        if next(self.offered(o.side, o.price), None):
            o.state = "refused"
            return
        o.state, o.live_at = "live", now
        self.uncapped = True
        if self.r.queue == "level":
            o.ahead = self.level(o.kind, o.at)
        elif self.r.queue == "back":
            prices, sizes = self.b.prices[o.side]["bids"], self.b.sizes[o.side]["bids"]
            better = prices[bisect.bisect_left(prices, o.price):] or prices[-1:]
            o.ahead = sum(self.round(sizes[p]) for p in better)
        self.resting.append(o)
        self.resting.sort(key=lambda x: x.id if not self.r.walk else x.live_at)

    def fill(self, o, n, now):
        o.fills.append([now, n / UNIT, o.price / 1000, 1])
        o.left -= n
        if o.left == 0:
            o.state = "filled"

    # ---- one message

    def before(self, now):
        self.advance(now, inclusive=self.r.cancel_wins)
        if self.resting:
            self.drop_gone(now)
        if self.r.window:
            self.drops = [d for d in self.drops if d[0] + self.r.window >= now]

    def shown(self, ladder, price):
        return self.level(ladder, price) if self.r.window and self.resting else None

    def changed(self, side, ladder, price, shown, now):
        """One level has a new size."""
        if self.r.refill and ladder == "asks":
            self.taken[side].pop(price, None)
        elif ladder == "asks" and price in self.taken[side]:
            self.stale = True
        if side == "UP" and self.resting:
            if shown is not None and shown > self.level(ladder, price):
                self.drops.append([now, ladder, price, shown - self.level(ladder, price)])
            if self.r.shorten:
                for o in self.resting:
                    if self.uncapped or o.at == price and o.kind == ladder:
                        o.ahead = min(o.ahead, self.level(o.kind, o.at))
                self.uncapped = False

    def sale(self, ev, now):
        price, size = round(ev["px"] * 1000), self.round(round(ev["size"] * UNIT))
        up, buy = ev["side"] == "UP", ev["taker"] == "BUY"
        kind, at = ("asks" if buy == up else "bids"), (price if up else 1000 - price)
        sign = 1 if kind == "asks" else -1  # lower is better among asks
        hit = [o for o in self.resting if o.kind == kind and sign * o.at <= sign * at]
        if not hit:
            if self.r.walk and self.resting:
                self.spend_drops(kind, sign, at, size)
            return
        if not self.r.walk:
            if self.r.price_first:
                hit.sort(key=lambda o: sign * o.at)
            for o in hit:
                if now < o.live_at + self.r.window:
                    continue
                used = min(size, o.ahead)
                o.ahead -= used
                n = min(size - used, o.left)
                size -= used + n
                if n:
                    self.fill(o, n, now)
            return
        drops = [d for d in self.drops if d[1] == kind and sign * d[2] <= sign * at]
        prices = {p for p in self.b.prices["UP"][kind] if sign * p <= sign * at}
        prices |= {o.at for o in hit} | {d[2] for d in drops}
        for p in sorted(prices, key=lambda x: sign * x):
            size = self.use_drops(drops, p, size)
            passed = used_here = 0
            shown = self.level(kind, p)
            for o in [o for o in hit if o.at == p]:
                used = min(size, max(0, o.ahead - passed))
                size, used_here, passed = size - used, used_here + used, max(passed, o.ahead)
                n = min(size, o.left)
                size -= n
                if now >= o.live_at + self.r.window:
                    o.ahead = max(0, o.ahead - used_here)
                    if n:
                        self.fill(o, n, now)
            size -= min(size, max(0, shown - passed))
            if size == 0:
                break

    def use_drops(self, drops, price, size):
        for d in drops:
            if d[2] == price:
                n = min(size, d[3])
                d[3] -= n
                size -= n
        return size

    def spend_drops(self, kind, sign, at, size):
        """A sale that reaches none of our bids still explains what left the book."""
        drops = [d for d in self.drops if d[1] == kind and sign * d[2] <= sign * at]
        prices = {d[2] for d in drops} | ({p for p in self.b.prices["UP"][kind] if sign * p <= sign * at} if drops else set())
        for p in sorted(prices, key=lambda x: sign * x):
            size = self.use_drops(drops, p, size)
            size -= min(size, self.level(kind, p))

    def after(self, now):
        if self.stale:
            self.stale, self.uncapped = False, True
            for side, taken in self.taken.items():
                if taken:
                    sizes = self.b.sizes[side]["asks"]
                    self.taken[side] = {p: min(n, self.round(sizes[p])) for p, n in taken.items() if p in sizes}
        if self.r.offers:
            for o in sorted(self.resting, key=lambda o: -o.price) if self.r.price_first else self.resting:
                if o.state == "live":
                    self.cross(o, now)
        if self.resting:
            self.resting = [o for o in self.resting if o.state in ("live", "leaving")]
        if not self.r.cancel_wins:
            self.advance(now, inclusive=True)

    def cross(self, o, now):
        """An offer at or below our bid serves the queue, then us. Each share once."""
        asks = self.b.prices[o.side]["asks"]
        if not asks or asks[0] > o.price:
            o.counted = 0
            return
        offers = list(self.offered(o.side, o.price))
        crossing = sum(n for _, n in offers)
        o.counted = min(o.counted, crossing)
        if crossing == o.counted:
            return
        used = min(crossing - o.counted, o.ahead)
        o.ahead -= used
        o.counted += used
        if used:
            for x in self.resting:
                if x is not o and x.side == o.side:
                    x.counted = min(x.counted + used, sum(n for _, n in self.offered(x.side, x.price)))
        want = min(crossing - o.counted, o.left)
        if want <= 0:
            return
        skip, buy = o.counted, want
        for p, n in offers:
            passed = min(n, skip)
            skip -= passed
            n = min(n - passed, buy)
            buy -= n
            if n:
                self.taken[o.side][p] = self.taken[o.side].get(p, 0) + n
        self.uncapped = True
        self.fill(o, want, now)

    def finish(self):
        self.advance(self.end if self.end is not None else 1 << 63, inclusive=True)


def run(groups, orders, all_rules, end=None):
    """Replay one market under several sets of rules. Returns the finished simulators."""
    books = Books()
    sims = [Sim(r, books, orders, end) for r in all_rules]
    nothing = [None] * len(sims)
    for group in groups:
        now = group[0]["ts_ms"]
        for s in sims:
            if s.resting or s.r.window or s.jobs and s.jobs[-1][0] <= now:
                s.before(now)
        for ev in group:
            if ev["kind"] == "trade":
                for s in sims:
                    if s.resting:
                        s.sale(ev, now)
                continue
            side, changes = ev["side"], []
            if ev["snapshot"]:
                for ladder in ("asks", "bids"):
                    new = {round(p * 1000): round(z * UNIT) for p, z in ev["levels"][side][ladder]}
                    for p in list(books.sizes[side][ladder]):
                        if p not in new:
                            changes.append((ladder, p, 0))
                    changes += [(ladder, p, z) for p, z in new.items()]
            else:
                changes = [(ev["ladder"], round(ev["px"] * 1000), round(ev["size"] * UNIT))]
            for ladder, p, z in changes:
                shown = [s.shown(ladder, p) for s in sims] if side == "UP" else nothing
                books.set(side, ladder, p, z)
                for s, was in zip(sims, shown):
                    if side == "UP" and s.resting or ladder == "asks" and p in s.taken[side]:
                        s.changed(side, ladder, p, was, now)
        for s in sims:
            if s.resting or s.stale or s.jobs and s.jobs[-1][0] <= now:
                s.after(now)
    for s in sims:
        s.finish()
    return sims


def grouped(path):
    """The events of one message share its time."""
    group = []
    with open(path) as f:
        for line in f:
            ev = json.loads(line)
            if group and ev["ts_ms"] != group[0]["ts_ms"]:
                yield group
                group = []
            group.append(ev)
    if group:
        yield group

"""The scripted orders: chosen from a seed and the recorded books, never from a fill.

    python3 -B research/crosscheck/orders.py EVENTS_DIR > orders.jsonl

Every order is decided on a recorded message of its own market, at least 3 s from
the market's edges (each market starts with a reconnect) and from the end of the data.
The list itself is derived from the recording, so only its hash is published.
"""

import bisect
import glob
import json
import os
import random
import sys

SEED = 20261231
TAKERS, MAKERS = 400, 500
LATENCY_NS = 100_000_000
S = 1_000_000_000
MARGIN = 3 * S
TAKER_SIZES = [100, 500, 1050, 5000, 20000, 100000, 500000]  # hundredths of a share
MAKER_SIZES = [100, 525, 2000, 10000]
LIFETIMES = [1, 3, 10, 30]  # seconds until we ask to cancel


def wishes(rng, segments):
    """What to do and when, before looking at any price. `segments` are (window, from, to)."""
    total = sum(b - a for _, a, b in segments)

    def moment():
        x = rng.randrange(total)
        for window, a, b in segments:
            if x < b - a:
                return window, a + x
            x -= b - a

    out = []
    for _ in range(TAKERS):
        window, t = moment()
        w = {"window": window, "t": t, "maker": False, "side": rng.choice(["UP", "DOWN"]),
             "size": rng.choice(TAKER_SIZES), "steps": rng.choice([0, 1, 5])}
        out.append(w)
        if rng.random() < 0.2:  # the same order again, to meet the depth we used
            out += [{**w, "t": t + k * S // 2} for k in (1, 2)]
    for _ in range(MAKERS):
        window, t = moment()
        out.append({"window": window, "t": t, "maker": True, "side": rng.choice(["UP", "DOWN"]),
                    "size": rng.choice(MAKER_SIZES), "place": rng.choice(["join", "join", "new", "behind"]),
                    "life": rng.choice(LIFETIMES) * S})
    return sorted(out, key=lambda w: w["t"])


def step(ticks):
    """One cent, or a tenth of one near 0 and 1 where the venue allows it."""
    return 10 if 40 <= ticks <= 960 else 1


class Tops:
    """Best bid and ask of both sides, in ticks of $0.001."""

    def __init__(self):
        self.book = {s: {"bids": set(), "asks": set()} for s in ("UP", "DOWN")}

    def apply(self, ev):
        side = self.book[ev["side"]]
        if ev["snapshot"]:
            for k, levels in ev["levels"][ev["side"]].items():
                side[k] = {round(p * 1000) for p, s in levels if s > 0}
        elif ev["size"] > 0:
            side[ev["ladder"]].add(round(ev["px"] * 1000))
        else:
            side[ev["ladder"]].discard(round(ev["px"] * 1000))

    def best(self, side):
        b = self.book[side]
        return max(b["bids"], default=None), min(b["asks"], default=None)


def price(w, bid, ask, waited):
    """The order's price in ticks, or None to look again at the next message."""
    if bid is None or ask is None:
        return None
    if not w["maker"]:
        return min(ask + w["steps"] * step(ask), 990)
    if w["place"] == "new":  # needs room between the best prices; give up after 20 s
        if bid + step(bid) < ask:
            return bid + step(bid)
        if not waited:
            return None
    return max(bid - step(bid), 1) if w["place"] == "behind" else bid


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


def place(todo, path, last):
    """Turn one market's wishes into orders: (time, order without a number)."""
    tops, waiting, out, times = Tops(), [], [], []
    todo = list(todo)
    for group in grouped(path):
        now = group[0]["ts_ms"]
        times.append(now)
        for ev in group:
            if ev["kind"] == "book":
                tops.apply(ev)
        while todo and todo[0]["t"] <= now:
            waiting.append(todo.pop(0))
        if now > last:
            break
        for w in list(waiting):
            p = price(w, *tops.best(w["side"]), waited=now - w["t"] > 20 * S)
            if p is not None:
                waiting.remove(w)
                out.append({"window": w["window"], "t": now, "side": w["side"], "maker": w["maker"],
                            "size": w["size"], "price": p, "place": w.get("place"), "life": w.get("life")})
    for o in out:  # a cancel is also decided on a message
        life = o.pop("life")
        o["cancel"] = times[bisect.bisect_left(times, min(o["t"] + life, last))] if life else None
    return out


def build(events_dir):
    paths = {int(p[-16:-6]): p for p in glob.glob(os.path.join(events_dir, "events-*.jsonl"))}
    segments = []
    for window, path in sorted(paths.items()):
        with open(path, "rb") as f:
            first = json.loads(f.readline())["ts_ms"]
            f.seek(-100_000, os.SEEK_END)
            end = json.loads(f.readlines()[-1])["ts_ms"]
        segments.append((window, first + MARGIN, end - MARGIN))
    todo = wishes(random.Random(SEED), segments)
    orders = []
    for window, _, last in segments:
        orders += place([w for w in todo if w["window"] == window], paths[window], last)
    return [{"id": i, **o} for i, o in enumerate(orders, 1)]


if __name__ == "__main__":
    for o in build(sys.argv[1]):
        print(json.dumps(o, separators=(",", ":")))

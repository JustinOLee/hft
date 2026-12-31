"""The hand-calculated cases of P-05a, P-05b and P-05c, in a form both simulators can run.

    python3 -B research/crosscheck/cases.py OUT_DIR   # a folder per case, with a recording and orders

Every input is synthetic. One market runs from 1200 to 1500 s. Up starts at `bids` and
`asks`, Down has one distant bid and offer unless a case says otherwise. Orders take 100 ms.

`want` lists each order's fills as (ms, shares, price), worked out by hand from the tickets
for ours and from the other simulator's stated rules for theirs:
front and back are our two queue settings; other is outcometick without its 800 ms window.
"""

import gzip
import json
import os
import sys

START = 1200
MS = 1_000_000


def book(token, bids, asks):
    side = lambda levels: [{"price": p, "size": s} for p, s in levels]
    return {"event_type": "book", "asset_id": token, "bids": side(bids), "asks": side(asks)}


def level(token, side, price, size):
    return {"event_type": "price_change", "price_changes": [
        {"asset_id": token, "side": side, "price": price, "size": size}]}


def trade(side, price, size, token="U"):
    return {"event_type": "last_trade_price", "asset_id": token, "side": side, "price": price, "size": size}


def ask(price, size):
    return level("U", "SELL", price, size)


def bid(price, size):
    return level("U", "BUY", price, size)


def take(ms, shares, price, side="UP"):
    return {"t": ms, "side": side, "maker": False, "size": round(shares * 100), "price": price}


def rest(ms, shares, price, cancel=None, side="UP"):
    return {"t": ms, "side": side, "maker": True, "size": round(shares * 100), "price": price, "cancel": cancel}


def case(why, events, orders, front, back=None, other=None, **books):
    back = front if back is None else back
    return {"why": why, "events": events, "orders": orders, "books": books,
            "want": {"front": front, "back": back, "other": back if other is None else other}}


TEN = [("0.40", "10")]
JOIN = {"bids": [("0.40", "50")], "asks": [("0.50", "100")]}
NEW = {"bids": [("0.39", "50")], "asks": [("0.50", "100")]}
NONE = []

CASES = {
    # P-05a: shares we bought stay bought.
    "a1-same-shares": case(
        "Three orders for 10, 10 for sale, nothing changes", [],
        [take(1000, 10, 400), take(2000, 10, 400), take(3000, 10, 400)],
        [[(1100, 10, .40)], NONE, NONE], asks=TEN),
    "a2-level-grows": case(
        "10 bought, then the level shows 25. Ours: 15 are new. Theirs: a new size is all for sale",
        [(2000, ask("0.40", "25"))], [take(1000, 10, 400), take(3000, 100, 400)],
        [[(1100, 10, .40)], [(3100, 15, .40)]], other=[[(1100, 10, .40)], [(3100, 25, .40)]], asks=TEN),
    "a3-level-shrinks": case(
        "30 of 100 bought, then the level shows 50. Ours: 50 - 30. Theirs: 50",
        [(2000, ask("0.40", "50"))], [take(1000, 30, 400), take(3000, 100, 400)],
        [[(1100, 30, .40)], [(3100, 20, .40)]], other=[[(1100, 30, .40)], [(3100, 50, .40)]], asks=[("0.40", "100")]),
    "a4-level-returns": case(
        "The level disappears and returns with 10: new shares for both",
        [(2000, ask("0.40", "0")), (2500, ask("0.40", "10"))], [take(1000, 10, 400), take(3000, 100, 400)],
        [[(1100, 10, .40)], [(3100, 10, .40)]], asks=TEN),
    "a5-snapshot-again": case(
        "The same level in a new snapshot. Ours: still bought. Theirs: for sale again",
        [(2000, book("U", [("0.38", "100")], TEN))], [take(1000, 10, 400), take(3000, 10, 400)],
        [[(1100, 10, .40)], NONE], other=[[(1100, 10, .40)], [(3100, 10, .40)]], asks=TEN),
    "a6-next-level": case(
        "First level used up, the next one within the limit", [],
        [take(1000, 10, 410), take(2000, 10, 410), take(3000, 25, 420)],
        [[(1100, 10, .40)], [(2100, 10, .41)], [(3100, 20, .42)]],
        asks=[("0.40", "10"), ("0.41", "10"), ("0.42", "20")]),
    "a6-two-levels-at-once": case(
        "15 shares: 10 at 40c and 5 at 41c, average 40.3333c", [], [take(1000, 15, 410)],
        [[(1100, 15, 6.05 / 15)]], asks=[("0.40", "10"), ("0.41", "10")]),
    "a7-offer-below-two-bids": case(
        "Two bids for 10 and one offer of 10 below them. Theirs: an offer never fills a bid",
        [(3000, ask("0.39", "10"))], [rest(1000, 10, 400), rest(2000, 10, 400)],
        [[(3000, 10, .40)], NONE], [[(3000, 10, .40)], NONE], [NONE, NONE], bids=[], asks=[("0.50", "100")]),
    "a8-up-and-down": case(
        "Both outcomes offer 10 at 40c", [], [take(1000, 10, 400), take(2000, 10, 400, "DOWN"), take(3000, 10, 400)],
        [[(1100, 10, .40)], [(2100, 10, .40)], NONE], asks=TEN, down_asks=TEN),
    # P-05b: orders arrive at their own time.
    "b1-quiet-arrival": case(
        "Due at 1100; the price changes 1 ms later, or 1 ms before",
        [(1101, ask("0.40", "0")), (1101, ask("0.45", "10")), (2099, ask("0.45", "0")), (2099, ask("0.46", "10"))],
        [take(1000, 10, 450), take(2000, 10, 450)], [[(1100, 10, .40)], NONE], asks=TEN),
    "b3-due-at-the-end": case(
        "Due 1 ms before the market's end, and exactly at it. Ours: too late at the end. Theirs: in time", [],
        [take(299899, 10, 400), take(299900, 10, 400)],
        [[(299999, 10, .40)], NONE], other=[[(299999, 10, .40)], [(300000, 10, .40)]], asks=[("0.40", "20")]),
    "b6-taker-then-post": case(
        "Due together, taker first: it uses up the offer, so the post-only bid rests. Then 10 are sold",
        [(2000, trade("SELL", "0.40", "10"))], [take(1000, 10, 400), rest(1000, 10, 400)],
        [[(1100, 10, .40)], [(2000, 10, .40)]], bids=[], asks=TEN),
    "b6-post-then-taker": case(
        "Due together, post first: the offer is still there, so it is refused",
        [(2000, trade("SELL", "0.40", "10"))], [rest(1000, 10, 400), take(1000, 10, 400)],
        [NONE, [(1100, 10, .40)]], bids=[], asks=TEN),
    "b7-cancel": case(
        "The cancel arrives at 3100. Sales just before and just after",
        [(3099, trade("SELL", "0.40", "4")), (3101, trade("SELL", "0.40", "4"))], [rest(1000, 10, 400, 3000)],
        [[(3099, 4, .40)]], bids=[], asks=[("0.50", "100")]),
    "b7-cancel-tie": case(
        "A sale at the very instant the cancel arrives. Ours: canceled first. Theirs: the sale first",
        [(3100, trade("SELL", "0.40", "4"))], [rest(1000, 10, 400, 3000)],
        [NONE], other=[[(3100, 4, .40)]], bids=[], asks=[("0.50", "100")]),
    # P-05c: place in line.
    "c1-join": case(
        "50 ahead at 40c. 30 sold, then 30 more",
        [(2000, trade("SELL", "0.40", "30")), (3000, trade("SELL", "0.40", "30"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], **JOIN),
    "c1-join-down-buyer": case(
        "The same, but the takers buy Down at 60c", [(2000, trade("BUY", "0.60", "30", "D")), (3000, trade("BUY", "0.60", "30", "D"))],
        [rest(1000, 10, 400)], [[(2000, 10, .40)]], [[(3000, 10, .40)]], **JOIN),
    "c2-new-price": case(
        "We bid 40c, 1c above 50. Back: those 50 would match us. Theirs: nobody is ahead",
        [(2000, trade("SELL", "0.40", "30")), (3000, trade("SELL", "0.40", "30"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], [[(2000, 10, .40)]], **NEW),
    "c3-better-bids": case(
        "20 at 41c and 30 at 40c. 45 sold and the book shows it, then 15. Both charge the 20 at 41c once",
        [(2000, trade("SELL", "0.40", "45")), (2001, bid("0.41", "0")), (2001, bid("0.40", "5")), (3000, trade("SELL", "0.40", "15"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], bids=[("0.41", "20"), ("0.40", "30")], asks=[("0.50", "100")]),
    "c3-better-bids-each-time": case(
        "As above, but 30 and 30 sold, and the book never changes. Theirs charges the 20 at 41c both times",
        [(2000, trade("SELL", "0.40", "30")), (3000, trade("SELL", "0.40", "30"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], [NONE], bids=[("0.41", "20"), ("0.40", "30")], asks=[("0.50", "100")]),
    "c4-offer-counted-once": case(
        "We bid 40c above 50 at 39c. An offer of 30 at 40c, repeated, then 30 sold. Theirs: nobody ahead, offers never fill",
        [(2000, ask("0.40", "30")), (2500, ask("0.40", "30")), (3000, trade("SELL", "0.40", "30"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], [[(3000, 10, .40)]], **NEW),
    "c5-offer-grows": case(
        "The same, but the offer grows from 30 to 70: 20 more clear the line, then we fill",
        [(2000, ask("0.40", "30")), (3000, ask("0.40", "70"))], [rest(1000, 10, 400)],
        [[(2000, 10, .40)]], [[(3000, 10, .40)]], [NONE], **NEW),
    "c6-others-cancel": case(
        "50 ahead, the level falls to 5, then 12 are sold. Ours: 38 still ahead. Theirs: 5 ahead",
        [(2000, bid("0.40", "5")), (3000, trade("SELL", "0.40", "12"))], [rest(1000, 10, 400)],
        [[(3000, 10, .40)]], [NONE], [[(3000, 7, .40)]], **JOIN),
    "c6-others-join": case(
        "50 ahead, the level grows to 90, then 55 are sold: 5 reach us either way",
        [(2000, bid("0.40", "90")), (3000, trade("SELL", "0.40", "55"))], [rest(1000, 10, 400)],
        [[(3000, 10, .40)]], [[(3000, 5, .40)]], **JOIN),
    "c7-two-bids-one-trade": case(
        "Two bids for 10 at 40c, 15 sold", [(3000, trade("SELL", "0.40", "15"))],
        [rest(1000, 10, 400), rest(2000, 10, 400)],
        [[(3000, 10, .40)], [(3000, 5, .40)]], bids=[], asks=[("0.50", "100")]),
    "c7-better-bid-is-younger": case(
        "Bids for 10 at 40c, then at 41c, and 10 sold at 40c. Ours: the older. Theirs: the better price",
        [(3000, trade("SELL", "0.40", "10"))], [rest(1000, 10, 400), rest(2000, 10, 410)],
        [[(3000, 10, .40)], NONE], other=[NONE, [(3000, 10, .41)]], bids=[], asks=[("0.50", "100")]),
    "c9-fraction": case(
        "0.29, then 10, then 10 sold to a bid for 10",
        [(2000, trade("SELL", "0.40", "0.29")), (3000, trade("SELL", "0.40", "10")), (4000, trade("SELL", "0.40", "10"))],
        [rest(1000, 10, 400)], [[(2000, .29, .40), (3000, 9.71, .40)]], bids=[], asks=[("0.50", "100")]),
    "c10-our-own-purchase": case(
        "50 offered on Up at 60c are the same shares as 50 bid on Down at 40c. We buy 30, then bid for Down at 40c, "
        "and 25 Down are sold. Ours: 50 still ahead. Theirs: 20",
        [(3000, trade("SELL", "0.40", "25", "D"))], [take(1000, 30, 600), rest(2000, 10, 400, side="DOWN")],
        [[(1100, 30, .60)], [(3000, 10, .40)]], [[(1100, 30, .60)], NONE], [[(1100, 30, .60)], [(3000, 5, .40)]],
        asks=[("0.60", "50")], down_bids=[("0.40", "50")], down_asks=[("0.62", "100")]),
    "x2-rounding": case(
        "10.009 shares offered. Ours trades whole hundredths", [], [take(1000, 11, 400)],
        [[(1100, 10, .40)]], other=[[(1100, 10.009, .40)]], asks=[("0.40", "10.009")]),
    "x1-up-and-down-bids": case(
        "Up bid at 45c, then a Down bid at 55c: together $1. Theirs refuses the second as our own cross",
        [(3000, trade("BUY", "0.55", "10", "D")), (4000, trade("SELL", "0.55", "10", "D"))],
        [rest(1000, 10, 450), rest(2000, 10, 550, side="DOWN")],
        [[(3000, 10, .45)], [(4000, 10, .55)]], other=[[(3000, 10, .45)], NONE],
        bids=[], asks=[("0.90", "100")], down_bids=[], down_asks=[("0.90", "100")]),
}


def write(out):
    """One folder per case: a lab recording, and the orders."""
    for name, c in CASES.items():
        d = os.path.join(out, name)
        os.makedirs(d)
        lines = []

        def add(ms, conn, kind, data):
            lines.append(((START * 1000 + ms) * MS, conn, kind, data))

        def say(ms, msg):
            add(ms, 20, "ws_in", json.dumps(msg))

        b = c["books"]
        add(-1000, 21, "market", {"start": START, "end": START + 300, "up_token": "U", "down_token": "D"})
        say(100, [book("U", b.get("bids", [("0.38", "100")]), b["asks"]),
                  book("D", b.get("down_bids", [("0.02", "1")]), b.get("down_asks", [("0.98", "1")]))])
        # Both simulators act on messages, so each decision gets a harmless one.
        moments = {o["t"] for o in c["orders"]} | {o["cancel"] for o in c["orders"] if o.get("cancel")}
        for i, ms in enumerate(sorted(moments)):
            say(ms, level("D", "SELL", "0.99", str(i + 1)))
        for i, (ms, msg) in enumerate(c["events"]):
            say(ms, msg)
        add(400_000, 21, "resolution", {"start": START, "up_won": True})
        lines.sort(key=lambda x: x[0])
        with gzip.open(os.path.join(d, "polymarket.log.gz"), "wt") as f:
            for ts, conn, kind, data in lines:
                f.write(json.dumps({"ts": ts, "conn": conn, "kind": kind, "data": data}) + "\n")
        with gzip.open(os.path.join(d, "coinbase.log.gz"), "wt") as f:
            tick = json.dumps({"type": "ticker", "best_bid": "9999", "best_ask": "10001"})
            f.write(json.dumps({"ts": (START - 2) * 1000 * MS, "conn": 10, "kind": "ws_in", "data": tick}) + "\n")
        with open(os.path.join(d, "orders.jsonl"), "w") as f:
            for i, o in enumerate(c["orders"], 1):
                at = lambda ms: None if ms is None else (START * 1000 + ms) * MS
                f.write(json.dumps({**o, "id": i, "window": START, "t": at(o["t"]), "cancel": at(o.get("cancel"))}) + "\n")


if __name__ == "__main__":
    write(sys.argv[1])

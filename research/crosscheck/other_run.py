"""Run the scripted orders through outcometick's engine. Only ever run inside the sandbox.

    other_run.py ENGINE_DIR IN_DIR OUT_FILE WINDOW_NS

IN_DIR holds events-*.jsonl (convert.py) and orders.jsonl. Its loader, data client and
reports are not used, only its replay class. WINDOW_NS is its trade window: 0, or
800000000 as shipped. Nothing here is its code.
"""

import glob
import json
import os
import sys

LATENCY_NS = 100_000_000
FEE_RATE = 0.05


class Scripted:
    """Sends each order and cancel on the message it was decided on."""

    def __init__(self, orders):
        self.p = {}
        self.todo = sorted([(o["t"], 1, o["id"], o) for o in orders]
                           + [(o["cancel"], 0, o["id"], o) for o in orders if o.get("cancel")], key=lambda x: x[:3])

    def on_event(self, ctx, ev):
        out = []
        while self.todo and self.todo[0][0] <= ctx.now:
            t, new, _, o = self.todo.pop(0)
            assert t == ctx.now, "an order must be decided on a message"
            name = str(o["id"])
            if not new:
                ctx.cancel("c" + name)
                continue
            order = {"side": o["side"], "size": o["size"] / 100, "limit": o["price"] / 1000, "tag": name}
            if o["maker"]:
                order.update(tif="gtc", post_only=True, client_id="c" + name)
            out.append(order)
        return out


def main(engine, src, out, window_ns):
    sys.path.insert(0, engine)
    from otengine import BudgetMonitor, Portfolio
    from otreplay import MarketReplay
    with open(os.path.join(src, "orders.jsonl")) as f:
        orders = [json.loads(line) for line in f]
    results = {o["id"]: {"id": o["id"], "end": "none", "fills": []} for o in orders}
    crossed = 0
    for path in sorted(glob.glob(os.path.join(src, "events-*.jsonl"))):
        window = int(path[-16:-6]) if path[-16:-6].isdigit() else int(path.rsplit("-", 1)[1][:-6])
        mine = [o for o in orders if o["window"] == window]
        market = {"market_id": str(window), "open_ts_ms": window * 10**9, "close_ts_ms": (window + 300) * 10**9,
                  "fee": {"model": "polymarket-taker-v1", "rate": FEE_RATE}}
        account = Portfolio(fees={"mode": "venue"})
        r = MarketReplay(market=market, strategy=Scripted(mine), hooks={"on_book": "on_event", "on_trade": "on_event"},
                         portfolio=account, fill_delay_ms=LATENCY_NS, resting={"allowed": True},
                         budget=BudgetMonitor(limit_micros=1e12))
        r.maker.lag = window_ns
        r.open()
        with open(path) as f:
            for line in f:
                if not r.step(json.loads(line)):
                    break
        records = list(r.maker.by_id.values())
        r.close()
        for row in account.fills:
            if row["filled"] > 0:
                results[int(row["tag"])]["fills"].append(
                    [row["ts_ms"], row["filled"], row["avg_px"], row["fee"], row["levels_walked"]])
        for rec in records:
            results[int(rec.tag)]["end"] = rec.state
        crossed += r.maker.stats["crossed_observations"]
    with open(out, "w") as f:
        for res in results.values():
            f.write(json.dumps(res) + "\n")
    print("orders", len(orders), "filled", sum(bool(r["fills"]) for r in results.values()), "crossed", crossed)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]))

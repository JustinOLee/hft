"""Turn a lab recording into one list of book and trade events per market.

The other simulator and model.py read these; our own simulator reads the
recording itself. Outdated book updates are left out, as our simulator
ignores them (P-01b). A skipped number stops the conversion.

    python3 -B research/crosscheck/convert.py RECORDING_DIR OUT_DIR

Times are the recorder's own clock in nanoseconds. They are stored as `ts_ms`
because that is the field's name in the other simulator, which only compares and
adds times.
"""

import gzip
import json
import os
import sys

POLY_WS = 20


def messages(path):
    """(ts, market record or None, list of websocket messages) for each line."""
    with gzip.open(path, "rt") as f:
        for line in f:
            o = json.loads(line)
            if o["kind"] == "market":
                yield o["ts"], o["data"], []
            elif o["kind"] == "ws_in" and o["conn"] == POLY_WS and o["data"][:1] in ("[", "{"):
                m = json.loads(o["data"])
                yield o["ts"], None, m if isinstance(m, list) else [m]


class Converter:
    def __init__(self):
        self.tokens = {}  # token -> (window start, end, side)
        self.last = {}  # token -> (epoch, seq)
        self.counts = {"events": 0, "outdated": 0}

    def market(self, d):
        self.tokens[d["up_token"]] = (d["start"], d["end"], "UP")
        self.tokens[d["down_token"]] = (d["start"], d["end"], "DOWN")

    def _fresh(self, token, m, snapshot):
        if "seq" not in m:
            return True
        new, old = (m["epoch"], int(m["seq"])), self.last.get(token)
        if not snapshot:
            if old is None:
                raise ValueError("change before any snapshot")
            if new[0] != old[0] or new[1] > old[1] + 1:
                raise ValueError("skipped update")
            if new[1] <= old[1]:
                self.counts["outdated"] += 1
                return False
        elif old and old[0] == new[0] and new[1] < old[1]:
            self.counts["outdated"] += 1
            return False
        self.last[token] = new
        return True

    def convert(self, ts, msgs):
        """Yield (window, event) for each part of one websocket message."""
        for m in msgs:
            kind = m.get("event_type")
            if kind == "price_change":
                for c in m["price_changes"]:
                    at = self._inside(c["asset_id"], ts)
                    if self._fresh(c["asset_id"], c, False) and at:
                        yield at[0], {"kind": "book", "ts_ms": ts, "snapshot": False, "side": at[1],
                                      "ladder": "asks" if c["side"] == "SELL" else "bids",
                                      "px": float(c["price"]), "size": float(c["size"])}
            elif kind == "book":
                at = self._inside(m["asset_id"], ts)
                if self._fresh(m["asset_id"], m, True) and at:
                    levels = {k: [[float(x["price"]), float(x["size"])] for x in m[k]] for k in ("asks", "bids")}
                    yield at[0], {"kind": "book", "ts_ms": ts, "snapshot": True, "side": at[1], "levels": {at[1]: levels}}
            elif kind == "last_trade_price":
                at = self._inside(m["asset_id"], ts)
                if at:
                    yield at[0], {"kind": "trade", "ts_ms": ts, "side": at[1], "taker": m["side"],
                                  "px": float(m["price"]), "size": float(m["size"])}

    def _inside(self, token, ts):
        """The market and side, if the market is open. Each market opens with a new connection."""
        start, end, side = self.tokens[token]
        return (start, side) if start * 10**9 <= ts < end * 10**9 else None


def main(src, out):
    conv, files = Converter(), {}
    for ts, market, msgs in messages(os.path.join(src, "polymarket.log.gz")):
        if market:
            conv.market(market)
        for window, ev in conv.convert(ts, msgs):
            if window not in files:
                files[window] = open(os.path.join(out, f"events-{window}.jsonl"), "w")
            files[window].write(json.dumps(ev, separators=(",", ":")) + "\n")
            conv.counts["events"] += 1
    for f in files.values():
        f.close()
    print(json.dumps(conv.counts))


if __name__ == "__main__":
    main(*sys.argv[1:])

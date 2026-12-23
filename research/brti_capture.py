"""Validate a brti-record session and align the book by local observation time."""
import argparse
import csv
import json
import statistics
from decimal import Decimal
from pathlib import Path

from brti_history import mean

MINUTE = 60_000
QUARTER = 15 * MINUTE


def messages(path, channel, ticker):
    """One socket per file. Reject a broken stream instead of filling its gaps."""
    sid = None
    expected = 1
    last = 0
    ended = False
    with path.open() as rows:
        start = json.loads(next(rows))
        if start["kind"] != "start" or start["data"]["version"] != 1 or start["data"]["ticker"] != ticker:
            raise ValueError(f"{path}: incompatible capture")
        for row in rows:
            event = json.loads(row)
            if ended or event["ts"] < last:
                raise ValueError(f"{path}: time regression or data after end")
            last = event["ts"]
            if event["kind"] == "capture_end":
                ended = event["data"]["ok"]
                if not ended:
                    raise ValueError(f"{path}: failed capture")
            if event["kind"] != "ws_in":
                continue
            frame = json.loads(event["data"])
            if frame["type"] == "subscribed":
                if sid is not None or frame["msg"]["channel"] != channel:
                    raise ValueError("unexpected subscription")
                sid = frame["msg"]["sid"]
                continue
            if sid is None or frame["sid"] != sid or frame["seq"] != expected:
                raise ValueError(f"{path}: expected sid {sid}, seq {expected}")
            expected += 1
            yield last, frame
    if not ended or expected == 1:
        raise ValueError(f"{path}: unfinished or empty capture")


def index_rows(frames):
    previous = None
    for ts, frame in frames:
        msg = frame["msg"]
        raw = json.loads(msg["data"])
        t = raw["time"]
        if (frame["type"] != "cfbenchmarks_value" or msg["index_id"] != "BRTI"
                or raw["id"] != "BRTI" or t % 1000 or previous is not None and t != previous + 1000):
            raise ValueError(f"unexpected BRTI message or time gap at {t}")
        previous = t
        price = Decimal(raw["value"])
        if not price.is_finite() or price <= 0:
            raise ValueError("invalid BRTI price")
        running = msg.get("last_60s_windowed_average_15min")
        yield dict(local_ns=ts, source_ms=t, price=price,
                   source_to_received_ms=msg["received_at"] - t,
                   received_to_send_ms=frame["sending_ts_ms"] - msg["received_at"],
                   local_minus_send_ms=(ts - frame["sending_ts_ms"] * 1_000_000) / 1e6,
                   count=running["window_size"] if running else 0,
                   running=running["value"] if running else "")


def quotes(frames, ticker):
    book = {}
    for ts, frame in frames:
        msg = frame["msg"]
        if msg["market_ticker"] != ticker:
            raise ValueError("wrong market")
        if frame["type"] == "orderbook_snapshot":
            book = {s: {Decimal(p): Decimal(q) for p, q in msg.get(s + "_dollars_fp", [])}
                    for s in ("yes", "no")}
            if any(q <= 0 or not 0 <= p <= 1 for levels in book.values() for p, q in levels.items()):
                raise ValueError("invalid snapshot")
        elif frame["type"] == "orderbook_delta" and book:
            levels = book[msg["side"]]
            p = Decimal(msg["price_dollars"])
            qty = levels.get(p, 0) + Decimal(msg["delta_fp"])
            if not 0 <= p <= 1 or qty < 0 or not qty.is_finite():
                raise ValueError("invalid delta")
            if qty:
                levels[p] = qty
            else:
                levels.pop(p, None)
        else:
            raise ValueError("unexpected message or delta before snapshot")
        bid = max(book["yes"], default=None)
        ask = 1 - max(book["no"]) if book["no"] else None
        yield ts, bid, ask


def align(rows, stream):
    # Ties use the preceding quote. Drain the full stream to verify its end.
    i = n = 0
    prev = (None, None, None)
    for quote in stream:
        while i < len(rows) and rows[i]["local_ns"] <= quote[0]:
            rows[i].update(zip(("book_ns", "bid", "ask"), prev))
            i += 1
        prev = quote
        n += 1
    for row in rows[i:]:
        row.update(zip(("book_ns", "bid", "ask"), prev))
    return n


def report(directory, output):
    with (directory / "book.log").open() as f:
        ticker = json.loads(next(f))["data"]["ticker"]
    rows = list(index_rows(messages(directory / "brti.log", "cfbenchmarks_value", ticker)))
    n = align(rows, quotes(messages(directory / "book.log", "orderbook_delta", ticker), ticker))
    print(ticker, len(rows), "index ticks,", n, "book frames")
    for field in ("source_to_received_ms", "received_to_send_ms", "local_minus_send_ms"):
        values = sorted(r[field] for r in rows)
        print(field, "median", statistics.median(values), "p95", values[(95 * len(values) - 1) // 100])
    prices = {r["source_ms"]: r["price"] for r in rows}
    for row in rows:
        close = row["source_ms"]
        if close % QUARTER or close - MINUTE not in prices:
            continue
        samples = [prices[t] for t in range(close - MINUTE, close + 1, 1000)]
        final = [r for r in rows if close - MINUTE < r["source_ms"] <= close]
        matches = sum(r["count"] == i and r["running"] != "" and
                      abs(Decimal(r["running"]) - sum(samples[1:i+1]) / i) <= Decimal("0.00000001")
                      for i, r in enumerate(final, 1))
        print(close, "live [start,end)", mean(samples[:-1]), "live (start,end]", mean(samples[1:]),
              "reported running", row["running"], "running matches", matches, "/60")
    if output:
        with output.open("x", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--csv", type=Path)
    args = parser.parse_args()
    report(args.directory, args.csv)

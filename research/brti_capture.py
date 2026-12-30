"""Validate a brti-record session and align the book by local observation time."""
import argparse
import csv
import gzip
import json
import statistics
import zlib
from decimal import Decimal
from pathlib import Path

from brti_history import mean

MINUTE = 60_000
QUARTER = 15 * MINUTE
# The recorder's limit (src/brti.rs): Kalshi sends a heartbeat Ping after 10 s
# without data, so longer silence than this cannot be told from a dead socket.
MAX_SILENCE_NS = 15 * 10**9


def log_path(directory, feed):
    """New captures are gzip, old ones plain. Never guess between two files."""
    found = [p for p in (directory / f"{feed}.log", directory / f"{feed}.log.gz") if p.exists()]
    if len(found) != 1:
        problem = "both {0}.log and {0}.log.gz exist" if found else "neither {0}.log nor {0}.log.gz exists"
        raise ValueError(f"{directory}: {problem.format(feed)}")
    return found[0]


def open_log(path):
    """Open a capture as text. A gzip file is checked to its trailer first, so
    damage anywhere in it is reported before any line is used."""
    if path.suffix != ".gz":
        return path.open()
    try:
        with gzip.open(path, "rb") as f:
            while f.read(1 << 20):
                pass
    except (EOFError, gzip.BadGzipFile, zlib.error) as e:
        raise ValueError(f"{path}: damaged or cut-off gzip: {e}") from e
    return gzip.open(path, "rt")


def messages(path, channel, ticker, coverage=None):
    """One socket per file. Reject a broken stream instead of filling its gaps.

    If given, coverage receives what shows the connection was alive: "heard",
    the time of the last data frame or Ping; "silence", the longest wait in ns
    from subscription to capture_end; and "pings", how many were logged."""
    sid = None
    expected = 1
    last = 0
    ended = False
    subscribed = None
    heard = None
    silence = pings = 0
    with open_log(path) as rows:
        start = json.loads(next(rows, "null"))
        if start is None:
            raise ValueError(f"{path}: empty capture")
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
            if event["kind"] == "ws_out":
                subscribed = heard = last
            elif heard is not None and event["kind"] in ("ws_in", "ws_ping", "capture_end"):
                silence = max(silence, last - heard)
                if event["kind"] != "capture_end":
                    heard = last
                pings += event["kind"] == "ws_ping"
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
    if coverage is not None:
        if subscribed is None:
            raise ValueError(f"{path}: no subscription record, liveness cannot be shown")
        coverage.update(heard=heard, silence=silence, pings=pings)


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
    # A book sends nothing while nothing changes, so the last quote can be old
    # and still be the book: in a complete sequence any change in between would
    # have appeared. So book_ns is kept, not expired here; each study picks its
    # own age limit. A sequence alone cannot tell a quiet market from a dead
    # connection; report() does that with the heartbeat Pings. What remains: a
    # stall shorter than the limit can still delay messages, so a ts can be late
    # by up to that long and an old quote can look current meanwhile. The limit
    # bounds gaps between arrivals, not delay: a backlogged connection that
    # keeps delivering late messages passes.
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
    book_log, brti_log = log_path(directory, "book"), log_path(directory, "brti")
    with open_log(book_log) as f:
        start = json.loads(next(f, "null"))
        if start is None:
            raise ValueError(f"{book_log}: empty capture")
        ticker = start["data"]["ticker"]
    rows = list(index_rows(messages(brti_log, "cfbenchmarks_value", ticker)))
    coverage = {}
    n = align(rows, quotes(messages(book_log, "orderbook_delta", ticker, coverage), ticker))
    if coverage["silence"] > MAX_SILENCE_NS:
        problem = (f"{book_log}: book silent for {coverage['silence'] / 1e9:.3f} s, "
                   f"over the {MAX_SILENCE_NS // 10**9} s limit")
        if not coverage["pings"]:
            problem += "; no Pings are logged (older capture?), so liveness cannot be shown"
        raise ValueError(problem)
    # Only a later frame or Ping confirms the connection was still alive. This
    # also covers ticks logged after the book's reader stopped.
    for row in rows:
        if row["local_ns"] > coverage["heard"]:
            row.update(book_ns=None, bid=None, ask=None)
    print(ticker, len(rows), "index ticks,", n, "book frames")
    print(f"longest book silence {coverage['silence'] / 1e9:.3f} s")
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

"""Descriptive, single-market timing diagnostic from brti_capture.py CSV."""
import argparse
import csv
from decimal import Decimal
from statistics import median

NS = 1_000_000_000


def pairs(rows, close_ms):
    """Use the following observed tick as horizon. Exclude close and ties in local time."""
    # A complete diagnostic needs the last pre-close tick for its final
    # response. Validate coverage independently of quote-pair exclusions.
    start = close_ms - 60_000
    ticks = []
    prices = []
    for row in rows:
        t = int(row["source_ms"])
        if not start <= t < close_ms:
            continue
        if t != start + len(ticks) * 1000:
            raise ValueError("missing, duplicate or out-of-order settlement tick")
        if ticks and int(row["local_ns"]) < int(ticks[-1]["local_ns"]):
            raise ValueError("regressing receipt time")
        price = Decimal(row["price"])
        if not price.is_finite() or price <= 0:
            raise ValueError("invalid settlement price")
        ticks.append(row)
        prices.append(price)
    if len(ticks) != 60:
        raise ValueError("incomplete settlement minute")

    # The published running field omits the opening tick. Sum [T-60,t]
    # directly, even when an intermediate tick has no usable quote.
    total = prices[0]
    for i in range(1, 59):
        total += prices[i]
        a, b = ticks[i], ticks[i + 1]
        interval = int(b["local_ns"]) - int(a["local_ns"])
        if not NS // 2 <= interval <= 3 * NS // 2:
            continue
        if not all(r["book_ns"] and r["bid"] and r["ask"] and
                   0 < int(r["local_ns"]) - int(r["book_ns"]) <= NS and
                   Decimal(r["bid"]) < Decimal(r["ask"]) for r in (a, b)):
            continue
        projection = (total + prices[i] * (59 - i)) / 60
        yield projection, a, b, interval


def describe(rows, close_ms, strike):
    changes, intervals = [], []
    excluded = 0
    for projection, a, b, interval in pairs(rows, close_ms):
        if projection == strike:
            excluded += 1
            continue
        sign = 1 if projection > strike else -1
        move = (Decimal(b["bid"]) + Decimal(b["ask"]) - Decimal(a["bid"]) - Decimal(a["ask"])) / 2
        changes.append(sign * move)
        intervals.append(interval / 1e6)
    print("eligible pairs", len(changes), "/58, projection ties", excluded)
    if changes:
        print("median observation interval ms", median(intervals))
        print("toward projected outcome", sum(v > 0 for v in changes),
              "unchanged", changes.count(0), "away", sum(v < 0 for v in changes))
        print("mean signed midpoint change, cents", round(100 * sum(changes) / len(changes), 4))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv")
    parser.add_argument("close_ms", type=int)
    parser.add_argument("strike", type=Decimal)
    args = parser.parse_args()
    with open(args.csv, newline="") as f:
        describe(csv.DictReader(f), args.close_ms, args.strike)

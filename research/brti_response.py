"""Descriptive, single-market timing diagnostic from brti_capture.py CSV."""
import argparse
import csv
from decimal import Decimal
from statistics import median

NS = 1_000_000_000


def pairs(rows, close_ms, max_age_ns=None):
    """Use the following observed tick as horizon. Exclude close and ties in local time.

    max_age_ns drops quotes older than that; None keeps any age. An old quote
    can be valid: a book sends nothing while nothing changes, and
    brti_capture.py has already rejected captures with a missing sequence
    number. That shows no message was lost, not that messages arrived promptly,
    so the age limit is a study choice and results are shown for several."""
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
                   0 < quote_age(r) and (max_age_ns is None or quote_age(r) <= max_age_ns) and
                   Decimal(r["bid"]) < Decimal(r["ask"]) for r in (a, b)):
            continue
        projection = (total + prices[i] * (59 - i)) / 60
        yield projection, a, b, interval


def quote_age(row):
    return int(row["local_ns"]) - int(row["book_ns"])


def summarize(rows, close_ms, strike, max_age_ns):
    """One table row. Eligible, ties and excluded add up to the 58 pairs."""
    changes, intervals, ages = [], [], {}
    ties = 0
    for projection, a, b, interval in pairs(rows, close_ms, max_age_ns):
        if projection == strike:
            ties += 1
            continue
        sign = 1 if projection > strike else -1
        move = (Decimal(b["bid"]) + Decimal(b["ask"]) - Decimal(a["bid"]) - Decimal(a["ask"])) / 2
        changes.append(sign * move)
        intervals.append(interval / 1e6)
        # Neighbouring pairs share a tick; count its quote once.
        for r in (a, b):
            ages[r["source_ms"]] = quote_age(r) / 1e6
    result = dict(limit="none" if max_age_ns is None else f"{max_age_ns // 1_000_000} ms",
                  eligible=len(changes), ties=ties, excluded=58 - len(changes) - ties)
    result.update(dict.fromkeys(("age_median_ms", "age_max_ms", "interval_median_ms",
                                 "toward", "unchanged", "away", "mean_cents"), "-"))
    if changes:
        result.update(age_median_ms=round(median(ages.values()), 3),
                      age_max_ms=round(max(ages.values()), 3),
                      interval_median_ms=round(median(intervals), 3),
                      toward=sum(v > 0 for v in changes), unchanged=changes.count(0),
                      away=sum(v < 0 for v in changes),
                      mean_cents=round(100 * sum(changes) / len(changes), 4))
    return result


def describe(rows, close_ms, strike, extra_age_ms=None):
    rows = list(rows)
    limits = [None, NS] + ([] if extra_age_ms is None else [extra_age_ms * 1_000_000])
    table = [summarize(rows, close_ms, strike, limit) for limit in limits]
    print("quote-age limit, pairs of 58, age of quotes in eligible pairs, midpoint moves")
    cells = [list(table[0])] + [[str(v) for v in row.values()] for row in table]
    widths = [max(map(len, column)) for column in zip(*cells)]
    for line in cells:
        print("  ".join(v.rjust(w) for v, w in zip(line, widths)))


def positive_int(text):
    value = int(text)
    if value <= 0:
        raise argparse.ArgumentTypeError("must be positive")
    return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv")
    parser.add_argument("close_ms", type=int)
    parser.add_argument("strike", type=Decimal)
    parser.add_argument("--max-quote-age-ms", type=positive_int, help="add one more row")
    args = parser.parse_args()
    with open(args.csv, newline="") as f:
        describe(csv.DictReader(f), args.close_ms, args.strike, args.max_quote_age_ms)

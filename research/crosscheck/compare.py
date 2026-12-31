"""Compare the two simulators' fills and name the rule behind every difference.

    python3 -B research/crosscheck/compare.py EVENTS_DIR ORDERS OURS_FRONT OURS_BACK MATCHED SHIPPED

Prints totals only: no row of the result can be traced to a recorded trade.
"""

import argparse
import glob
import itertools
import json
import os
from collections import Counter
from dataclasses import fields, replace

import model

CENT = 0.01
RULES = [f.name for f in fields(model.Rules)]


def load(path):
    rows = {}
    with open(path) as f:
        for line in f:
            row = json.loads(line)
            if row["id"] in rows:
                raise ValueError("duplicate order id")
            rows[row["id"]] = row
    if not rows:
        raise ValueError("empty order list")
    return rows


def same_taker(a, b):
    """The rule fixed in the ticket: 0.01 share per level bought, and $0.0001 in average price."""
    if not a or not b:
        return not a and not b
    levels = max([1] + [x[-1] for x in (a[0], b[0]) if isinstance(x[-1], int)])  # ours does not say
    return abs(a[0][1] - b[0][1]) <= CENT * levels + 1e-6 and abs(a[0][2] - b[0][2]) <= 1e-4 + 1e-9


def exact(a, b):
    return len(a) == len(b) and all(
        x[0] == y[0] and abs(x[1] - y[1]) < 1e-6 and abs(x[2] - y[2]) < 1e-9 for x, y in zip(a, b))


def same_maker(a, b, end_a, end_b):
    return end_a == end_b and len(a) == len(b) and all(
        x[0] == y[0] and abs(x[1] - y[1]) <= CENT + 1e-6 and abs(x[2] - y[2]) < 1e-9
        for x, y in zip(a, b))


def maker_end(end):
    """A partial fill followed by cancellation differs from a completed order."""
    if end in ("Rejected", "rejected_post_only", "rejected_self_cross", "rejected_invalid", "refused", "own cross"):
        return "rejected"
    if end.lower() == "filled":
        return "filled"
    if end.lower() == "cancelled" or end == "leaving":
        return "cancelled"
    raise ValueError("unknown maker outcome")


def differing_rules(a, b):
    return [r for r in RULES if getattr(a, r) != getattr(b, r)]


def ties(paths, orders):
    """How many arrivals fall on the very instant of a message."""
    due = {t + model.LATENCY for o in orders for t in (o["t"], o.get("cancel")) if t}
    return len(due & {g[0]["ts_ms"] for p in paths.values() for g in model.grouped(p)})


def between(ours, theirs, idle=()):
    """Every mix of the two settings: the set of rules taken from `theirs` -> rules. Without the
    `idle` rules, which were shown to have nothing to act on."""
    names = [r for r in differing_rules(ours, theirs) if r not in idle]
    return {frozenset(c): replace(ours, **{r: getattr(theirs, r) for r in c})
            for n in range(len(names) + 1) for c in itertools.combinations(names, n)}


def result(order):
    return order.fills, maker_end(order.state) if order.maker else None


def matches(maker, a, b):
    if maker:
        return same_maker(a[0], b[0], a[1], b[1])
    return same_taker(a[0], b[0])


def causes(maker, by_mix):
    """The smallest sets of their rules that, put into ours, give their result for this order."""
    full = max(by_mix, key=len)
    target = by_mix[full]
    good = [m for m in by_mix if matches(maker, by_mix[m], target)]
    least = min(len(m) for m in good)
    return sorted("+".join(sorted(m)) for m in good if len(m) == least)


def replay(paths, orders, mixes):
    """{order id: {mix: result}} for every mix of rules."""
    out = {o["id"]: {} for o in orders}
    keys = list(mixes)
    for window, path in sorted(paths.items()):
        mine = [o for o in orders if o["window"] == window]
        sims = model.run(model.grouped(path), mine, [mixes[k] for k in keys], (window + 300) * 10**9)
        for k, s in zip(keys, sims):
            for i, o in s.orders.items():
                out[i][k] = result(o)
    return out


def verify(modelled, runs, orders):
    """No attribution is valid until every endpoint is reproduced."""
    ids = {o["id"] for o in orders}
    for name, rows in runs.items():
        if rows.keys() != ids:
            raise ValueError(f"{name}: unexpected or missing orders")
        for o in orders:
            i = o["id"]
            fills, end = modelled[i][name]
            row = rows[i]
            if not exact(fills, row["fills"]) or o["maker"] and end != maker_end(row["end"]):
                raise ValueError(f"{name}: unexplained model mismatch, stopping before attribution")
        print(f"model against {name}: {len(ids)} orders exact", flush=True)


def main(events, orders, front, back, matched, shipped, totals_only=False):
    orders = list(load(orders).values())
    paths = {int(p.rsplit("-", 1)[1][:-6]): p for p in glob.glob(os.path.join(events, "events-*.jsonl"))}
    runs = {"front": load(front), "back": load(back), "matched": load(matched), "shipped": load(shipped)}
    settings = {"front": model.FRONT, "back": model.BACK, "matched": model.OTHER, "shipped": model.SHIPPED}
    if set(paths) != {o["window"] for o in orders}:
        raise ValueError("event windows differ from order windows")
    modelled = replay(paths, orders, settings)
    verify(modelled, runs, orders)

    def get(name, order):
        row = runs[name][order["id"]]
        return row["fills"], maker_end(row["end"]) if order["maker"] else None

    pairs = [("front", "matched"), ("back", "matched"), ("matched", "shipped")]
    tied = ties(paths, orders)
    print(f"arrivals at the instant of a message: {tied}", "" if tied else "(so cancel_wins cannot act)", flush=True)
    mixes = {pair: between(settings[pair[0]], settings[pair[1]], () if tied else ("cancel_wins",)) for pair in pairs}
    # Pairs share most of their mixes, so all are replayed together, each once.
    if not totals_only:
        replayed = replay(paths, orders, {rules: rules for m in mixes.values() for rules in m.values()})
    for a, b in pairs:
        for maker in (False, True):
            some = [o for o in orders if o["maker"] == maker]
            filled = [o for o in some if get(a, o)[0] or get(b, o)[0]]
            wrong = [o for o in some if not matches(maker, get(a, o), get(b, o))]
            same = sum(exact(get(a, o)[0], get(b, o)[0]) for o in filled)
            shares = [round(sum(f[1] for o in some for f in get(x, o)[0]), 2) for x in (a, b)]
            n = len(filled) - sum(1 for o in wrong if o in filled)
            print(f"\n{a} against {b}, {'makers' if maker else 'takers'}: {len(some)} orders, {len(filled)} filled by either, "
                  f"{n} match ({100 * n / max(1, len(filled)):.2f}%), {same} exactly; {len(wrong)} differ; shares {shares}")
            if not wrong or totals_only:
                continue
            by_mix = lambda i: {mix: replayed[i][rules] for mix, rules in mixes[a, b].items()}
            found = [causes(maker, by_mix(o["id"])) for o in wrong]
            print("  rule: orders it alone explains, orders where every smallest set has it, orders where any has")
            for r in differing_rules(settings[a], settings[b]):
                sets = [[r in c.split("+") for c in cs] for cs in found]
                n = sum([r] == cs for cs in found), sum(map(all, sets)), sum(map(any, sets))
                if n[2]:
                    print("  %-12s %4d %4d %4d" % (r, *n))
            print("  smallest sets")
            for cause, count in Counter(" or ".join(cs) for cs in found).most_common():
                print(f"  {count:4}  {cause}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("events", "orders", "front", "back", "matched", "shipped"):
        parser.add_argument(name)
    parser.add_argument("--totals-only", action="store_true", help="check all endpoints and skip the rule search")
    main(**vars(parser.parse_args()))

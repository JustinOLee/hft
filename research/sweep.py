"""Sweep strategy levers over a recording, with an honest train/test split.

Builds a grid of configs, gives each a TRAIN copy (first half of the
session's windows) and a TEST copy (second half), runs them all in ONE
backtest pass, and prints them side by side. Pick settings by the train
column; believe only the test column.

Maker settings run twice, "queue=front" (first in line, hopeful) and
"queue=back" (last, cautious). Back fills each order later or less, but its total
profit can be higher, so the two totals are not a range the truth lies in.

P&L columns count official results only. "est" is the separate P&L of markets
settled by the lab's own price estimate; don't add the two together.
"open_cost" is money paid for shares whose result is unknown or disputed. It is
in neither P&L, so a flat row with a large open_cost has not been judged.
"traded" counts markets with an official result and a fill.

The backtest's --json result is read (schema 1, see src/lab/results.rs), and
checked whole before anything is printed: one missing or doubtful result means
no table. Its market-status and book-update counts cover the whole recording in
both halves, so they are not shown here.

    uv run python research/sweep.py data/s2 [--grid taker|maker|source|all] [--allow-incomplete]
"""

import argparse
import glob
import json
import math
import os
import subprocess
import sys
import tempfile

WINDOW = 300

INTEGRITY = ("sequenced", "legacy_unverified", "incomplete")
# The fields of one schema-1 result, by the kind of value each must hold.
COUNTS = ("fee_mismatch", "fills", "traded_windows", "windows", "official", "estimated", "conflicting",
          "unknown", "unmatched", "unsettled", "late_orders", "forecasts")
AMOUNTS = ("pnl", "est_pnl", "end_cash")
NONNEGATIVE = ("open_cost", "conflict_paid", "fees", "start_cash", "trimmed_shares", "depth_blocked")
EXCLUSIONS = ("missing_spot", "stale_spot", "missing_book", "missing_reference", "ignored_deltas",
              "dropped_orders", "crossed_books", "outdated_updates", "sequence_gaps", "unsequenced_updates")
ORDER_DROPS = ("taker_pending", "maker_pending", "maker_live", "maker_live_hundredths")


def session_span(d):
    """(first window, last window) from the session's start file(s)."""
    starts, ends = [], []
    for p in glob.glob(f"{d}/session*.log"):
        with open(p) as f:
            e = json.loads(f.readline())
        t = e["ts"] // 1_000_000_000
        starts.append(t)
        if e["data"].get("minutes"):
            ends.append(t + e["data"]["minutes"] * 60)
    first = (min(starts) // WINDOW + 1) * WINDOW
    last = (min(ends) // WINDOW - 1) * WINDOW if ends else None
    return first, last


def grids(which):
    g = []
    if which in ("taker", "all"):
        for edge in (0.02, 0.04, 0.06, 0.10):
            for lat in (0, 100, 500, 2000):
                g.append({"strategy": "fair_value_taker", "edge": edge, "latency_ms": lat})
    if which in ("maker", "all"):
        for edge in (0.0, 0.01, 0.02, 0.04):
            for lat in (50, 250, 1000):
                for ev in (250, 1000):
                    g.append({"strategy": "fair_value_maker", "edge": edge, "latency_ms": lat, "eval_ms": ev})
    if which in ("source", "all"):
        for strat, edge in (("fair_value_taker", 0.04), ("fair_value_maker", 0.01)):
            for src in ("coinbase", "kraken", "mean"):
                for model in ("avg60", "point"):
                    g.append({"strategy": strat, "edge": edge, "spot_source": src, "model": model})
    # Every maker setting is run first and last in line: hopeful and cautious.
    return [dict(c, **q) for c in g
            for q in ([{"maker_queue": "front"}, {"maker_queue": "back"}]
                      if c["strategy"] == "fair_value_maker" else [{}])]


def label(c):
    short = {"fair_value_taker": "T", "fair_value_maker": "M"}
    parts = [short.get(c["strategy"], c["strategy"])]
    for k, v in c.items():
        if k != "strategy":
            parts.append(f"{k.replace('_ms','').replace('spot_source','src').replace('maker_queue','queue')}={v}")
    return " ".join(parts)


class BadResult(Exception):
    """The backtest's answer cannot be trusted."""


def require(ok, what):
    if not ok:
        raise BadResult(what)


def is_count(v):
    return type(v) is int and v >= 0  # type(), because True is an int too


def is_amount(v):
    try:
        return type(v) in (int, float) and math.isfinite(v)
    except OverflowError:  # an integer too large for a float
        return False


def reject_constant(name):
    raise ValueError(f"{name} is not JSON")


def check_result(r, config, where):
    """One element of `results` against the config it claims to answer."""
    for k, want in (("name", config["name"]), ("first_window", config["first_window"]),
                    ("last_window", config["last_window"]),
                    ("maker_queue", config.get("maker_queue", "front"))):
        got = r.get(k)
        require(type(got) is type(want) and got == want, f"{where}: {k} is {got!r}, expected {want!r}")
    for k in COUNTS:
        require(is_count(r.get(k)), f"{where}: {k} is not a count: {r.get(k)!r}")
    for k in AMOUNTS + NONNEGATIVE:
        v = r.get(k)
        require(is_amount(v) and (k in AMOUNTS or v >= 0), f"{where}: invalid {k}: {v!r}")
    require(type(r.get("fees_label")) is str, f"{where}: fees_label is not a string")
    require(type(r.get("config")) is dict, f"{where}: config is not an object")
    excluded = r.get("exclusions")
    require(type(excluded) is dict, f"{where}: exclusions is not an object")
    drops = excluded.get("order_drops")
    require(type(drops) is dict, f"{where}: order_drops is not an object")
    for part, keys in ((excluded, EXCLUSIONS), (drops, ORDER_DROPS)):
        for k in keys:
            require(is_count(part.get(k)), f"{where}: {k} is not a count: {part.get(k)!r}")
    for k in ("brier_model", "brier_market"):
        require(k in r, f"{where}: {k} is missing")
        v = r[k]
        ok = v is None if r["forecasts"] == 0 else is_amount(v) and 0 <= v <= 1
        require(ok, f"{where}: {k} is {v!r} with {r['forecasts']} forecasts")


def parse(stdout, configs, allow_incomplete):
    """(integrity, replay cutoff, results in the order of `configs`).

    Raises BadResult unless stdout is one complete schema-1 document that
    answers every config exactly once. Fields it doesn't know are ignored."""
    try:
        require(stdout.endswith("\n"), "no usable JSON result (empty or cut off); "
                                       "if the binary is old, rebuild it: cargo build --release")
        doc = json.loads(stdout, parse_constant=reject_constant)
    except (ValueError, RecursionError) as e:
        raise BadResult(f"no usable JSON result ({e}); if the binary is old, rebuild it: "
                        "cargo build --release")
    require(type(doc) is dict, "no usable JSON result (not an object); rebuild: cargo build --release")
    version = doc.get("schema_version")
    require(type(version) is int and version == 1, f"unsupported schema_version {version!r}")
    integrity = doc.get("integrity")
    require(integrity in INTEGRITY, f"unknown integrity {integrity!r}")
    require("replay_cutoff_ns" in doc, "replay_cutoff_ns is missing")
    cutoff = doc["replay_cutoff_ns"]
    ok = is_count(cutoff) if integrity == "incomplete" else cutoff is None
    require(ok, f"replay_cutoff_ns is {cutoff!r} with integrity {integrity}")
    require(integrity != "incomplete" or allow_incomplete,
            "the result is incomplete, but --allow-incomplete was not given")
    results = doc.get("results")
    require(type(results) is list, "results is not an array")
    found = {}
    for r in results:
        require(type(r) is dict, "a result is not an object")
        i = r.get("config_index")
        require(is_count(i), f"invalid config_index {i!r}")
        require(i < len(configs), f"unexpected config_index {i}")
        require(i not in found, f"duplicate config_index {i}")
        found[i] = r
    for i, config in enumerate(configs):
        require(i in found, f"missing result for config_index {i} ({config['name']})")
        check_result(found[i], config, f"config_index {i} ({config['name']})")
    return integrity, cutoff, [found[i] for i in range(len(configs))]


def brier(v):
    return "-" if v is None else f"{v:.4f}"


def backtest(directory, settings, halves, allow_incomplete):
    """Run every setting on every half in one backtest. See `parse`."""
    bin_ = os.path.join(os.path.dirname(__file__), "..", "target", "release", "hft")
    flags = ["--allow-incomplete"] if allow_incomplete else []
    configs, paths = [], []
    with tempfile.TemporaryDirectory(prefix="sweep-") as tmp:
        for i, c in enumerate(settings):
            for half, (lo, hi) in halves:
                cfg = dict(c, name=f"{i:03d}{half[:2]}", first_window=lo, last_window=hi)
                p = os.path.join(tmp, f"{i:03d}_{half}.json")
                with open(p, "w") as f:
                    json.dump(cfg, f)
                configs.append(cfg)
                paths.append(p)
        try:
            run = subprocess.run([bin_, "lab", "backtest", "--json", *flags, directory, *paths],
                                 capture_output=True, encoding="utf-8", errors="replace")
        except OSError as e:
            sys.exit(f"cannot run the backtest ({e}); build it: cargo build --release")
    sys.stderr.write(run.stderr)  # the backtest's own errors and warnings
    if run.returncode:
        # A binary from before --json answers it with a usage line that lacks it.
        old = "usage:" in run.stderr and "--json" not in run.stderr
        sys.exit(f"backtest failed (exit status {run.returncode})"
                 + ("; the binary is old, rebuild it: cargo build --release" if old else ""))
    try:
        return parse(run.stdout, configs, allow_incomplete)
    except BadResult as e:
        sys.exit(f"unusable backtest result: {e}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dir")
    ap.add_argument("--grid", default="all", choices=("taker", "maker", "source", "all"))
    ap.add_argument("--hours", type=float, help="treat the session as this long (if still recording)")
    ap.add_argument("--allow-incomplete", action="store_true",
                    help="replay a cut-off recording up to the cut (passed to the backtest)")
    a = ap.parse_args()
    # They would replace every config's window range, and so the split.
    for name in ("LAB_FIRST_WINDOW", "LAB_LAST_WINDOW"):
        if name in os.environ:
            sys.exit(f"unset {name}: it would override the train/test split")

    first, last = session_span(a.dir)
    if a.hours:
        last = first + int(a.hours * 3600) // WINDOW * WINDOW - WINDOW
    if last is None:
        sys.exit("session has no planned end; pass --hours")
    split = first + ((last - first) // WINDOW // 2) * WINDOW
    print(f"windows {first}..{last}; train < {split} <= test", file=sys.stderr)

    settings = grids(a.grid)
    halves = (("train", (first, split - WINDOW)), ("test", (split, last)))
    _, cutoff, results = backtest(a.dir, settings, halves, a.allow_incomplete)

    if cutoff is not None:
        print(f"INCOMPLETE: replay stopped at {cutoff} ns")  # results cover only part of the recording
    print(f"{'config':<52} {'train pnl':>10} {'est':>8} {'open_cost':>9} {'fills':>6} {'traded':>6} "
          f"{'test pnl':>10} {'est':>8} {'open_cost':>9} {'fills':>6} {'traded':>6}")
    # Grid order: never ranked by how the test half went.
    for c, pair in zip(settings, zip(results[::2], results[1::2])):
        print(f"{label(c):<52} " + " ".join(
            f"{r['pnl']:>+10.2f} {r['est_pnl']:>+8.2f} {r['open_cost']:>9.2f} {r['fills']:>6} "
            f"{r['traded_windows']:>6}" for r in pair))
    test = results[1]  # the first setting's test half
    print(f"\nforecast Brier on the test half: model {brier(test['brier_model'])}, "
          f"market {brier(test['brier_market'])}")

if __name__ == "__main__":
    main()

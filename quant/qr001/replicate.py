"""QR-001b: which whole-second BRTI window reproduces published KXBTC15M values?

    python3 -B -m quant.qr001.replicate --history DIR

Reads a private history directory and never writes to it. Prints aggregate
JSON only: no tickers, prices or market rows. Standard library only.

For a market boundary T (UTC seconds) the two candidate windows are
  trailing  T-60 .. T-1   (the hypothesis)
  shifted   T-59 .. T     (resembles the live running field)
Prices are integer USD cents, so a window mean is exactly sum/60 cents.
"""

import argparse
import gzip
import hashlib
import io
import json
import platform
import random
import re
import subprocess
import sys
from collections import Counter
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

PINNED = {
    "manifest.json": "3bf8e7888df178cae17e10ea67533f287954f6fb121398cba63c369f51718bc0",
    "markets.json": "9014d7493b09a40dc4481a129418e2760012f38676d449436e535f9e3c5199d1",
    "sample.json": "bb1614310efc8901d35a78f5e4a66cbbf1821d9c0cee1ab5ebdaf380ee9cac31",
}
SEED = "KL-01"
FIRST_DAY, LAST_TRAIN_DAY, LAST_DAY = date(2026, 11, 24), date(2026, 12, 11), date(2026, 12, 29)
SERIES_PREFIX = "KXBTC15M-"
MARKET_SECONDS = 900
SPACING_DEFECTS = ("unparseable_file", "off_grid_time", "out_of_order", "duplicate_time", "missing_slot")
STEP_MS, HOUR_SLOTS = 200, 18000
# Offset of each window's first second from the boundary.
GRIDS = {"trailing": -60, "shifted": -59}


class IntegrityError(Exception):
    """An input does not match its recorded fingerprint. Nothing is scored."""


# --- schedule -----------------------------------------------------------------

def build_schedule(first=FIRST_DAY, last=LAST_DAY):
    """KL-01's seeded sample: per UTC day, four hours, closes at :30, :45, +1:00."""
    rng = random.Random(SEED)
    closes, day = [], first
    while day <= last:
        midnight = int(datetime(day.year, day.month, day.day, tzinfo=timezone.utc).timestamp())
        half = "train" if day <= LAST_TRAIN_DAY else "test"
        for hour in sorted(rng.sample(range(24), 4)):
            for minutes in (30, 45, 60):
                closes.append({"close": midnight + hour * 3600 + minutes * 60,
                               "day": day.isoformat(), "half": half})
        day += timedelta(days=1)
    return closes


def hour_of(close):
    """Start of the sampled hour a scheduled close belongs to (+1:00 belongs back)."""
    return (close - 1) // 3600 * 3600


def index_name(start):
    return "index/" + datetime.fromtimestamp(start, timezone.utc).strftime("%Y%m%dT%H") + ".csv.gz"


# --- input --------------------------------------------------------------------

def read_checked(path, expected, label):
    """Return the bytes that were hashed, so what is parsed is what was checked."""
    try:
        data = path.read_bytes()
    except OSError as e:
        raise IntegrityError(f"{label}: unreadable ({type(e).__name__})") from None
    if hashlib.sha256(data).hexdigest() != expected:
        raise IntegrityError(f"{label}: SHA-256 differs from the recorded value")
    return data


def load(history, pins, schedule):
    """Verify every input before returning any of it."""
    top = {name: json.loads(read_checked(history / name, pins[name], name)) for name in PINNED}
    listed = top["manifest.json"]["files"]
    index = {}
    for start in sorted({hour_of(s["close"]) for s in schedule}):
        name = index_name(start)
        if name not in listed:
            raise IntegrityError(f"{name}: not listed in the manifest")
        index[start] = read_checked(history / name, listed[name]["sha256"], name)
    return top, index


def cents(text):
    """A positive USD decimal string with at most two decimals, else None."""
    if not isinstance(text, str):
        return None
    m = re.fullmatch(r"([0-9]+)(?:\.([0-9]{1,2}))?", text)
    if not m:
        return None
    value = int(m.group(1)) * 100 + int((m.group(2) or "").ljust(2, "0"))
    return value or None


def parse_hour(text, start):
    """Whole-second prices of one index hour, plus what is wrong with the file.

    Returns (prices, bad, defects). `bad` holds seconds (ms) that must not be
    used: duplicated or with an invalid price. A second that is merely absent is
    in neither. Defects elsewhere in the hour are counted but do not remove
    good seconds. A file that cannot be parsed yields no prices at all.
    """
    defects = Counter()
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines or lines[0] != "time_ms,value":
        return {}, set(), Counter(unparseable_file=1)
    first, end = start * 1000, (start + 3600) * 1000
    prices, bad, seen, previous = {}, set(), set(), None
    for line in lines[1:]:
        fields = line.split(",")
        if len(fields) != 2 or not re.fullmatch(r"[0-9]+", fields[0]):
            return {}, set(), Counter(unparseable_file=1)
        t, value = int(fields[0]), cents(fields[1])
        if not first <= t < end or (t - first) % STEP_MS:
            defects["off_grid_time"] += 1
            continue
        if previous is not None and t < previous:
            defects["out_of_order"] += 1
        previous = t
        if t in seen:
            defects["duplicate_time"] += 1
            prices.pop(t, None)  # never choose between two prints
            if t % 1000 == 0:
                bad.add(t)
            continue
        seen.add(t)
        if value is None:
            defects["invalid_price"] += 1
            if t % 1000 == 0:
                bad.add(t)
        elif t % 1000 == 0:
            prices[t] = value
    if len(seen) != HOUR_SLOTS:
        defects["missing_slot"] += HOUR_SLOTS - len(seen)
    return prices, bad, defects


# --- arithmetic ---------------------------------------------------------------

def window_sum(prices, bad, boundary, grid):
    """(sum of 60 prices in cents, "complete"), or (None, why). Never fills gaps."""
    first = (boundary + GRIDS[grid]) * 1000
    seconds = range(first, first + 60_000, 1000)
    if any(t in bad for t in seconds):
        return None, "invalid"
    if any(t not in prices for t in seconds):
        return None, "unavailable"
    return sum(prices[t] for t in seconds), "complete"


def half_up(total):
    """Cents of total/60 for a positive sum."""
    return (total + 30) // 60


def half_even(total):
    whole, rest = divmod(total, 60)
    return whole + (rest > 30 or (rest == 30 and whole % 2 == 1))


def yes_if_rounded(total, strike):
    return "yes" if half_up(total) >= strike else "no"


def yes_if_raw(total, strike):
    return "yes" if total >= strike * 60 else "no"


# --- scoring ------------------------------------------------------------------

def join_markets(markets, schedule):
    """Join by close. A duplicated or malformed market is never scored."""
    wanted = {s["close"] for s in schedule}
    by_close, tickers = {}, Counter()
    for m in markets:
        by_close.setdefault(m.get("close"), []).append(m)
        tickers[m.get("ticker")] += 1
    usable, excluded, absent = [], Counter(), []
    for close in sorted(wanted):
        found = by_close.get(close, [])
        if not found:
            absent.append(close)
            continue
        m = found[0]
        ticker = m.get("ticker")
        if len(found) > 1 or tickers[ticker] > 1:
            excluded["duplicate_market"] += 1
        elif not isinstance(ticker, str) or not ticker.startswith(SERIES_PREFIX):
            excluded["wrong_series"] += 1
        elif m.get("open") != close - MARKET_SECONDS:
            excluded["wrong_duration"] += 1
        elif m.get("status") != "finalized":
            excluded["unreviewable_not_finalized"] += 1
        else:
            usable.append(m)
    unscheduled = sum(len(v) for k, v in by_close.items() if k not in wanted)
    return usable, excluded, absent, unscheduled


def evaluate(markets, prices, bad):
    """Per usable market, what each grid says next to what was published."""
    rows = []
    for m in markets:
        row = {"strike": cents(m.get("strike")), "value": cents(m.get("expiration_value")),
               "result": m.get("result") if m.get("result") in ("yes", "no") else None}
        for grid in GRIDS:
            row[grid] = {"open": window_sum(prices, bad, m["open"], grid),
                         "close": window_sum(prices, bad, m["close"], grid)}
        rows.append(row)
    return rows


# metric -> (window, published fields it needs, predicted, published)
METRICS = {
    "opening_strike": ("open", ("strike",), lambda s, r: half_up(s), lambda r: r["strike"]),
    "expiration_value": ("close", ("value",), lambda s, r: half_up(s), lambda r: r["value"]),
    "outcome": ("close", ("strike", "result"), lambda s, r: yes_if_rounded(s, r["strike"]),
                lambda r: r["result"]),
}


def score(row, grid, metric):
    """("match" | "mismatch" | "unavailable" | "invalid" | "unreviewable", prediction)."""
    window, needs, predict, published = METRICS[metric]
    if any(row[field] is None for field in needs):
        return "unreviewable", None
    total, state = row[grid][window]
    if total is None:
        return state, None
    guess = predict(total, row)
    return ("match" if guess == published(row) else "mismatch"), guess


def grid_tables(rows):
    tables, paired = {}, {}
    for metric in METRICS:
        scored = [{grid: score(row, grid, metric) for grid in GRIDS} for row in rows]
        for grid in GRIDS:
            count = Counter(s[grid][0] for s in scored)
            tables.setdefault(grid, {})[metric] = {
                "comparable": count["match"] + count["mismatch"], "match": count["match"],
                "mismatch": count["mismatch"], "unavailable": count["unavailable"],
                "invalid": count["invalid"], "unreviewable": count["unreviewable"]}
        both = [s for s in scored if all(s[g][1] is not None for g in GRIDS)]
        cross = Counter((s["trailing"][0] == "match", s["shifted"][0] == "match") for s in both)
        paired[metric] = {
            "comparable_on_both": len(both),
            "grids_predict_the_same": sum(s["trailing"][1] == s["shifted"][1] for s in both),
            "both_match": cross[True, True], "trailing_only": cross[True, False],
            "shifted_only": cross[False, True], "neither": cross[False, False]}
    return tables, paired


def sensitivity(rows, grid):
    """Where rounding policy or comparison order could matter, and what was published."""
    out = {}
    for window, field, label in (("open", "strike", "opening_mean"), ("close", "value", "closing_mean")):
        pairs = [(r[grid][window][0], r[field]) for r in rows
                 if r[grid][window][0] is not None and r[field] is not None]
        halves = [(s, v) for s, v in pairs if s % 60 == 30]
        differ = [(s, v) for s, v in halves if half_up(s) != half_even(s)]
        out[label] = {
            "comparable": len(pairs),
            "exact_half_cent": len(halves),
            "half_up_and_half_even_differ": len(differ),
            "published_is_half_up_only": sum(v == half_up(s) for s, v in differ),
            "published_is_half_even_only": sum(v == half_even(s) for s, v in differ),
            "published_is_neither": sum(v not in (half_up(s), half_even(s)) for s, v in differ),
            "match_half_up": sum(v == half_up(s) for s, v in pairs),
            "match_half_even": sum(v == half_even(s) for s, v in pairs),
            "match_unrounded": sum(v * 60 == s for s, v in pairs)}
    cases = [(r[grid]["close"][0], r["strike"], r["result"]) for r in rows
             if r[grid]["close"][0] is not None and r["strike"] is not None and r["result"]]
    split = [c for c in cases if yes_if_raw(c[0], c[1]) != yes_if_rounded(c[0], c[1])]
    out["comparison_order"] = {
        "comparable": len(cases),
        "unrounded_and_rounded_outcomes_differ": len(split),
        "published_follows_unrounded": sum(yes_if_raw(s, k) == res for s, k, res in split),
        "published_follows_rounded": sum(yes_if_rounded(s, k) == res for s, k, res in split),
        "match_unrounded": sum(yes_if_raw(s, k) == res for s, k, res in cases),
        "rounded_mean_equals_strike": sum(half_up(s) == k for s, k, _ in cases),
        "unrounded_mean_equals_strike": sum(s == k * 60 for s, k, _ in cases)}
    return out


def whole_hour_rejection(markets, rows, prices, bad, spacing_hours):
    """What the stricter reading would cost: discard every second of such an hour."""
    gone = {s * 1000 for start in spacing_hours for s in range(start, start + 3600)}
    strict = evaluate(markets, {t: v for t, v in prices.items() if t not in gone}, bad - gone)
    return {"hours_with_spacing_defect": len(spacing_hours),
            "markets_losing_a_window": {
                grid: sum(any(a[grid][w][1] == "complete" and b[grid][w][1] != "complete"
                              for w in ("open", "close"))
                          for a, b in zip(rows, strict))
                for grid in GRIDS}}


def published_consistency(rows):
    """Published fields against each other, with no index data involved."""
    cases = [r for r in rows if None not in (r["strike"], r["value"], r["result"])]
    ties = [r for r in cases if r["value"] == r["strike"]]
    return {"comparable": len(cases),
            "result_follows_value_at_or_above_strike":
                sum(r["result"] == ("yes" if r["value"] >= r["strike"] else "no") for r in cases),
            "exact_ties": len(ties),
            "exact_ties_paid_yes": sum(r["result"] == "yes" for r in ties)}


def aggregate(top, index, schedule):
    prices, bad, defects, defective_hours = {}, set(), Counter(), 0
    spacing_hours = []
    for start, data in sorted(index.items()):
        try:
            text = gzip.GzipFile(fileobj=io.BytesIO(data)).read().decode("ascii")
        except (OSError, EOFError, UnicodeDecodeError):
            text = ""
        hour_prices, hour_bad, hour_defects = parse_hour(text, start)
        prices.update(hour_prices)
        bad |= hour_bad
        defects.update(hour_defects)
        defective_hours += bool(hour_defects)
        if any(hour_defects[kind] for kind in SPACING_DEFECTS):
            spacing_hours.append(start)

    usable, excluded, absent, unscheduled = join_markets(top["markets.json"], schedule)
    rows = evaluate(usable, prices, bad)
    tables, paired = grid_tables(rows)
    scheduled = {s["close"] for s in schedule}
    fields = lambda items: sorted((s["close"], s["day"], s["half"]) for s in items)
    return {
        "coverage": {
            "index_hours_expected": len({hour_of(c) for c in scheduled}),
            "index_hours_verified": len(index),
            "index_hours_with_defects": defective_hours,
            "index_defects": dict(defects),
            "whole_hour_rejection": whole_hour_rejection(usable, rows, prices, bad, spacing_hours),
            "closes_scheduled": len(schedule),
            "markets_present": len(scheduled) - len(absent),
            "markets_absent": len(absent),
            "markets_absent_closes_utc": [
                datetime.fromtimestamp(c, timezone.utc).strftime("%Y-%m-%dT%H:%MZ") for c in absent],
            "markets_scored": len(usable),
            "markets_excluded": dict(excluded),
            "markets_outside_schedule": unscheduled,
            "quarter_past_closes_left_out_by_design": len({hour_of(c) for c in scheduled}),
            "rebuilt_schedule_equals_sample_json": fields(schedule) == fields(top["sample.json"]),
        },
        "grids": tables,
        "paired_grids": paired,
        "sensitivity": {grid: sensitivity(rows, grid) for grid in GRIDS},
        "published_consistency": published_consistency(rows),
    }


def run(history, pins=PINNED, schedule=None):
    schedule = build_schedule() if schedule is None else schedule
    top, index = load(Path(history), pins, schedule)
    result = aggregate(top, index, schedule)
    manifest = top["manifest.json"]
    result["inputs"] = {"sha256": dict(pins), "index_files_hash_checked": len(index),
                        "fetch_code_revision": manifest.get("code_revision"),
                        "manifest_written_utc": manifest.get("written")}
    return result


def provenance():
    here = Path(__file__).resolve().parent

    def git(*args):
        try:
            p = subprocess.run(["git", "-C", str(here), *args], capture_output=True, text=True)
        except OSError:
            return None
        return p.stdout.strip() if p.returncode == 0 else None

    status = git("status", "--porcelain")
    return {"python": platform.python_version(), "code_revision": git("rev-parse", "HEAD"),
            "worktree": None if status is None else ("dirty" if status else "clean"),
            "replicate_py_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest()}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--history", required=True, type=Path, help="private KL-01 history directory")
    args = ap.parse_args(argv)
    try:
        result = run(args.history)
    except IntegrityError as e:
        print(f"integrity check failed, nothing scored: {e}", file=sys.stderr)
        return 2
    result["run"] = provenance()
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())

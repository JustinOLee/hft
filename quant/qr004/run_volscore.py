"""QR-004c Stage B: feed the retained KL-01 index hours to volscore.evaluate().

    python3 -B -m quant.qr004.run_volscore --history DIR --count-only
    python3 -B -m quant.qr004.run_volscore --history DIR --out NEW_FILE

Reads a private history directory and never writes to it. Every input hash is
checked before anything is used (the QR-001b loader). Prints aggregates only.

An index row is (calculation epoch ms, USD price) with no receipt time, so each
whole-second row becomes the tick (time_ms, None, cents) and the clock is
"source". A second that is absent, duplicated or unreadable gets no tick.
"""

import argparse
import gzip
import hashlib
import io
import json
import platform
import sys
from collections import Counter
from pathlib import Path

from quant.qr001 import replicate
from quant.qr002.inputs import CUTOFF_BEFORE_CLOSE_MS, WARMUP_S, build
from quant.qr004 import volscore

# Seconds before the close: the first change starts here, and ticks end 1 s before.
HISTORY_MS = CUTOFF_BEFORE_CLOSE_MS + WARMUP_S * 1000


def load_markets(history, pins=replicate.PINNED, schedule=None):
    """(rows for volscore.evaluate, coverage). One row per scheduled close."""
    schedule = replicate.build_schedule() if schedule is None else schedule
    top, index = replicate.load(Path(history), pins, schedule)

    prices, defects = {}, Counter()
    for start, data in sorted(index.items()):
        try:
            text = gzip.GzipFile(fileobj=io.BytesIO(data)).read().decode("ascii")
        except (OSError, EOFError, UnicodeDecodeError):
            text = ""
        hour_prices, _, hour_defects = replicate.parse_hour(text, start)
        prices.update(hour_prices)  # duplicated and invalid seconds are not in it
        defects.update(hour_defects)

    usable, excluded, absent, unscheduled = replicate.join_markets(top["markets.json"], schedule)
    by_close = {m["close"]: m for m in usable}
    rows, early = [], 0
    for scheduled in sorted(schedule, key=lambda s: s["close"]):
        close = scheduled["close"]
        close_ms = close * 1000
        market = by_close.get(close)
        if market is None:
            rows.append((f"absent-{close}", scheduled["day"], close_ms, None))
            continue
        early += close_ms - HISTORY_MS < replicate.hour_of(close) * 1000
        ticks = [(t, None, prices[t])
                 for t in range(close_ms - HISTORY_MS, close_ms, 1000) if t in prices]
        rows.append((market["ticker"], scheduled["day"], close_ms, ticks))

    files = top["manifest.json"]["files"]
    listing = "".join(f"{replicate.index_name(s)} {files[replicate.index_name(s)]['sha256']}\n"
                      for s in sorted(index))
    coverage = {
        "closes_scheduled": len(schedule),
        "markets_absent": len(absent),
        "markets_excluded": dict(excluded),
        "markets_outside_schedule": unscheduled,
        "history_starts_before_sampled_hour": early,
        "index_hours_verified": len(index),
        "index_defects": dict(defects),
        "sha256": dict(pins),
        "index_listing_sha256": hashlib.sha256(listing.encode()).hexdigest(),
    }
    return rows, coverage


def count_eligible(rows):
    """Which markets have every input and every outcome second. Computes no score."""
    status, days = Counter(), Counter()
    for _, day, close_ms, ticks in rows:
        if ticks is None:
            status["absent"] += 1
            continue
        state = build(ticks, close_ms=close_ms, clock="source")["status"]
        if state == "ok":
            seen = {t for t, _, _ in ticks}
            later = range(close_ms - CUTOFF_BEFORE_CLOSE_MS + 1000, close_ms, 1000)
            if all(t in seen for t in later):
                state = "eligible"
                days[day] += 1
            else:
                state = "outcome_missing"
        status[state] += 1
    markets = sum(days.values())
    return {
        "status": dict(sorted(status.items())),
        "eligible_markets": markets,
        "eligible_days": len(days),
        "eligible_by_day": dict(sorted(days.items())),
        "meets_minimums": markets >= volscore.MIN_MARKETS and len(days) >= volscore.MIN_DAYS,
    }


def provenance():
    base = replicate.provenance()
    root = Path(__file__).resolve().parents[2]
    sources = ("quant/qr004/run_volscore.py", "quant/qr004/volscore.py",
               "quant/qr004/baseline.py", "quant/qr003/paired.py",
               "quant/qr002/inputs.py", "quant/qr001/replicate.py")
    return {"python": platform.python_version(), "code_revision": base["code_revision"],
            "worktree": base["worktree"],
            "source_sha256": {s: hashlib.sha256((root / s).read_bytes()).hexdigest()
                              for s in sources}}


def dumps(value):
    return json.dumps(value, indent=2, sort_keys=True) + "\n"


def main(argv=None, *, pins=replicate.PINNED, schedule=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--history", required=True, type=Path, help="private KL-01 history directory")
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--count-only", action="store_true", help="eligibility counts, no score")
    mode.add_argument("--out", type=Path, help="score, and save here; must not exist")
    args = ap.parse_args(argv)
    run = provenance()  # before --out can make the worktree dirty
    try:
        rows, coverage = load_markets(args.history, pins, schedule)
    except replicate.IntegrityError as e:
        print(f"integrity check failed, nothing scored: {e}", file=sys.stderr)
        return 2
    report = {"coverage": coverage, "run": run}
    if args.count_only:
        report["eligibility"] = count_eligible(rows)
        sys.stdout.write(dumps(report))
        return 0
    with open(args.out, "x") as out:  # claimed before scoring: one run per file
        report["result"] = volscore.evaluate(rows, clock="source")
        out.write(dumps(report))
    sys.stdout.write(dumps(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())

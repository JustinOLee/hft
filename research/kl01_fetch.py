"""Download the trades and BRTI values for the KL-01 lag study (ticket KL-01a).

Markets and trades come from Kalshi's public API. Index history needs a key, so
it is fetched only through `hft get`; this script never sees the key.

    python3 research/kl01_fetch.py --out DIR --hft BINARY --hft-cwd CHECKOUT [--days N]

Read-only and resumable: a data file appears under its final name only when it
is complete, and finished files are not fetched again. Standard library only.
"""

import argparse
import csv
import gzip
import hashlib
import http.client
import io
import json
import os
import random
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import date, datetime, timedelta, timezone
from decimal import ROUND_HALF_UP, Decimal

API = "https://external-api.kalshi.com/trade-api/v2"
SERIES = "KXBTC15M"
USER_AGENT = "research-client/1.0"
FIRST_DAY, LAST_TRAIN_DAY, LAST_DAY = date(2026, 11, 24), date(2026, 12, 11), date(2026, 12, 29)
TRADE_WINDOW = 180
MIN_INTERVAL = 0.25  # never more than 4 requests per second
START_INTERVAL = 0.5
INDEX_INTERVAL = 1.1  # `hft get` log names have one-second resolution
INDEX_ROWS, INDEX_STEP_MS = 18000, 200
TRADE_HEADER = ["created_us", "yes_price", "count", "taker_side", "is_block"]
INDEX_HEADER = ["time_ms", "value"]


class FetchError(Exception):
    pass


# --- sample ----------------------------------------------------------------

def sample():
    """The scheduled closes fixed in KL-01: 36 days x 4 hours x 3 closes."""
    rng = random.Random("KL-01")
    out, day = [], FIRST_DAY
    while day <= LAST_DAY:
        midnight = int(datetime(day.year, day.month, day.day, tzinfo=timezone.utc).timestamp())
        half = "train" if day <= LAST_TRAIN_DAY else "test"
        for hour in sorted(rng.sample(range(24), 4)):
            start = midnight + hour * 3600
            # The (hh+1):00 close belongs to the sampled hour's day, even at 23h.
            for offset in (1800, 2700, 3600):
                out.append({"close": start + offset, "day": day.isoformat(), "half": half})
        day += timedelta(days=1)
    return out


def hour_of(close):
    """Start of the sampled hour that a scheduled close belongs to."""
    return (close - 1) // 3600 * 3600


def hour_name(start):
    return datetime.fromtimestamp(start, timezone.utc).strftime("%Y%m%dT%H")


def now_iso():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def to_us(iso):
    """RFC 3339 UTC time to integer microseconds, without floating point."""
    m = re.fullmatch(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.(\d{1,6}))?Z", iso)
    if not m:
        raise FetchError(f"unexpected time format: {iso!r}")
    whole = datetime.fromisoformat(m.group(1)).replace(tzinfo=timezone.utc)
    return int(whole.timestamp()) * 1_000_000 + int((m.group(2) or "").ljust(6, "0"))


# --- files -----------------------------------------------------------------

def write_atomic(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + ".tmp", "wb") as f:
        f.write(data)
    os.replace(path + ".tmp", path)


def write_json(path, value):
    write_atomic(path, (json.dumps(value, indent=1) + "\n").encode())


def read_json(path):
    with open(path) as f:
        return json.load(f)


def csv_gz(header, rows):
    text = io.StringIO()
    w = csv.writer(text, lineterminator="\n")
    w.writerow(header)
    w.writerows(rows)
    return gzip.compress(text.getvalue().encode(), mtime=0)


def read_csv_gz(path):
    with gzip.open(path, "rt", newline="") as f:
        return list(csv.reader(f))[1:]


def save_data(out, name, header, rows, info):
    """Write a data file. Its metadata goes first, so a finished file has it."""
    data = csv_gz(header, rows)
    meta = dict(info, rows=len(rows), sha256=hashlib.sha256(data).hexdigest(), retrieved=now_iso())
    write_json(os.path.join(out, "meta", name + ".json"), meta)
    write_atomic(os.path.join(out, name), data)


def finished(out, name):
    path, meta = os.path.join(out, name), os.path.join(out, "meta", name + ".json")
    if not (os.path.exists(path) and os.path.exists(meta)):
        return False
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest() == read_json(meta)["sha256"]


# --- requests --------------------------------------------------------------

class Client:
    def __init__(self, out, api=API, hft=None, hft_cwd=None, sleep=time.sleep,
                 interval=START_INTERVAL, index_interval=INDEX_INTERVAL, tries=8):
        self.out, self.api, self.hft, self.hft_cwd = out, api, hft, hft_cwd
        self.sleep, self.tries = sleep, tries
        self.interval, self.index_interval = max(interval, MIN_INTERVAL), index_interval
        self.last = self.last_index = float("-inf")

    def note(self, kind, status):
        """One line per attempt, so the counts survive restarts."""
        os.makedirs(self.out, exist_ok=True)
        with open(os.path.join(self.out, "requests.log"), "a") as f:
            f.write(f"{now_iso()} {kind} {status}\n")

    def pace(self, last, interval):
        wait = last + interval - time.monotonic()
        if wait > 0:
            self.sleep(wait)
        return time.monotonic()

    def get(self, path, params):
        """GET public JSON. Decimals are kept as strings."""
        url = f"{self.api}{path}?{urllib.parse.urlencode(params)}"
        backoff, error = 2.0, None
        for _ in range(self.tries):
            self.last = self.pace(self.last, self.interval)
            try:
                req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
                with urllib.request.urlopen(req, timeout=30) as r:
                    body = r.read()
                value = json.loads(body, parse_float=str)
                self.note("public", 200)
                return value
            except urllib.error.HTTPError as e:
                self.note("public", e.code)
                error = f"HTTP {e.code}"
                if e.code == 429:
                    self.interval = min(self.interval * 1.5, 2.0)
                elif e.code < 500:
                    break
            except (OSError, http.client.HTTPException, ValueError) as e:
                # Timeouts, resets, and bodies cut off part way.
                self.note("public", "error")
                error = f"{type(e).__name__}: {e}"
            self.sleep(backoff)
            backoff = min(backoff * 2, 60.0)
        raise FetchError(f"{path}: {error}")

    def index_hour(self, start):
        """One hour of BRTI through `hft get`."""
        stamp = datetime.fromtimestamp(start, timezone.utc).strftime("%Y-%m-%dT%H:00:00.000Z")
        path = f"/trade-api/v2/cfbenchmarks/history/values?id=BRTI&timespan=HOUR&timestamp={stamp}"
        logs = os.path.abspath(os.path.join(self.out, "hftlogs"))
        os.makedirs(logs, exist_ok=True)
        backoff, error = 2.0, None
        for _ in range(self.tries):
            self.last_index = self.pace(self.last_index, self.index_interval)
            # Our own log name: cannot collide with other users of the checkout.
            env = dict(os.environ, HFT_LOG=f"{logs}/get-{time.time_ns()}.log.gz")
            try:
                p = subprocess.run([self.hft, "get", path], cwd=self.hft_cwd, env=env,
                                   capture_output=True, text=True, timeout=60)
                status = re.search(r"^HTTP (\d+)$", p.stderr, re.M)
                if p.returncode != 0:
                    error = f"hft exit {p.returncode}: {p.stderr.strip()[-200:]}"
                    self.note("index", "error")
                elif status:
                    error = f"HTTP {status.group(1)}"
                    self.note("index", status.group(1))
                else:
                    payload = json.loads(p.stdout, parse_float=str)["data"]["payload"]
                    rows = [[v["time"], v["value"]] for v in payload]
                    self.note("index", 200)
                    return rows
            except (subprocess.TimeoutExpired, ValueError, KeyError, TypeError) as e:
                error = type(e).__name__
                self.note("index", "error")
            self.sleep(backoff)
            backoff = min(backoff * 2, 60.0)
        raise FetchError(f"index {stamp}: {error}")


# --- the three downloads ---------------------------------------------------

def fetch_markets(client, start, scheduled):
    """Markets for one hour's three closes, cached in markets/<hour>.json."""
    cache = os.path.join(client.out, "markets", hour_name(start) + ".json")
    if os.path.exists(cache):
        return read_json(cache)
    found, cursor = [], ""
    while True:
        params = {"series_ticker": SERIES, "min_close_ts": start + 1800,
                  "max_close_ts": start + 3600, "limit": 100}
        if cursor:
            params["cursor"] = cursor
        page = client.get("/markets", params)
        found += page["markets"]
        cursor = page.get("cursor")
        if not cursor or not page["markets"]:
            break
    want = {s["close"]: s for s in scheduled}
    rows = []
    for m in found:
        close = to_us(m["close_time"]) // 1_000_000
        if close in want:
            strike = m.get("floor_strike")
            rows.append({"ticker": m["ticker"], "open": to_us(m["open_time"]) // 1_000_000, "close": close,
                         "strike": None if strike is None else str(strike),
                         "expiration_value": m.get("expiration_value"), "result": m.get("result"),
                         "status": m.get("status"), "day": want[close]["day"], "half": want[close]["half"]})
    rows.sort(key=lambda r: (r["close"], r["ticker"]))
    # A short answer is not cached: the next run asks again.
    if {r["close"] for r in rows} == set(want):
        write_json(cache, rows)
    return rows


def fetch_trades(client, market):
    """All trades in [close - 180 s, close) for one market."""
    ticker, close = market["ticker"], market["close"]
    name = f"trades/{ticker}.csv.gz"
    if finished(client.out, name):
        return
    lo, hi = (close - TRADE_WINDOW) * 1_000_000, close * 1_000_000
    trades, cursor, seen_cursors = {}, "", set()
    pages = repeats = 0
    oldest = None
    while True:
        # A second of slack on each side; the exact window is applied below.
        params = {"ticker": ticker, "min_ts": close - TRADE_WINDOW - 1, "max_ts": close + 1, "limit": 1000}
        if cursor:
            params["cursor"] = cursor
        page = client.get("/markets/trades", params)
        pages += 1
        times = []
        for t in page["trades"]:
            us = to_us(t["created_time"])
            times.append(us)
            row = [us, t["yes_price_dollars"], t["count_fp"], t["taker_side"], int(bool(t["is_block_trade"]))]
            if t["trade_id"] in trades:
                repeats += 1
                if trades[t["trade_id"]] != row:
                    raise FetchError(f"{ticker}: trade {t['trade_id']} changed between pages")
            trades[t["trade_id"]] = row
        if times:
            # Newest first: a later page must not start above where we already were.
            if times != sorted(times, reverse=True) or (oldest is not None and times[0] > oldest):
                raise FetchError(f"{ticker}: pages are not in newest-first order")
            oldest = times[-1]
        cursor = page.get("cursor")
        if not cursor or not page["trades"]:
            break
        if cursor in seen_cursors:
            raise FetchError(f"{ticker}: cursor repeated")
        seen_cursors.add(cursor)
    rows = [row for _, row in sorted(trades.items(), key=lambda kv: (kv[1][0], kv[0])) if lo <= row[0] < hi]
    save_data(client.out, name, TRADE_HEADER, rows, {"pages": pages, "repeated_trades_dropped": repeats,
                                                     "code": code_revision()})


def fetch_index(client, start):
    name = f"index/{hour_name(start)}.csv.gz"
    if not finished(client.out, name):
        save_data(client.out, name, INDEX_HEADER, client.index_hour(start), {"code": code_revision()})


# --- checks and manifest ---------------------------------------------------

def index_problem(rows, start):
    if len(rows) != INDEX_ROWS:
        return f"{len(rows)} values, expected {INDEX_ROWS}"
    for i, (t, _) in enumerate(rows):
        if int(t) != start * 1000 + i * INDEX_STEP_MS:
            return f"row {i} has time {t}, expected {start * 1000 + i * INDEX_STEP_MS}"
    return None


def final_average(values, close):
    """Mean of the 60 whole-second values before close, half up to cents."""
    picked = [values.get(s * 1000) for s in range(close - 60, close)]
    if None in picked:
        return None
    return (sum(map(Decimal, picked)) / 60).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)


def code_revision():
    here = os.path.dirname(os.path.abspath(__file__))

    def git(*args):
        return subprocess.run(["git", "-C", here, *args], capture_output=True, text=True).stdout.strip()

    return git("rev-parse", "HEAD") + ("-dirty" if git("status", "--porcelain", "--", ".") else "")


def build_manifest(out, scheduled, markets, failures, days):
    """Write markets.json and manifest.json from what is on disk."""
    write_json(os.path.join(out, "markets.json"), markets)
    files, odd, index_values = {}, [], {}
    for start in sorted({hour_of(s["close"]) for s in scheduled}):
        name = f"index/{hour_name(start)}.csv.gz"
        if not finished(out, name):
            odd.append({"file": name, "why": "index hour not downloaded"})
            continue
        files[name] = read_json(os.path.join(out, "meta", name + ".json"))
        rows = read_csv_gz(os.path.join(out, name))
        problem = index_problem(rows, start)
        if problem:
            odd.append({"file": name, "why": problem})
        index_values[start] = {int(t): v for t, v in rows}
    by_close = {}
    for m in markets:
        by_close.setdefault(m["close"], []).append(m)
    matches, total, mismatches, unchecked = 0, 0, [], []
    for s in scheduled:
        found = by_close.get(s["close"], [])
        if len(found) != 1:
            odd.append({"close": s["close"], "why": f"{len(found)} markets found for this close"})
        for m in found:
            ticker, why = m["ticker"], []
            if m["open"] != m["close"] - 900:
                why.append("not open for 900 s")
            if m["status"] != "finalized":
                why.append(f"status {m['status']}")
            if m["result"] not in ("yes", "no"):
                why.append(f"result {m['result']!r}")
            if not m["strike"]:
                why.append("no strike")
            name = f"trades/{ticker}.csv.gz"
            if not finished(out, name):
                why.append("trades not downloaded")
            else:
                files[name] = read_json(os.path.join(out, "meta", name + ".json"))
                if files[name]["rows"] == 0:
                    why.append("no trades in the window")
            average = final_average(index_values.get(hour_of(m["close"]), {}), m["close"])
            if average is None or not m["expiration_value"]:
                unchecked.append(ticker)
                why.append("final average not checkable")
            else:
                total += 1
                if average == Decimal(m["expiration_value"]):
                    matches += 1
                else:
                    mismatches.append({"ticker": ticker, "close": m["close"], "computed": str(average),
                                       "expiration_value": m["expiration_value"]})
            if why:
                odd.append({"close": m["close"], "ticker": ticker, "why": "; ".join(why)})
    requests = {"total": 0, "status_429": 0, "other_failures": 0}
    log = os.path.join(out, "requests.log")
    if os.path.exists(log):
        with open(log) as f:
            for line in f:
                status = line.split()[-1]
                requests["total"] += 1
                requests["status_429"] += status == "429"
                requests["other_failures"] += status not in ("200", "429")
    manifest = {
        "written": now_iso(), "code_revision": code_revision(), "days_requested": days,
        "scheduled_closes": len(scheduled), "markets_found": len(markets),
        "trade_files": sum(n.startswith("trades/") for n in files),
        "index_files": sum(n.startswith("index/") for n in files),
        "requests": requests, "failures_this_run": failures, "missing_or_odd": odd,
        "excluded": [],  # nothing is dropped here; KL-01b decides what to use
        "final_average_check": {"matches": matches, "total": total, "mismatches": mismatches,
                                "unchecked": unchecked},
        "files": files,
    }
    write_json(os.path.join(out, "manifest.json"), manifest)
    return manifest


def run(client, days=None, log=lambda *_: None):
    everything = sample()
    write_json(os.path.join(client.out, "sample.json"), everything)
    wanted_days = sorted({s["day"] for s in everything})[:days]
    scheduled = [s for s in everything if s["day"] in wanted_days]
    hours = {}
    for s in scheduled:
        hours.setdefault(hour_of(s["close"]), []).append(s)
    markets, failures = [], []

    def attempt(what, f, *args):
        try:
            return f(client, *args)
        except (FetchError, KeyError) as e:
            failures.append({"what": what, "why": f"{type(e).__name__}: {e}"})
            log(f"  FAILED {what}: {e}")

    for n, (start, items) in enumerate(sorted(hours.items()), 1):
        found = attempt(f"markets {hour_name(start)}", fetch_markets, start, items) or []
        markets += found
        attempt(f"index {hour_name(start)}", fetch_index, start)
        for m in found:
            attempt(f"trades {m['ticker']}", fetch_trades, m)
        log(f"{n}/{len(hours)} {hour_name(start)}: {len(found)} markets, {len(failures)} failures so far")
    return build_manifest(client.out, scheduled, markets, failures, len(wanted_days))


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", required=True)
    ap.add_argument("--hft", required=True, help="hft binary, used only as `hft get`")
    ap.add_argument("--hft-cwd", required=True, help="checkout where the key is configured")
    ap.add_argument("--days", type=int, help="only the first N sample days")
    a = ap.parse_args()
    client = Client(os.path.abspath(a.out), hft=os.path.abspath(a.hft), hft_cwd=a.hft_cwd)
    m = run(client, a.days, log=lambda s: print(s, file=sys.stderr, flush=True))
    check = m["final_average_check"]
    print(json.dumps({k: m[k] for k in ("scheduled_closes", "markets_found", "trade_files", "index_files", "requests")}))
    print(f"final average: {check['matches']}/{check['total']} match, {len(check['unchecked'])} unchecked")
    print(f"missing or odd: {len(m['missing_or_odd'])}, failures: {len(m['failures_this_run'])}")
    sys.exit(1 if m["failures_this_run"] else 0)


if __name__ == "__main__":
    main()

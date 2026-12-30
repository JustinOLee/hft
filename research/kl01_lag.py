"""Does Kalshi's KXBTC15M price react slowly to BRTI? Offline analysis.

The specification is docs/tickets/KL-01-index-lag.md; the input is described
under "Output" in docs/tickets/KL-01a-fetch.md.

    python3 research/kl01_lag.py DIR --half train --json results.json

Nothing used to make a decision at time t is labelled after t. Only scoring
(markout, settlement, price paths around an event) looks later.

Results marked "diagnostic" size two known biases: average trade price mixes
bid and ask prints in whatever proportion happened to trade, and regressing
on the last trade price picks up bid-ask bounce. Only one can affect the
decision: "promising" also needs the primary test's side-balanced markout to
have a lower bound above zero (clarification 2 in the specification).
"""
import argparse
import csv
import gzip
import json
import math
import os
import random
import sys
from array import array
from bisect import bisect_left, bisect_right
from operator import add, mul

US = 1_000_000                  # microseconds per second
STEP = 200                      # ms, event grid
EVENT_FROM, EVENT_TO = 175_000, 5_000        # ms before close, both included
EVENT_MOVE = 0.03
EVENT_GAP = 2_000               # ms between events in one market
SIGMA_STEPS = 900               # one-second changes, ending at t
SIGMA_MIN = 810                 # fewer usable changes: sigma is unknown
MAX_AGE = 1_000                 # ms; an older index value is missing
WARMUP = 1_080_000              # ms of index before close that a market needs
TRADE_SPAN = 180_000            # ms of trades before close
DELAYS = (100, 250, 500, 1_000, 2_000)       # ms
ENTRY_WAIT = 1 * US
GAP_BUY = 0.05
PLACEBO_MS = 7_000
DRAWS = 2_000
SEED = "KL-01-bootstrap"
PEAK_TIE = 0.005                # correlations this close count as equal
SHARE_AT = (-1_000, -500, 0, 65, 100, 250, 500, 1_000, 2_000, 5_000)  # ms
CURVE = tuple(range(-5_000, 10_001, 100))
OFFSETS = CURVE + tuple(o for o in SHARE_AT if o not in CURVE)
LAGS = tuple(range(-30, 31))    # in 100 ms ticks
SLICES = ("all", "final60", "earlier120")


def phi(x):
    return 0.5 * math.erfc(-x / math.sqrt(2))


def q_value(t, close, strike, spot, known_sum, known, sigma):
    """Chance of YES at time t (ms).

    The settlement average is over the 60 whole seconds [close-60s, close).
    `known` of them (the earliest) sum to `known_sum`; each of the rest is
    taken as `spot` plus a random walk with one-second deviation `sigma`.
    With horizons f, f+1, ..., f+n-1 seconds, the sum over all pairs of
    min(h_i, h_j), which is the variance of their sum, is f*n^2 + n(n-1)(2n-1)/6.
    """
    n = 60 - known
    mean = (known_sum + n * spot) / 60
    if n == 0:
        # The published average is rounded half up to cents. The tolerance
        # keeps a binary float just under a half cent from rounding down.
        return 1.0 if math.floor(mean * 100 + 0.5 + 1e-6) / 100 >= strike - 1e-9 else 0.0
    first = (close - 60_000 + known * 1_000 - t) / 1_000
    sd = sigma * math.sqrt(first * n * n + n * (n - 1) * (2 * n - 1) / 6) / 60
    return phi((mean - strike) / sd)


# ---------------------------------------------------------------- input

def read_json(path, *keys):
    with open(path) as f:
        data = json.load(f)
    if isinstance(data, dict):
        for key in keys:
            if key in data:
                return data[key]
        raise SystemExit(f"{path}: expected a list, or an object with one of {keys}")
    return data


def read_index(folder):
    """All index files as one series, whatever hour each file name claims."""
    values, files, odd, bad, conflicts = {}, 0, [], 0, 0
    directory = os.path.join(folder, "index")
    for name in sorted(os.listdir(directory)):
        if not name.endswith(".csv.gz"):
            continue
        files += 1
        with gzip.open(os.path.join(directory, name), "rt", newline="") as f:
            rows = csv.reader(f)
            if next(rows, None) != ["time_ms", "value"]:
                raise SystemExit(f"index/{name}: unexpected header")
            times = []
            for time_ms, value in rows:
                t, v = int(time_ms), float(value)
                if not (math.isfinite(v) and v > 0):
                    bad += 1
                    continue
                if values.setdefault(t, v) != v:
                    conflicts += 1
                times.append(t)
        if len(times) != 18_000 or any(b - a != STEP for a, b in zip(times, times[1:])):
            odd.append(name)
    order = sorted(values)
    info = dict(files=files, values=len(order), odd_files=odd,
                invalid_values=bad, conflicting_duplicates=conflicts)
    return array("q", order), array("d", (values[t] for t in order)), info


class Trades:
    """Non-block trades of one market in [close-180s, close), by time."""

    def __init__(self, rows, close):
        self.t, self.yes, self.side, self.count = [], [], [], []
        self.blocks = self.outside = 0
        lo, hi = (close - TRADE_SPAN) * 1_000, close * 1_000
        kept = []
        for created, price, count, side, block in rows:
            flag = block.strip().lower()
            if flag in ("true", "1"):
                self.blocks += 1
                continue
            if flag not in ("false", "0", ""):
                raise ValueError(f"unknown is_block value {block!r}")
            if side not in ("yes", "no"):
                raise ValueError(f"unknown taker_side value {side!r}")
            t, p, c = int(created), float(price), float(count)
            if not (0 <= p <= 1 and c > 0):
                raise ValueError(f"impossible price or count: {price!r}, {count!r}")
            if not lo <= t < hi:
                self.outside += 1
                continue
            kept.append((t, p, c, 1 if side == "yes" else -1))
        kept.sort(key=lambda r: r[0])          # stable: keeps file order on ties
        for t, p, c, s in kept:
            self.t.append(t)
            self.yes.append(p)
            self.count.append(c)
            self.side.append(s)

    def last(self, t_us):
        i = bisect_right(self.t, t_us) - 1
        return self.yes[i] if i >= 0 else None


def read_trades(path, close):
    with gzip.open(path, "rt", newline="") as f:
        rows = csv.reader(f)
        if next(rows, None) != ["created_us", "yes_price", "count", "taker_side", "is_block"]:
            raise SystemExit(f"{os.path.basename(path)}: unexpected header")
        return Trades(rows, close)


# ---------------------------------------------------------------- q on the grid

class Model:
    """q(t) on the 200 ms grid for one market, from index labels <= t only."""

    def __init__(self, times, values, close, strike, shift=0):
        self.close, self.strike = close, strike
        self.start = close - WARMUP
        size = WARMUP // STEP + 1
        grid = [None] * size
        # A shifted series is the same values relabelled `shift` ms later.
        i = bisect_right(times, self.start - shift) - 1
        for k in range(size):
            t = self.start + k * STEP - shift
            while i + 1 < len(times) and times[i + 1] <= t:
                i += 1
            if i >= 0 and t - times[i] <= MAX_AGE:
                grid[k] = values[i]
        self.grid = grid
        lag = 1_000 // STEP
        total, usable = [0.0] * size, [0] * size
        for k in range(lag, size):
            a, b = grid[k - lag], grid[k]
            total[k], usable[k] = total[k - lag], usable[k - lag]
            if a is not None and b is not None:
                total[k] += (b - a) * (b - a)
                usable[k] += 1
        self.total, self.usable = total, usable
        # Running sum of the settlement seconds; None once one is missing.
        self.known = [0.0]
        for j in range(60):
            v = grid[(close - 60_000 + j * 1_000 - self.start) // STEP]
            prior = self.known[-1]
            self.known.append(None if v is None or prior is None else prior + v)

    def q(self, t):
        """(q, None), or (None, reason). t must be on the grid."""
        k = (t - self.start) // STEP
        spot = self.grid[k]
        if spot is None:
            return None, "no_index_value"
        window = SIGMA_STEPS * 1_000 // STEP
        n = self.usable[k] - self.usable[k - window]
        if n < SIGMA_MIN:
            return None, "short_volatility_history"
        variance = (self.total[k] - self.total[k - window]) / n
        if variance <= 1e-12:
            return None, "zero_volatility"
        known = max(0, min(60, (t - (self.close - 60_000)) // 1_000 + 1))
        if self.known[known] is None:
            return None, "missing_settlement_second"
        return q_value(t, self.close, self.strike, spot, self.known[known], known,
                       math.sqrt(variance)), None


def q_path(model):
    """q at every grid point from close-176s to close-5s, plus reasons for gaps."""
    path, missing = {}, {}
    for t in range(model.close - EVENT_FROM - 1_000, model.close - EVENT_TO + 1, STEP):
        path[t], reason = model.q(t)
        if reason:
            missing[reason] = missing.get(reason, 0) + 1
    return path, missing


def find_events(path, close):
    """[(t, direction)]: |q(t) - q(t-1s)| >= 0.03, at least 2 s apart."""
    events, previous = [], None
    for t in range(close - EVENT_FROM, close - EVENT_TO + 1, STEP):
        now, then = path[t], path[t - 1_000]
        if now is None or then is None or abs(now - then) < EVENT_MOVE - 1e-12:
            continue
        if previous is not None and t - previous < EVENT_GAP:
            continue
        previous = t
        events.append((t, 1 if now > then else -1))
    return events


# ---------------------------------------------------------------- scoring

def fee(p):
    return 0.07 * p * (1 - p)


def score(trades, close, t, direction, delay, result):
    """Buy in `direction` for a decision at t (ms). None if nobody traded in time.

    Returns a dict with the price paid, the fee, gross markout and settlement
    profit, and the diagnostics.
    """
    earliest = (t + delay) * 1_000
    i = bisect_left(trades.t, earliest)
    n = len(trades.t)
    while i < n and trades.t[i] <= earliest + ENTRY_WAIT and trades.side[i] != direction:
        i += 1
    if i >= n or trades.t[i] > earliest + ENTRY_WAIT:
        return None
    entered = trades.t[i]

    def paid_for(yes):                  # value of the contract we hold
        return yes if direction > 0 else 1 - yes

    # One order can fill at several levels, all stamped with the same time.
    size = cost = 0.0
    j = i
    while j < n and trades.t[j] == entered:
        if trades.side[j] == direction:
            size += trades.count[j]
            cost += trades.count[j] * paid_for(trades.yes[j])
        j += 1
    price = cost / size

    close_us = close * 1_000
    truncated = entered + 11 * US > close_us
    end = close_us - 1 if truncated else entered + 11 * US
    begin = close_us - 2 * US if truncated else entered + 9 * US
    a, b = max(bisect_left(trades.t, begin), j), bisect_right(trades.t, end)
    fallback = a >= b
    if fallback:                        # quiet window: the last price known by then
        a = b - 1
    window = [paid_for(y) for y in trades.yes[a:b]]
    later = sum(window) / len(window)

    buys = [paid_for(y) for y, s in zip(trades.yes[a:b], trades.side[a:b]) if s == direction]
    sells = [paid_for(y) for y, s in zip(trades.yes[a:b], trades.side[a:b]) if s != direction]
    balanced = None
    if buys and sells:
        balanced = (sum(buys) / len(buys) + sum(sells) / len(sells)) / 2 - price
    payout = None
    if result in ("yes", "no"):
        payout = 1.0 if (result == "yes") == (direction > 0) else 0.0
    return dict(price=price, fee=fee(price), entered=entered,
                markout=later - price,
                settlement=None if payout is None else payout - price,
                balanced=balanced, same_side=len(buys) / len(window),
                truncated=truncated, fallback=fallback)


# ---------------------------------------------------------------- statistics

def percentile(ordered, fraction):
    position = fraction * (len(ordered) - 1)
    low = int(position)
    high = min(low + 1, len(ordered) - 1)
    return ordered[low] + (ordered[high] - ordered[low]) * (position - low)


class Bootstrap:
    """Resample whole days. One set of draws serves every statistic."""

    def __init__(self, days, draws=DRAWS, seed=SEED):
        self.days = list(days)
        rng = random.Random(seed)
        n = len(self.days)
        self.draws = []
        for _ in range(draws):
            times = [0] * n
            for _ in range(n):
                times[rng.randrange(n)] += 1
            self.draws.append(times)

    def interval(self, by_day, statistic):
        """by_day: day -> list of sums. statistic(sums) -> number or None.

        Returns (estimate, low, high); the bounds are None with under 2 days.
        """
        width = max((len(v) for v in by_day.values()), default=0)
        if not width:
            return None, None, None
        columns = [[by_day[d][c] if d in by_day else 0 for d in self.days] for c in range(width)]
        estimate = statistic([sum(c) for c in columns])
        if len(self.days) < 2 or estimate is None:
            return estimate, None, None
        results = []
        for times in self.draws:
            value = statistic([sum(map(mul, times, c)) for c in columns])
            if value is not None:
                results.append(value)
        results.sort()
        return estimate, percentile(results, 0.025), percentile(results, 0.975)

    def mean(self, pairs, scale=1.0):
        """Mean of (day, value) pairs, resampling days."""
        by_day = {}
        for day, value in pairs:
            sums = by_day.setdefault(day, [0.0, 0])
            sums[0] += value
            sums[1] += 1
        estimate, low, high = self.interval(
            by_day, lambda s: scale * s[0] / s[1] if s[1] else None)
        return dict(mean=estimate, low=low, high=high, n=len(pairs))


def slope(sums):
    n, x, y, xx, xy = sums
    spread = n * xx - x * x
    return (n * xy - x * y) / spread if n and spread > 1e-12 else None


def add_regression(by_day, day, x, y):
    sums = by_day.setdefault(day, [0, 0.0, 0.0, 0.0, 0.0])
    for c, v in enumerate((1, x, y, x * x, x * y)):
        sums[c] += v


# ---------------------------------------------------------------- analysis

def slices_of(t, close):
    return ("all", "final60" if t >= close - 60_000 else "earlier120")


class Collector:
    def __init__(self):
        self.events = {s: 0 for s in SLICES}
        self.moves = {s: {} for s in SLICES}          # M1: day -> [n, sum per offset]
        self.no_base = 0
        self.past_close = 0
        self.corr = {s: [0, 0.0, 0.0, [0.0] * len(LAGS), [0.0] * len(LAGS), [0.0] * len(LAGS)]
                     for s in SLICES}
        self.m2 = {s: {d: [] for d in DELAYS} for s in SLICES}     # (day, score)
        self.m3_regression = {s: {} for s in SLICES}
        self.m3_mid = {s: {} for s in SLICES}
        self.m3_buys = {s: {d: [] for d in DELAYS} for s in SLICES}
        self.m3_signals = {s: 0 for s in SLICES}


def add_event_paths(out, day, trades, close, events):
    """M1: signed trade price path around each event, relative to 5 s before."""
    for t, direction in events:
        base = trades.last((t - 5_000) * 1_000)
        if base is None:
            out.no_base += 1
            continue
        if t + 10_000 >= close:
            out.past_close += 1
        moves = [direction * (trades.last((t + o) * 1_000) - base) for o in OFFSETS]
        for s in slices_of(t, close):
            sums = out.moves[s].setdefault(day, [0] + [0.0] * len(OFFSETS))
            sums[0] += 1
            sums[1:] = map(add, sums[1:], moves)


def add_correlation(out, trades, close, path):
    """M1: 200 ms changes in q against 200 ms price changes at each lag."""
    origin = close - TRADE_SPAN
    prices, i, price = [], 0, None
    for tick in range((TRADE_SPAN + 10_000) // 100 + 1):
        limit = (origin + tick * 100) * 1_000
        while i < len(trades.t) and trades.t[i] <= limit:
            price = trades.yes[i]
            i += 1
        prices.append(price)
    groups = {s: ([], []) for s in SLICES}
    for t in range(close - EVENT_FROM, close - EVENT_TO + 1, STEP):
        now, then = path[t], path[t - STEP]
        j = (t - origin) // 100
        if now is None or then is None or prices[j + LAGS[0] - 2] is None:
            continue
        for s in slices_of(t, close):
            groups[s][0].append(j)
            groups[s][1].append(now - then)
    for s, (ticks, xs) in groups.items():
        if not ticks:
            continue
        acc = out.corr[s]
        acc[0] += len(xs)
        acc[1] += sum(xs)
        acc[2] += sum(map(mul, xs, xs))
        for n, lag in enumerate(LAGS):
            ys = [prices[j + lag] - prices[j + lag - 2] for j in ticks]
            acc[3][n] += sum(ys)
            acc[4][n] += sum(map(mul, ys, ys))
            acc[5][n] += sum(map(mul, xs, ys))


def add_buys(table, day, trades, close, t, direction, result):
    for delay in DELAYS:
        scored = score(trades, close, t, direction, delay, result)
        for s in slices_of(t, close):
            table[s][delay].append((day, scored))


def last_mid(trades, t_us):
    """Average of the latest YES-taker and latest NO-taker prices (diagnostic)."""
    found = {}
    i = bisect_right(trades.t, t_us) - 1
    while i >= 0 and len(found) < 2:
        found.setdefault(trades.side[i], trades.yes[i])
        i -= 1
    return sum(found.values()) / 2 if len(found) == 2 else None


def m3_moments(ticker, close):
    """One random grid moment in each 10 s before close, kept if in range."""
    rng = random.Random(f"KL-01-M3:{ticker}")
    for start in range(close - TRADE_SPAN, close, 10_000):
        t = start + rng.randrange(10_000 // STEP) * STEP
        if close - EVENT_FROM <= t <= close - EVENT_TO:
            yield t


def add_price_level(out, ticker, day, trades, close, path, result):
    for t in m3_moments(ticker, close):
        q, price = path[t], trades.last(t * 1_000)
        if q is None or price is None:
            continue
        gap = q - price
        if t + 10_000 <= close:
            change = trades.last((t + 10_000) * 1_000) - price
            mid = last_mid(trades, t * 1_000)
            for s in slices_of(t, close):
                add_regression(out.m3_regression[s], day, gap, change)
            if mid is not None:
                later = last_mid(trades, (t + 10_000) * 1_000)
                for s in slices_of(t, close):
                    add_regression(out.m3_mid[s], day, q - mid, later - mid)
        if abs(gap) > GAP_BUY:
            for s in slices_of(t, close):
                out.m3_signals[s] += 1
            add_buys(out.m3_buys, day, trades, close, t, 1 if gap > 0 else -1, result)


def summarize_buys(rows, boot):
    """M2 table entry, in cents per contract."""
    filled = [(d, r) for d, r in rows if r is not None]

    def cents(value):
        pairs = [(d, value(r)) for d, r in filled]
        return boot.mean([(d, v) for d, v in pairs if v is not None], 100)

    def net(name):
        return lambda r: None if r[name] is None else r[name] - r["fee"]

    return dict(
        signals=len(rows), filled=len(filled), no_entry=len(rows) - len(filled),
        price=cents(lambda r: r["price"]), fee=cents(lambda r: r["fee"]),
        markout_before_fees=cents(lambda r: r["markout"]),
        markout=cents(net("markout")),
        settlement_before_fees=cents(lambda r: r["settlement"]),
        settlement=cents(net("settlement")),
        settlement_unknown=sum(r["settlement"] is None for _, r in filled),
        markout_truncated=sum(r["truncated"] for _, r in filled),
        markout_fallback=sum(r["fallback"] for _, r in filled),
        diagnostic_side_balanced_markout=cents(net("balanced")),
        diagnostic_same_side_share=(sum(r["same_side"] for _, r in filled) / len(filled)
                                    if filled else None))


def summarize_moves(by_day, boot):
    column = {o: i + 1 for i, o in enumerate(OFFSETS)}
    n = sum(v[0] for v in by_day.values())

    def mean_move(offset):
        return lambda s: 100 * s[column[offset]] / s[0] if s[0] else None

    def share(offset):
        def statistic(s):
            total = s[column[10_000]]
            return s[column[offset]] / total if abs(total) > 1e-12 else None
        return statistic

    def entry(statistic):
        estimate, low, high = boot.interval(by_day, statistic)
        return dict(value=estimate, low=low, high=high)

    total = entry(mean_move(10_000))
    total["clearly_nonzero"] = bool(total["low"] is not None
                                    and (total["low"] > 0 or total["high"] < 0))
    return dict(events=n, total_move_cents=total,
                share_done={str(o): entry(share(o)) for o in SHARE_AT},
                curve_cents={str(o): (100 * sum(v[column[o]] for v in by_day.values()) / n
                                      if n else None) for o in CURVE})


def summarize_correlation(acc):
    n, sx, sxx, sy, syy, sxy = acc
    values = {}
    for i, lag in enumerate(LAGS):
        a = n * sxx - sx * sx
        b = n * syy[i] - sy[i] * sy[i]
        values[str(lag * 100)] = ((n * sxy[i] - sx * sy[i]) / math.sqrt(a * b)
                                  if a > 1e-12 and b > 1e-12 else None)
    known = [(v, int(k)) for k, v in values.items() if v is not None]
    peak = (None, None)
    if known:
        # A change is visible only once a trade follows it, so neighbouring
        # lags can tie. Take the earliest lag that is as good as the best.
        best = max(v for v, _ in known)
        peak = (best, min(k for v, k in known if v >= best - PEAK_TIE))
    return dict(points=n, peak_lag_ms=peak[1], peak=peak[0], by_lag_ms=values)


def decide(primary):
    """The decision rule, applied to M2 after fees at 0.25 s, all events, in cents.

    A markout upper bound below 0.5 rejects whatever else holds: an effect that
    small does not matter even if it is real. "Promising" needs lower bounds
    above zero for both the markout and the side-balanced markout, and a
    settlement mean that is not negative.
    """
    markout, settlement = primary["markout"], primary["settlement"]["mean"]
    balanced_low = primary["diagnostic_side_balanced_markout"]["low"]
    if markout["low"] is None or markout["high"] is None:
        return "cannot decide: no interval for the primary markout"
    if markout["high"] < 0.5:
        return "not worth pursuing at our speed"
    if settlement is None:
        return "cannot decide: no settlement result"
    if (markout["low"] > 0 and settlement >= 0
            and balanced_low is not None and balanced_low > 0):
        return "promising"
    return "inconclusive"


def collect(folder, sample, markets, index, half, shift, placebo_only=False):
    """One pass over the markets of a half with the index `shift` ms late."""
    times, values = index
    out = Collector()
    counts = dict(scheduled=len(sample), analysed=0, block_trades_excluded=0,
                  trades_outside_window=0, trades_used=0, unknown_result=0)
    lists = {k: [] for k in ("not_listed", "no_strike", "no_trade_file", "no_trades",
                             "no_q_at_all", "no_events")}
    gaps = {}
    for entry in sample:
        close = entry["close"] * 1_000
        day = entry["day"]
        market = markets.get(entry["close"])
        if market is None:
            lists["not_listed"].append(entry["close"])
            continue
        ticker = market["ticker"]
        try:
            strike = float(market["strike"])
        except (TypeError, ValueError):
            strike = math.nan
        if not strike > 0:
            lists["no_strike"].append(ticker)
            continue
        path_to_trades = os.path.join(folder, "trades", f"{ticker}.csv.gz")
        if not os.path.exists(path_to_trades):
            lists["no_trade_file"].append(ticker)
            continue
        trades = read_trades(path_to_trades, close)
        counts["analysed"] += 1
        counts["block_trades_excluded"] += trades.blocks
        counts["trades_outside_window"] += trades.outside
        counts["trades_used"] += len(trades.t)
        result = market.get("result")
        counts["unknown_result"] += result not in ("yes", "no")
        if not trades.t:
            lists["no_trades"].append(ticker)
        path, missing = q_path(Model(times, values, close, strike, shift))
        for reason, n in missing.items():
            gaps[reason] = gaps.get(reason, 0) + n
        if all(v is None for v in path.values()):
            lists["no_q_at_all"].append(ticker)
        events = find_events(path, close)
        if not events:
            lists["no_events"].append(ticker)
        for t, direction in events:
            for s in slices_of(t, close):
                out.events[s] += 1
            add_buys(out.m2, day, trades, close, t, direction, result)
        if not placebo_only:
            add_event_paths(out, day, trades, close, events)
            add_correlation(out, trades, close, path)
            add_price_level(out, ticker, day, trades, close, path, result)
    counts.update({k: len(v) for k, v in lists.items()})
    counts["q_undefined_grid_points"] = gaps
    return out, counts, lists


def analyse(folder, half, shift=0, draws=DRAWS):
    sample = [e for e in read_json(os.path.join(folder, "sample.json"), "sample", "closes", "markets")
              if e["half"] == half]
    sample.sort(key=lambda e: e["close"])
    if not sample:
        raise SystemExit(f"no scheduled markets in the {half} half")
    markets = {}
    for m in read_json(os.path.join(folder, "markets.json"), "markets"):
        if m["close"] in markets:
            raise SystemExit(f"two markets close at {m['close']}")
        markets[m["close"]] = m
    times, values, index_info = read_index(folder)
    index = (times, values)
    boot = Bootstrap(sorted({e["day"] for e in sample}), draws)

    out, counts, lists = collect(folder, sample, markets, index, half, shift)
    placebo, placebo_counts, _ = collect(folder, sample, markets, index, half,
                                         shift + PLACEBO_MS, placebo_only=True)
    counts["m1_events_without_a_price_5s_before"] = out.no_base
    counts["m1_events_whose_window_passes_close"] = out.past_close

    results = {}
    for s in SLICES:
        results[s] = dict(
            events=out.events[s],
            m1=dict(paths=summarize_moves(out.moves[s], boot),
                    correlation=summarize_correlation(out.corr[s])),
            m2={str(d): summarize_buys(out.m2[s][d], boot) for d in DELAYS},
            m3=dict(
                slope=dict(zip(("value", "low", "high"),
                               boot.interval(out.m3_regression[s], slope))),
                moments=sum(v[0] for v in out.m3_regression[s].values()),
                diagnostic_slope_on_two_sided_price=dict(zip(
                    ("value", "low", "high"), boot.interval(out.m3_mid[s], slope))),
                gap_signals=out.m3_signals[s],
                gap_buys={str(d): summarize_buys(out.m3_buys[s][d], boot) for d in DELAYS}))
    return dict(
        half=half, index_shift_ms=shift, days=len(boot.days), bootstrap_draws=draws,
        units="cents per contract unless named otherwise",
        counts=counts, markets_affected=lists, index=index_info, results=results,
        placebo=dict(index_shift_ms=shift + PLACEBO_MS, events=placebo.events,
                     markets_without_events=placebo_counts["no_events"],
                     m2={s: {str(d): summarize_buys(placebo.m2[s][d], boot) for d in DELAYS}
                         for s in SLICES}),
        primary=dict(delay_ms=250, decision=decide(results["all"]["m2"]["250"])))


# ---------------------------------------------------------------- report

def number(v, digits=2):
    return "-" if v is None else f"{v:+.{digits}f}"


def with_interval(e, key="mean", digits=2):
    return f"{number(e[key], digits)} [{number(e['low'], digits)}, {number(e['high'], digits)}]"


def buy_lines(table):
    yield (f"    {'delay':>6} {'signals':>7} {'no entry':>8}  {'markout after fees':<24} "
           f"{'before':>7}  {'settlement after fees':<24} {'balanced*':<24} same-side*")
    for delay, r in table.items():
        share = r["diagnostic_same_side_share"]
        yield (f"    {int(delay) / 1000:>5}s {r['signals']:>7} {r['no_entry']:>8}  "
               f"{with_interval(r['markout']):<24} "
               f"{number(r['markout_before_fees']['mean']):>7}  "
               f"{with_interval(r['settlement']):<24} "
               f"{with_interval(r['diagnostic_side_balanced_markout']):<24} "
               f"{'-' if share is None else f'{share:.2f}'}")


def report(data):
    lines = [f"KL-01 {data['half']} half, {data['days']} days, "
             f"index shifted {data['index_shift_ms']} ms",
             "Cents per contract. [95% interval from resampling whole days]. "
             "* = diagnostic.",
             "Only the primary test's balanced* lower bound enters the decision rule: "
             "\"promising\" needs it above zero.", "", "Counts"]
    for name, value in data["counts"].items():
        lines.append(f"  {name}: {value}")
    lines.append(f"  index: {data['index']['files']} files, {data['index']['values']} values, "
                 f"{len(data['index']['odd_files'])} odd, "
                 f"{data['index']['invalid_values']} invalid values, "
                 f"{data['index']['conflicting_duplicates']} conflicting duplicates")
    if data["index"]["odd_files"]:
        lines.append(f"  odd index files: {', '.join(data['index']['odd_files'])}")
    for name, items in data["markets_affected"].items():
        if items:
            lines.append(f"  {name}: {', '.join(map(str, items))}")
    for s in SLICES:
        r = data["results"][s]
        m1, m3 = r["m1"], r["m3"]
        paths, corr = m1["paths"], m1["correlation"]
        lines += ["", f"=== {s}: {r['events']} events ===",
                  f"M1  move from -5 s to +10 s: {with_interval(paths['total_move_cents'], 'value')}"
                  + ("" if paths["total_move_cents"]["clearly_nonzero"]
                     else "  (not clearly non-zero: shares below mean little)")]
        for offset, e in paths["share_done"].items():
            lines.append(f"    share done at {int(offset) / 1000:+.3f}s: "
                         f"{with_interval(e, 'value', 3)}")
        lines.append(f"    price follows q: correlation peaks at {corr['peak_lag_ms']} ms "
                     f"(r = {number(corr['peak'], 3)}; positive lag = price is later)")
        lines.append("M2  events")
        lines += buy_lines(r["m2"])
        lines.append(f"M3  slope of next 10 s change on q - price: {with_interval(m3['slope'], 'value', 3)}"
                     f" over {m3['moments']} moments (bid-ask bounce alone makes this positive)")
        lines.append("    * same on the two-sided price: "
                     f"{with_interval(m3['diagnostic_slope_on_two_sided_price'], 'value', 3)}")
        lines.append(f"    buys when the gap exceeds {GAP_BUY}: {m3['gap_signals']}")
        lines += buy_lines(m3["gap_buys"])
    lines += ["", f"=== Placebo: index {data['placebo']['index_shift_ms']} ms late ==="]
    for s in SLICES:
        lines.append(f"M2  {s}: {data['placebo']['events'][s]} events")
        lines += buy_lines(data["placebo"]["m2"][s])
    primary = data["results"]["all"]["m2"]["250"]
    lines += ["", "=== Primary: M2 at 0.25 s, all events ===",
              f"markout after fees     {with_interval(primary['markout'])}",
              f"settlement after fees  {with_interval(primary['settlement'])}",
              f"decision rule: {data['primary']['decision']}"
              + ("" if data["half"] == "test" else "  (train half: not the test)")]
    return "\n".join(lines)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("dir")
    parser.add_argument("--half", choices=("train", "test"), required=True)
    parser.add_argument("--shift-ms", type=int, default=0,
                        help="relabel the index this much later (the placebo adds 7000 more)")
    parser.add_argument("--json", help="also write the numbers here")
    args = parser.parse_args(argv)
    if args.shift_ms < 0:
        parser.error("--shift-ms cannot be negative: that would use future index values")
    if args.half == "test":
        print("WARNING: the test half should be examined once, after the code and rules "
              "are frozen in a commit.", file=sys.stderr)
    data = analyse(args.dir, args.half, args.shift_ms)
    print(report(data))
    if args.json:
        with open(args.json, "w") as f:
            json.dump(data, f, indent=1, sort_keys=True)
            f.write("\n")


if __name__ == "__main__":
    main()

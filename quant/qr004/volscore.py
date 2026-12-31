"""Score two volatility estimates on the unknown part of a settlement average (QR-004c).

At d = T-30 s, 31 of the 60 settlement prices are known. The unknown part is

    A = sum over the 29 later prices of (price - price at d) / 60, in cents.

Each estimate forecasts A as normal with mean 0 and standard deviation SPREAD * sigma.
The main score is CRPS: the Brier score added up over every possible strike. Dividing
by how widely strikes are spread turns a CRPS difference into an expected Brier gain,
G. VOLATILITY.md derives this, lists its assumptions and explains the decision rule.
A positive gain always favors the 60-second estimate.
"""

import math
import random
from collections import Counter

from quant.qr002.inputs import CUTOFF_BEFORE_CLOSE_MS, build
from quant.qr003.paired import _check_day, aggregate, quantile
from quant.qr004.baseline import variance_ms

LATER = 29                                             # samples after d
SPREAD = math.sqrt(variance_ms(LATER, 1000) / 1000) / 60          # 1.5416
STRIKE_SPREAD = math.sqrt(850)     # sd of (expected average - strike), in sigmas
MIN_VARIANCE = 1 / 6               # cent^2: noise from rounding both prices to a cent

DRAWS, SEED = 2000, 4005
MIN_MARKETS, MIN_DAYS = 340, 30
MAX_FLOORED = 0.01                 # largest share of markets needing MIN_VARIANCE
MARK = 0.0005                      # smallest mean G worth pursuing


def crps(s, a):
    """CRPS of a normal forecast (mean 0, standard deviation s) when a happens."""
    z = a / s
    density = math.exp(-z * z / 2) / math.sqrt(2 * math.pi)
    return s * (z * math.erf(z / math.sqrt(2)) + 2 * density - 1 / math.sqrt(math.pi))


def qlike(s, a):
    return (a / s) ** 2 + 2 * math.log(s)


def compare(sigma_900, sigma_60, a):
    """Scores for one market.

    The strike density uses this market's own sigma_900, because that is the
    volatility which moved the price away from this market's strike.
    """
    floor = math.sqrt(MIN_VARIANCE)
    slow, fast = max(sigma_900, floor), max(sigma_60, floor)
    density = 1 / (math.sqrt(2 * math.pi) * STRIKE_SPREAD * slow)
    loss_900 = density * crps(SPREAD * slow, a)
    loss_60 = density * crps(SPREAD * fast, a)
    return {
        "loss_900": loss_900,
        "loss_60": loss_60,
        "gain": loss_900 - loss_60,
        "qlike_gain": qlike(SPREAD * slow, a) - qlike(SPREAD * fast, a),
        "floored": min(sigma_900, sigma_60) < floor,
    }


def decide(*, markets, days, floored, gain, ci95, qlike_gain, mark=MARK):
    """Apply the fixed rule: 'pass', 'shelve' or 'inconclusive'.

    A pass claims that the 60-second estimate is better (interval above 0) and that the
    best estimate of its gain reaches the mark. It does not claim the true gain does.
    """
    if (markets < MIN_MARKETS or days < MIN_DAYS or ci95 is None
            or floored > MAX_FLOORED * markets):
        return "inconclusive"
    if ci95[1] < mark:
        return "shelve"
    if ci95[0] > 0 and gain >= mark and qlike_gain > 0:
        return "pass"
    return "inconclusive"


def evaluate(markets, *, clock="source"):
    """Score every scheduled market and apply the rule. JSON-ready, no market detail.

    markets  iterable of (market_id, day, close_ms, ticks). `day` is the sampled UTC
             day, YYYY-MM-DD. `ticks` is as in QR-002a's build(), and must run on to
             close_ms - 1 s; None means the scheduled market was absent.
    clock    passed to build(). The 29 later prices are the outcome, not an input,
             so they are taken by calculation time under either clock.
    """
    seen, status, status_by_day, scored = set(), Counter(), {}, []
    for market_id, day, close_ms, ticks in markets:
        if not isinstance(market_id, str) or not market_id or market_id in seen:
            raise ValueError(f"market_id must be a new nonempty string, got {market_id!r}")
        seen.add(market_id)
        _check_day(day)
        outcome, scores = _market(close_ms, ticks, clock)
        status[outcome] += 1
        status_by_day.setdefault(day, Counter())[outcome] += 1
        if scores:
            scored.append((day, market_id, scores))
    return {
        "clock": clock,
        "scheduled": len(seen),
        "status": dict(sorted(status.items())),
        "status_by_day": {day: dict(sorted(c.items()))
                          for day, c in sorted(status_by_day.items())},
        **_summarize(scored),
    }


def _market(close_ms, ticks, clock):
    """(status, scores or None) for one market."""
    if ticks is None:
        return "absent", None
    ticks = list(ticks)
    inputs = build(ticks, close_ms=close_ms, clock=clock)
    if inputs["status"] != "ok":
        return inputs["status"], None

    cutoff = close_ms - CUTOFF_BEFORE_CLOSE_MS
    grid = range(cutoff + 1000, close_ms, 1000)
    later = {}
    for calculation, _, price in ticks:
        if calculation in grid:
            later.setdefault(calculation, []).append(price)
    total = 0
    for second in grid:
        prices = later.get(second, [])
        if len(prices) != 1:
            return ("outcome_duplicate" if prices else "outcome_missing"), None
        if type(prices[0]) is not int or prices[0] <= 0:
            return "outcome_invalid_price", None
        total += prices[0] - inputs["prefix_cents"][-1]
    return "scored", compare(inputs["sigma_900"], inputs["sigma_60"], total / 60)


def _summarize(scored):
    days = {}
    for day, _, scores in sorted(scored, key=lambda row: row[:2]):
        days.setdefault(day, []).append(scores)
    markets, count = len(scored), len(days)
    floored = sum(scores["floored"] for _, _, scores in scored)

    def mean(key):
        if not markets:
            return None
        return math.fsum(s[key] for group in days.values() for s in group) / markets

    totals = [(math.fsum(s["gain"] for s in group), len(group)) for group in days.values()]
    ci95 = interval(totals) if count > 1 else None
    result = {
        "markets": markets,
        "days": count,
        "floored": floored,
        "gain": mean("gain"),
        "ci95": ci95,
        "qlike_gain": mean("qlike_gain"),
    }
    return {
        "disposition": decide(**result),
        **result,
        "loss_900": mean("loss_900"),
        "loss_60": mean("loss_60"),
        "equal_day_gain": math.fsum(t / n for t, n in totals) / count if count else None,
        "mark": MARK,
        "draws": DRAWS if ci95 else 0,
        "seed": SEED,
    }


def interval(day_totals):
    """95% interval for the market-weighted mean, resampling whole days."""
    values = sorted(aggregate(day_totals, picks) for picks in day_picks(len(day_totals)))
    return [quantile(values, 0.025), quantile(values, 0.975)]


def day_picks(count):
    rng = random.Random(SEED)
    return [[rng.randrange(count) for _ in range(count)] for _ in range(DRAWS)]

"""Synthetic, offline tests for the direct volatility score. No market data.

Unit tests:   python3 -B -m unittest -v quant.qr004.test_volscore
Simulations:  python3 -B -m quant.qr004.test_volscore {gaps,paths,rules,extras}
The simulations take about a minute each and produce the tables in VOLATILITY.md.
"""

import json
import math
import random
import sys
import unittest
from operator import mul
from statistics import NormalDist

from quant.qr003.paired import quantile
from quant.qr004 import volscore
from quant.qr004.baseline import probability

CLOSE = 1_800_000_000_000
P0 = 10_000_000
SETTINGS = dict(markets=400, days=36, floored=0, gain=0.0006, ci95=[0.0001, 0.0011],
                qlike_gain=0.1)


def ticks(changes, start=P0, close=CLOSE):
    """One price per second from T-930 s, moved by each change in turn."""
    out = [(close - 930_000, None, start)]
    for change in changes:
        second, _, price = out[-1]
        out.append((second + 1000, None, price + change))
    return out


# Every past change is +-10 cents, so both sigmas are exactly 10. Then a 60-cent jump
# straight after d raises all 29 later prices, so A = 29.
STEADY = [10, -10] * 450 + [60] + [0] * 28


def integrate(f, low, high, steps=20_000):
    """Midpoint rule."""
    width = (high - low) / steps
    return width * math.fsum(f(low + (i + 0.5) * width) for i in range(steps))


class Scores(unittest.TestCase):
    def test_crps_is_brier_added_over_every_strike(self):
        for s, a in ((1, 0), (1, 1.7), (2.5, -4), (0.3, 3)):
            forecast = NormalDist(0, s)
            # Brier at strike t. Split at a, where the outcome jumps.
            total = (integrate(lambda t: (1 - forecast.cdf(t) - 1) ** 2, -40, a)
                     + integrate(lambda t: (1 - forecast.cdf(t)) ** 2, a, 40))
            self.assertAlmostEqual(volscore.crps(s, a), total, places=5)

    def test_hand_values(self):
        # At a = 0: s * (2 * 0.3989423 - 0.5641896) = 0.2336950 s.
        self.assertAlmostEqual(volscore.crps(2, 0), 0.467390, places=6)
        self.assertAlmostEqual(volscore.qlike(2, 6), 9 + 1.3862944, places=6)
        # Weights 29..1: 8555. sqrt(8555) / 60 = 1.541554.
        self.assertAlmostEqual(volscore.SPREAD, 1.541554, places=6)

    def test_gain_is_brier_averaged_over_spread_strikes(self):
        # Use the Stage A forecast itself, over strikes spread around the expected
        # average with standard deviation sqrt(850) * sigma_900.
        slow, fast, a = 300, 150, 400                   # cents
        strikes = NormalDist(0, math.sqrt(850) * slow)

        def brier_gain(distance):                       # strike minus expected average
            strike = P0 + round(distance)
            p = [probability((P0,) * 31, spot_cents=P0, strike_cents=strike, sigma=s,
                             first_ms=1000, comparison="raw") for s in (slow, fast)]
            yes = a >= round(distance)
            return (p[0] - yes) ** 2 - (p[1] - yes) ** 2
        exact = math.fsum(brier_gain(t) * strikes.pdf(t) for t in range(-5000, 5001))
        gain = volscore.compare(slow, fast, a)["gain"]
        self.assertAlmostEqual(gain / exact, 1, delta=0.005)

    def test_each_market_uses_its_own_volatility(self):
        # Scaling every price move by 10 leaves probabilities, and so G, unchanged.
        one, ten = volscore.compare(20, 30, 25), volscore.compare(200, 300, 250)
        self.assertAlmostEqual(one["gain"], ten["gain"], places=12)
        self.assertAlmostEqual(one["qlike_gain"], ten["qlike_gain"], places=12)

    def test_floor(self):
        floor = math.sqrt(1 / 6)
        self.assertFalse(volscore.compare(floor, 1, 0)["floored"])
        for pair in ((0, 1), (1, 0), (0, 0)):
            self.assertTrue(volscore.compare(*pair, 1)["floored"])
        self.assertEqual(volscore.compare(0, 0, 5)["gain"], 0)
        self.assertEqual(volscore.compare(2, 0, 5)["gain"],
                         volscore.compare(2, floor, 5)["gain"])


class Rule(unittest.TestCase):
    def check(self, expected, **changes):
        self.assertEqual(volscore.decide(**{**SETTINGS, **changes}), expected)

    def test_each_condition(self):
        self.check("pass")
        self.check("pass", markets=340, days=30, floored=3, gain=0.0005)
        self.check("shelve", gain=0.0001, ci95=[0.00001, 0.00049])
        self.check("shelve", gain=-0.0001, ci95=[-0.0002, -0.00001])
        for changes in (dict(markets=339), dict(days=29), dict(ci95=None),
                        dict(ci95=[0, 0.0011]), dict(qlike_gain=0),
                        dict(gain=0.00049), dict(floored=5),
                        dict(gain=0.0001, ci95=[0.0, 0.0005])):
            with self.subTest(changes):
                self.check("inconclusive", **changes)

    def test_few_days_or_floored_markets_cannot_shelve_either(self):
        low = dict(gain=0, ci95=[-0.0001, 0.0001])
        self.check("shelve", **low)
        self.check("inconclusive", **low, days=29)
        self.check("inconclusive", **low, floored=5)

    def test_winning_on_qlike_but_losing_on_brier_does_not_pass(self):
        # 60 s is twice as wide. Most A are 0, where wide is worse on both scores. One
        # A in ten is 8 baseline standard deviations out: QLIKE's square makes that
        # decisive (48 gained against 9 * 1.39 lost), CRPS counts it only linearly.
        s = volscore.SPREAD * 10
        rows = []
        for i in range(400):
            a = 8 * s if i % 10 == 0 else 0
            rows.append((f"2026-01-{i % 30 + 1:02}", str(i), volscore.compare(10, 20, a)))
        # Spread the large ones over days, so the interval is not the reason.
        rows = [(f"2026-01-{i // 14 + 1:02}", key, row) for i, (_, key, row) in enumerate(rows)]
        result = volscore._summarize(rows)
        self.assertGreater(result["qlike_gain"], 0)
        self.assertLess(result["gain"], 0)
        self.assertNotEqual(result["disposition"], "pass")


class Evaluate(unittest.TestCase):
    def one(self, data, **options):
        return volscore.evaluate([("m", "2026-01-01", CLOSE, data)], **options)

    def test_hand_example(self):
        result = self.one(ticks(STEADY))
        self.assertEqual(result["status"], {"scored": 1})
        expected = 0.3989423 / (math.sqrt(850) * 10) * volscore.crps(15.41554, 29)
        self.assertAlmostEqual(result["loss_900"], expected, places=8)
        self.assertEqual((result["gain"], result["qlike_gain"]), (0, 0))
        self.assertIsNone(result["ci95"])               # one day
        self.assertEqual(result["disposition"], "inconclusive")

    def test_later_prices_change_the_outcome_only(self):
        data = ticks([20, -20] * 420 + [5, -5] * 30 + [0] * 29)   # calm lately
        calm = self.one(data)
        moved = self.one(data[:901] + [(s, r, p + 500) for s, r, p in data[901:]])
        self.assertGreater(calm["gain"], 0)             # A = 0 rewards the narrow one
        self.assertLess(moved["gain"], 0)               # a big move punishes it
        self.assertEqual(self.one(data + [(CLOSE, None, 1)]), calm)   # T is outside

    def test_missing_duplicate_invalid_and_absent(self):
        data = ticks(STEADY)
        def bad(i):
            return data[:i] + [(data[i][0], None, 0)] + data[i + 1:]
        cases = [
            ("absent", None), ("missing", data[1:]), ("missing", data[:900] + data[901:]),
            ("duplicate", data + data[:1]), ("invalid_price", bad(900)),
            ("outcome_missing", data[:901] + data[902:]), ("outcome_missing", data[:-1]),
            ("outcome_duplicate", data + data[-1:]), ("outcome_invalid_price", bad(929)),
        ]
        for status, case in cases:
            with self.subTest(status):
                result = self.one(case)
                self.assertEqual(result["status"], {status: 1})
                self.assertEqual(result["disposition"], "inconclusive")
                self.assertIsNone(result["gain"])

    def test_late_input_is_excluded_but_a_late_outcome_is_not(self):
        on_time = [(s, s, p) for s, _, p in ticks(STEADY)]
        delayed = [(s, s + 1, p) for s, _, p in on_time]        # price at d misses d
        self.assertEqual(self.one(on_time, clock="receipt")["status"], {"scored": 1})
        self.assertEqual(self.one(delayed, clock="receipt")["status"], {"late": 1})
        self.assertEqual(self.one(delayed)["status"], {"scored": 1})
        outcome_late = on_time[:901] + delayed[901:]
        self.assertEqual(self.one(outcome_late, clock="receipt")["status"], {"scored": 1})

    def sample(self, frozen):
        """360 markets on 36 days, calm lately. `frozen` of them have no recent moves."""
        for i in range(360):
            last = [0] * 60 if i < frozen else [10, -10] * 30
            yield (f"m{i:03}", f"2026-{i % 36 // 28 + 1:02}-{i % 36 % 28 + 1:02}", CLOSE,
                   ticks([20, -20] * 420 + last + [i % 7] + [0] * 28))

    def test_whole_run_and_zero_volatility_limit(self):
        result = volscore.evaluate(self.sample(3))
        self.assertEqual((result["markets"], result["days"], result["floored"]), (360, 36, 3))
        self.assertEqual(result["disposition"], "pass")
        self.assertEqual(sum(d["scored"] for d in result["status_by_day"].values()), 360)
        json.dumps(result, allow_nan=False)
        self.assertEqual(volscore.evaluate(list(self.sample(3))[::-1]), result)
        self.assertEqual(volscore.evaluate(self.sample(4))["disposition"], "inconclusive")

    def test_empty_and_invalid_calls(self):
        self.assertEqual(volscore.evaluate([])["disposition"], "inconclusive")
        row = ("m", "2026-01-01", CLOSE, None)
        for rows in ([row, row], [("", *row[1:])], [("m", "20260101", CLOSE, None)]):
            with self.assertRaises(ValueError):
                volscore.evaluate(rows)


class Simulator(unittest.TestCase):
    def test_fast_interval_matches_the_real_one(self):
        rng = random.Random(1)
        totals = [(rng.gauss(0, 1), 12) for _ in range(36)]
        totals[0] = (totals[0][0], 11)
        fast = fast_interval(totals, volscore.day_picks(36))
        for a, b in zip(fast, volscore.interval(totals)):
            self.assertAlmostEqual(a, b, places=12)


# ---- Simulations. Everything below is invented; no setting is fitted to real prices.

# name: (sd of log volatility, half-life in minutes, jumps per minute, jump size in
#        one-second sds, constant baseline error, multiplier on A)
STEADY_VOL = (0, 1, 0, 0, 1, 1)
SCENARIOS = {
    "steady": STEADY_VOL,
    "steady, jumps": (0, 1, .2, 8, 1, 1),
    "mild, jumps": (.3, 15, .2, 8, 1, 1),
    "medium, slow": (.5, 60, 0, 0, 1, 1),
    "medium": (.5, 15, 0, 0, 1, 1),
    "medium, jumps": (.5, 15, .2, 8, 1, 1),
    "medium, fast": (.5, 5, 0, 0, 1, 1),
    "strong, jumps": (.8, 30, .2, 8, 1, 1),
    "strong, fast": (.8, 10, 0, 0, 1, 1),
}
EXTRAS = {
    "baseline 0.7x": (0, 1, 0, 0, .7, 1),
    "baseline 1.5x": (0, 1, 0, 0, 1.5, 1),
    "baseline 1.62x": (0, 1, 0, 0, 1.62, 1),               # true G is about the mark
    "baseline 2x": (0, 1, 0, 0, 2, 1),
    "both 30% low": (0, 1, 0, 0, 1, 1.3),
    "both 30% high": (0, 1, 0, 0, 1, .77),
    "baseline 0.85x, jumps": (0, 1, .2, 8, .85, 1),
    "rare huge jumps": (.5, 15, .05, 20, 1, 1),
}


def market(rng, tau, half_life, rate, size, error, scale):
    """sigma_900, sigma_60, A, volatility after d, and the true strike density.

    Volatility is constant within each of 15 minutes and wanders between them. A sum
    of 60 squared Gaussian moves is a gamma draw, so no one-second path is needed.
    """
    keep = .5 ** (1 / half_life)
    x, squares, spread, jump_sum = rng.gauss(0, tau), [], 0, 0
    past = math.sqrt((900 * error ** 2 - 60) / 840)     # makes sigma_900 = error
    for minute in range(15):
        if minute:
            x = keep * x + rng.gauss(0, tau * math.sqrt(1 - keep * keep))
        v = math.exp(x) * (past if minute < 14 else 1)
        total = v * v * rng.gammavariate(30, 2)
        # Variance of (expected average - strike). The averaging windows at each end
        # shrink the first and last minute's share; the shares add up to 877.6.
        spread += v * v * {0: 50.5, 14: 47.1}.get(minute, 60)
        at = rng.expovariate(rate) if rate else 1
        while at < 1:
            jump = rng.gauss(0, size) * v
            total += jump * jump + 2 * jump * v * rng.gauss(0, 1)
            weight = min(1, .5 + minute + at, (15.5 - minute - at) if minute == 14 else 1)
            jump_sum += jump * weight
            at += rng.expovariate(rate)
        squares.append(total)
    x = keep ** .75 * x + rng.gauss(0, tau * math.sqrt(1 - keep ** 1.5))
    v = math.exp(x)
    a = v * volscore.SPREAD * rng.gauss(0, 1)
    at = rng.expovariate(rate) * 60 if rate else 99
    while at < 29:
        a += rng.gauss(0, size) * v * (29 - int(at)) / 60
        at += rng.expovariate(rate) * 60
    # Chance density of a strike at the expected average, given this market's moves.
    density = math.exp(-jump_sum ** 2 / 2 / spread) / math.sqrt(2 * math.pi * spread)
    after = v * math.sqrt(1 + rate / 60 * size * size)
    return math.sqrt(sum(squares) / 900), math.sqrt(squares[-1] / 60), a * scale, after, density


def fast_interval(totals, picks):
    """volscore.interval with the picks drawn once and plain sums."""
    sums, sizes = zip(*totals)
    values = sorted(sum(map(sums.__getitem__, p)) / sum(map(sizes.__getitem__, p))
                    for p in picks)
    return [quantile(values, .025), quantile(values, .975)]


def simulate(name, settings, studies=400, days=36, markets=423, vary=.5):
    """Repeat a whole study. `vary` is the day-to-day sd of log(tau)."""
    rng = random.Random(4006)
    picks = volscore.day_picks(days)
    sizes = [markets // days + (i < markets % days) for i in range(days)]
    tau, *rest = settings
    results, brier, best = [], 0, 0
    for _ in range(studies):
        totals, q = [], 0
        for size in sizes:
            t = tau * math.exp(rng.gauss(0, vary) - vary * vary) if tau else 0
            day = 0
            for _ in range(size):
                slow, fast, a, after, density = market(rng, t, *rest)
                scores = volscore.compare(slow, fast, a)
                day += scores["gain"]
                q += scores["qlike_gain"]
                crps = [volscore.crps(volscore.SPREAD * s, a) for s in (slow, fast, after)]
                brier += density * (crps[0] - crps[1])
                best += .3989423 / (volscore.STRIKE_SPREAD * slow) * (crps[0] - crps[2])
            totals.append((day, size))
        results.append((sum(t for t, _ in totals) / markets, fast_interval(totals, picks),
                        q / markets))
    n = studies * markets
    truth = sum(g for g, _, _ in results) / studies
    se = math.sqrt(sum((g - truth) ** 2 for g, _, _ in results) / studies)

    def rate(f):
        return f"{100 * sum(map(f, results)) / studies:3.0f}"

    def verdict(result):
        # Few-day cases waive the 30-day minimum, to show what it protects against.
        g, ci, q = result
        return volscore.decide(markets=markets, days=max(days, 30), floored=0, gain=g,
                               ci95=ci, qlike_gain=q)
    cells = [name, f"{truth * 1e4:.2f}", f"{brier / n * 1e4:.2f}", f"{best / n * 1e4:.2f}",
             f"{se * 1e4:.2f}", rate(lambda r: r[1][0] <= truth <= r[1][1]),
             rate(lambda r: r[1][0] > 0)]
    cells += [rate(lambda r: verdict(r) == v) for v in ("pass", "shelve", "inconclusive")]
    print("| " + " | ".join(cells) + " |", flush=True)


HEADER = ("| Scenario | G | true Brier gain | perfect-knowledge G | SE | covered % | lower>0 % "
          "| pass % | shelve % | inconclusive % |\n" + "|---" * 10 + "|")


def paths(count=60_000, futures=20):
    """One-second paths with real strikes and Yes/No results, against G.

    Volatility halves from 2.05 to 1 a minute before d, so sigma_900 is twice too high.
    Each path is continued many times, to average out luck in the last 29 seconds.
    Shares only baseline.probability and compare() with the simulator above.
    """
    rng = random.Random(4008)
    past = math.sqrt((4 * 900 - 60) / 840) * 300
    brier, gains = [], []
    for _ in range(count):
        moves = [rng.gauss(0, past) for _ in range(870)] + [rng.gauss(0, 300) for _ in range(60)]
        price, prices = P0, [P0]                        # T-960 ... T-30
        for move in moves:
            price += move
            prices.append(price)
        strike = round(sum(prices[:60]) / 60)
        prefix = tuple(map(round, prices[900:]))
        slow = math.sqrt(sum(map(mul, moves[30:], moves[30:])) / 900)
        fast = math.sqrt(sum(map(mul, moves[870:], moves[870:])) / 60)
        p, r = (probability(prefix, spot_cents=round(price), strike_cents=strike, sigma=s,
                            first_ms=1000, comparison="raw") for s in (slow, fast))
        known = (sum(prices[900:]) + 29 * price) / 60 - strike
        # Far from the strike both forecasts are 0 or 1 and right, so one future will do.
        near = abs(known) < 10 * volscore.SPREAD * slow
        total = 0
        for i in range(futures if near else 1):
            a = sum(k * rng.gauss(0, 300) for k in range(1, 30)) / 60
            yes = known + a >= 0
            total += (p - yes) ** 2 - (r - yes) ** 2
        brier.append(total / (i + 1))
        gains.append(volscore.compare(slow, fast, a)["gain"])
    for name, values in (("Yes/No Brier gain", brier), ("G", gains)):
        mean = sum(values) / count
        sd = math.sqrt(sum((v - mean) ** 2 for v in values) / count)
        print(f"{name}: {mean:.6f}, standard error {sd / math.sqrt(count):.6f}")


def gaps():
    """What a Brier gain means in cents, if the 60 s forecast is exactly right.

    The baseline is wrong by a constant factor r. z is (expected average - strike) in
    units of A's true standard deviation; its spread follows sigma_900, as G assumes.
    """
    phi = NormalDist()
    print("| r | Brier gain | rms gap, all | contested | rms gap, contested | mean fee, contested "
          "| gap beats fee | profit per market |\n" + "|---" * 8 + "|")
    for r in (1.33, 1.6, 2):
        spread = NormalDist(0, volscore.STRIKE_SPREAD * r / volscore.SPREAD)
        gain = contested = inside = fees = beats = profit = 0
        for i in range(-20_000, 20_001):
            z = i / 1000
            weight = spread.pdf(z) / 1000
            p, base = phi.cdf(z), phi.cdf(z / r)
            gap, fee = abs(p - base), .07 * base * (1 - base)
            gain += weight * gap * gap
            if .01 < base < .99:            # a price someone could trade at
                contested += weight
                inside += weight * gap * gap
                fees += weight * fee
                if gap > fee:
                    beats += weight
                    profit += weight * (gap - fee)
        print(f"| {r} | {gain:.5f} | {100 * math.sqrt(gain):.1f}c | {100 * contested:.0f}% "
              f"| {100 * math.sqrt(inside / contested):.1f}c | {100 * fees / contested:.2f}c "
              f"| {100 * beats:.0f}% | {100 * profit:.2f}c |")


def main(kind):
    if kind == "paths":
        return paths()
    if kind == "gaps":
        return gaps()
    print(HEADER)
    if kind == "rules":
        for name, settings in SCENARIOS.items():
            simulate(name, settings, studies=300)
        return None
    for name, settings in EXTRAS.items():
        simulate(name, settings, studies=200)
    simulate("calm, a few wild days", (.4, 10, .2, 8, 1, 1), studies=400, vary=1.2)
    for days in (5, 10, 36):
        simulate(f"strong, fast, uneven, {days} days", SCENARIOS["strong, fast"], studies=200,
                 days=days, vary=1)
    return None


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1] in ("gaps", "paths", "rules", "extras"):
        main(sys.argv[1])
    else:
        unittest.main()

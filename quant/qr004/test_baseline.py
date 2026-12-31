"""Synthetic, offline tests for the QR-004 Stage A forecast. No market data.

Expected values come from hand arithmetic in the comments, a slow covariance sum,
or simulated price paths. The simulation settings are fixed in PROTOCOL.md.
"""

import math
import random
import unittest
from fractions import Fraction
from statistics import NormalDist

from quant.qr004.baseline import probability, variance_ms
from research.kl01_lag import q_value

CLOSE = 1_800_000_000_000               # a whole-second close on the synthetic clock

# Simulation settings, chosen before the first run. Do not tune them to pass.
SEED = 4004
PATHS = 40_000
TOLERANCE_SE = 4
CASES = {
    "pre-window, T-90 s": dict(
        prefix=(), spot=10_000_000, strike=10_003_000, sigma=500.0, first_ms=30_000),
    "partial, T-30 s": dict(
        prefix=tuple(10_000_000 + 40 * i for i in range(31)), spot=10_001_200,
        strike=10_000_500, sigma=300.0, first_ms=1_000),
    "partial, T-29.6 s": dict(
        prefix=(10_000,) * 31, spot=10_003, strike=10_003, sigma=2.0, first_ms=600),
}


def forecast(prefix, spot, strike, sigma, first_ms, comparison="raw"):
    return probability(prefix, spot_cents=spot, strike_cents=strike, sigma=sigma,
                       first_ms=first_ms, comparison=comparison)


def pairwise_ms(horizons):
    """Variance of a sum of random-walk values: Cov(W_a, W_b) = min(a, b)."""
    return sum(min(a, b) for a in horizons for b in horizons)


def horizons_ms(n, first_ms):
    return [first_ms + 1000 * j for j in range(n)]


def simulate(rng, prefix, spot, strike, sigma, first_ms):
    """Fractions of paths ending Yes under each comparison.

    Walks one path at a time and averages 60 prices. It uses no variance formula.
    """
    n, yes = 60 - len(prefix), {"raw": 0, "half_up": 0}
    first_step, step = sigma * math.sqrt(first_ms / 1000), sigma
    for _ in range(PATHS):
        price = spot
        total = sum(prefix)
        for j in range(n):
            price += rng.gauss(0.0, first_step if j == 0 else step)
            total += price
        mean = total / 60
        yes["raw"] += mean >= strike
        yes["half_up"] += math.floor(mean + 0.5) >= strike
    return {k: v / PATHS for k, v in yes.items()}


def inputs_at(ticks, *, close_ms, cutoff_ms):
    """Test-only adapter: (calculation_ms, receipt_ms, cents) rows to forecast inputs.

    Returns ("ok", inputs) or (reason, None). Only rows calculated by the cutoff are
    looked at, and only rows also received by then can supply a price.
    """
    start = close_ms - 60_000
    past = [t for t in ticks if t[0] <= cutoff_ms]
    if any(receipt < calculated for calculated, receipt, _ in past):
        return "clock_order", None
    seen = [t for t in past if t[1] <= cutoff_ms]
    known = max(0, min(60, (cutoff_ms - start) // 1000 + 1))
    prefix = []
    for second in range(start, start + known * 1000, 1000):
        prices = [cents for calculated, _, cents in seen if calculated == second]
        if not prices:
            late = any(calculated == second for calculated, _, _ in past)
            return ("late" if late else "missing"), None
        if len(prices) > 1:
            return "duplicate", None
        prefix.append(prices[0])
    if not seen:
        return "missing", None
    first_ms = start + known * 1000 - cutoff_ms if known < 60 else 0
    return "ok", dict(prefix=tuple(prefix), spot=max(seen)[2], first_ms=first_ms)


def path(cutoff_ms, future=10_000):
    """One tick a second from T-90 s, received 50 ms later; `future` after the cutoff."""
    rows = []
    for i in range(90):
        t = CLOSE - 90_000 + 1000 * i
        rows.append((t, t + 50, 10_000 + i if t + 50 <= cutoff_ms else future))
    return rows


class CovarianceTests(unittest.TestCase):                                       # AC1
    def test_two_samples(self):
        # The first 0.5 s moves both samples (4 x 0.5), the next 1 s moves one: 3.
        self.assertEqual(variance_ms(2, 500), 3000)
        # Average sd is sigma*sqrt(3)/60. With sigma = 60/sqrt(3) it is one cent,
        # so a mean one cent above the strike is one standard deviation ahead.
        p = forecast((10_000,) * 58, 10_030, 10_000, 60 / math.sqrt(3), 500)
        self.assertAlmostEqual(p, NormalDist().cdf(1), places=14)

    def test_every_count_against_pairwise_covariances(self):
        for n in range(1, 61):
            for first_ms in (1, 137, 500, 999, 1000, 1500, 30_000, 840_250):
                oracle = pairwise_ms(horizons_ms(n, first_ms))
                self.assertEqual(variance_ms(n, first_ms), oracle, (n, first_ms))
                if n < 60 and first_ms > 1000:
                    continue                # a known prefix means the next sample is near
                prefix = tuple(10_000 + 3 * i for i in range(60 - n))
                mean = Fraction(sum(prefix) + n * 10_050, 60)
                sd = 20 * math.sqrt(Fraction(oracle, 1000 * 3600))
                expected = NormalDist(float(mean), sd).cdf  # P(mean >= K) = 1 - cdf(K)
                for strike in (10_020, 10_060):
                    actual = forecast(prefix, 10_050, strike, 20, first_ms)
                    self.assertAlmostEqual(actual, 1 - expected(strike), places=11)

    def test_protocol_cutoff(self):
        # 29 samples, next in 1 s: 1^2 + ... + 29^2 = 8555.
        self.assertEqual(variance_ms(29, 1000), 8_555_000)
        self.assertEqual(sum(k * k for k in range(1, 30)), 8555)


class ComparisonTests(unittest.TestCase):                                       # AC2
    def test_symmetric_tie_and_loss(self):
        self.assertEqual(forecast((), 10_000, 10_000, 5, 1000), 0.5)
        self.assertEqual(forecast((10_000,) * 60, 10_000, 10_000, 5, 0), 1)
        self.assertEqual(forecast((9_999,) * 60, 10_000, 10_000, 5, 0), 0)

    def test_half_up_moves_the_threshold_half_a_cent(self):
        # n = 1, first_ms = 1000: the mean has sd sigma/60. Sigma 30 makes it 0.5 cent.
        args = (10_000,) * 59, 10_000, 10_000, 30, 1000
        self.assertEqual(forecast(*args), 0.5)
        self.assertAlmostEqual(forecast(*args, "half_up"), NormalDist().cdf(1), places=14)

    def test_monotone_in_strike(self):
        for comparison in ("raw", "half_up"):
            p = [forecast((10_000,) * 31, 10_000, k, 40, 1000, comparison)
                 for k in range(9_700, 10_301)]
            self.assertTrue(all(a >= b for a, b in zip(p, p[1:])))
            self.assertGreater(p[0], 0.99)
            self.assertLess(p[-1], 0.01)

    def test_terminal_rounding(self):
        # Sums are 60 x mean. Half a cent below 10000 is 599970.
        for total, raw, half_up in ((600_000, 1, 1), (599_999, 0, 1), (599_994, 0, 1),
                                    (599_970, 0, 1), (599_969, 0, 0)):
            prefix = (10_000,) * 59 + (total - 590_000,)
            for comparison, expected in (("raw", raw), ("half_up", half_up)):
                p = forecast(prefix, 1, 10_000, 5, 0, comparison)
                self.assertEqual(p, expected, (total, comparison))
        # 599994 is the USD 99.999 mean: below USD 100.00 raw, equal once rounded.

    def test_zero_volatility_is_the_same_exact_comparison(self):
        # 59 known plus one unknown held at spot; the sum decides, spot included.
        for spot, raw, half_up in ((10_000, 1, 1), (9_970, 0, 1), (9_969, 0, 0)):
            for sigma in (0, 0.0):
                args = (10_000,) * 59, spot, 10_000, sigma, 1000
                self.assertEqual(forecast(*args), raw)
                self.assertEqual(forecast(*args, "half_up"), half_up)

    def test_large_integers_stay_exact(self):
        big = 10**17                        # one cent here is below float resolution
        self.assertEqual(forecast((big,) * 60, big, big, 1, 0), 1)
        self.assertEqual(forecast((big,) * 59 + (big - 1,), big, big, 1, 0), 0)

    def test_extreme_volatility(self):
        for sigma in (5e-324, 1e308):
            for strike in (9_999, 10_000, 10_001):
                p = forecast((10_000,) * 59, 10_000, strike, sigma, 1)
                self.assertTrue(0 <= p <= 1)


class InputTests(unittest.TestCase):                                            # AC3
    def test_rejects_invalid_inputs(self):
        good = dict(prefix=(10_000,) * 31, spot=10_000, strike=10_000, sigma=5.0,
                    first_ms=1000, comparison="raw")
        forecast(**good)
        bad = {
            "prefix": [(10_000,) * 61, [10_000] * 31, None, (10_000,) * 30 + (0,),
                       (10_000,) * 30 + (-1,), (10_000,) * 30 + (10_000.0,),
                       (10_000,) * 30 + (True,), (10_000,) * 30 + (None,),
                       (10_000,) * 60],     # nothing remains, yet first_ms is positive
            "spot": [0, -1, 10_000.0, True, None, math.nan],
            "strike": [0, -1, 10_000.0, True, None, math.inf],
            "sigma": [-1, -1e-9, math.nan, math.inf, -math.inf, True, None, "5", 10**400],
            "first_ms": [0, -1, 1000.0, True, None, 1001],
            "comparison": ["half_even", None, "", ["raw"]],
        }
        for name, values in bad.items():
            for value in values:
                with self.subTest(name=name, value=str(value)[:40]):
                    with self.assertRaises(ValueError):
                        forecast(**{**good, name: value})
        with self.assertRaises(ValueError):
            forecast((), 10_000, 10_000, 5, 0)      # 60 remain, so a delay is needed
        with self.assertRaises(ValueError):
            forecast((), 10**400, 10_000, 5, 1000)  # beyond floating point

    def test_variance_helper_rejects_invalid_counts(self):
        for n, first_ms in ((0, 1), (61, 1), (True, 1), (2.0, 1), (1, 0), (1, True)):
            with self.assertRaises(ValueError):
                variance_ms(n, first_ms)

    def test_future_observations_change_nothing(self):
        for before_close in (75_000, 60_500, 30_000 - 50, 29_600, 900):
            cutoff = CLOSE - before_close
            results = set()
            for future in (1, 10_000, 10**9, -5, None):
                status, inputs = inputs_at(path(cutoff, future), close_ms=CLOSE,
                                           cutoff_ms=cutoff)
                self.assertEqual(status, "ok")
                results.add(forecast(**inputs, strike=10_050, sigma=20))
            self.assertEqual(len(results), 1)

    def test_future_calculation_with_an_early_receipt_is_ignored(self):
        cutoff = CLOSE - 30_000 + 50
        rows = path(cutoff)
        impossible = (cutoff + 950, cutoff - 1, 99_999)
        self.assertEqual(inputs_at(rows + [impossible], close_ms=CLOSE, cutoff_ms=cutoff),
                         inputs_at(rows, close_ms=CLOSE, cutoff_ms=cutoff))

    def test_adapter_values(self):
        # At T-29.6 s, seconds T-60..T-30 are in (prices 10030..10060); next in 600 ms.
        cutoff = CLOSE - 29_600
        rows = path(cutoff) + [(cutoff - 200, cutoff, 10_077)]
        status, inputs = inputs_at(rows, close_ms=CLOSE, cutoff_ms=cutoff)
        self.assertEqual(inputs, dict(prefix=tuple(range(10_030, 10_061)),
                                      spot=10_077, first_ms=600))
        self.assertEqual(inputs_at(path(CLOSE), close_ms=CLOSE, cutoff_ms=CLOSE)[1]["first_ms"], 0)

    def test_receipt_boundary(self):
        cutoff = CLOSE - 30_000
        rows = [r for r in path(CLOSE) if r[0] != cutoff]
        for receipt, expected in ((cutoff - 1, "clock_order"), (cutoff, "ok"),
                                  (cutoff + 1, "late")):
            status, inputs = inputs_at(rows + [(cutoff, receipt, 10_060)],
                                       close_ms=CLOSE, cutoff_ms=cutoff)
            self.assertEqual(status, expected)
            self.assertEqual(inputs is None, expected != "ok")
        self.assertEqual(inputs_at(rows, close_ms=CLOSE, cutoff_ms=cutoff), ("missing", None))

    def test_duplicates(self):
        cutoff = CLOSE - 29_000 + 50
        rows = path(cutoff)
        copy = rows[40]
        self.assertEqual(inputs_at(rows + [copy], close_ms=CLOSE, cutoff_ms=cutoff)[0], "duplicate")
        late = (copy[0], cutoff + 1, copy[2])
        self.assertEqual(inputs_at(rows + [late], close_ms=CLOSE, cutoff_ms=cutoff),
                         inputs_at(rows, close_ms=CLOSE, cutoff_ms=cutoff))


class SimulationTests(unittest.TestCase):                                       # AC4
    def test_against_simulated_increments(self):
        rng = random.Random(SEED)
        lines, failures = [], []
        for name, case in CASES.items():
            n = 60 - len(case["prefix"])
            margin = sum(case["prefix"]) + n * case["spot"] - 60 * case["strike"]
            # A wrong model that forgets the samples share a path: variances only.
            wrong_sd = case["sigma"] * math.sqrt(sum(horizons_ms(n, case["first_ms"])) / 1000)
            for comparison, simulated in simulate(rng, **case).items():
                p = forecast(**case, comparison=comparison)
                error = math.sqrt(p * (1 - p) / PATHS)
                z = (simulated - p) / error
                wrong = NormalDist().cdf((margin + 30 * (comparison == "half_up")) / wrong_sd)
                lines.append(f"{name:<18} {comparison:<8} analytical {p:.5f} simulated "
                             f"{simulated:.5f} se {error:.5f} z {z:+.2f} independent {wrong:.5f}")
                if abs(z) > TOLERANCE_SE:
                    failures.append(lines[-1])
                if abs(simulated - wrong) <= TOLERANCE_SE * error:
                    failures.append("cannot detect the wrong model: " + lines[-1])
        print("\n" + "\n".join(lines), flush=True)
        self.assertEqual(failures, [])


class ExistingModelTests(unittest.TestCase):
    """KL-01 already has this Gaussian calculation, in dollars and floats."""

    def kl01(self, prefix, spot, strike, sigma, first_ms):
        t = CLOSE - 60_000 + 1000 * len(prefix) - first_ms
        return q_value(t, CLOSE, strike / 100, spot / 100, sum(prefix) / 100,
                       len(prefix), sigma / 100)

    def test_same_raw_probability_while_samples_remain(self):
        for n in range(1, 61):
            for first_ms in (200, 1000):
                args = tuple(10_000 + i for i in range(60 - n)), 10_040, 10_035, 25.0, first_ms
                self.assertAlmostEqual(forecast(*args), self.kl01(*args), places=10)

    def test_known_differences(self):
        # KL-01 rounds only once everything is known. Before that it compares raw.
        self.assertEqual(self.kl01((10_000,) * 59 + (9_970,), 1, 10_000, 1.0, 0), 1)
        args = (10_000,) * 59, 10_000, 10_000, 30.0, 1000
        self.assertAlmostEqual(self.kl01(*args), 0.5, places=8)
        self.assertGreater(forecast(*args, "half_up"), 0.84)
        with self.assertRaises(ZeroDivisionError):
            self.kl01((10_000,) * 59, 10_000, 10_000, 0.0, 1000)


if __name__ == "__main__":
    unittest.main()

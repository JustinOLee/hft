"""Synthetic, offline tests for QR-003a paired Brier scoring. No real market data.

Expected values are worked by hand in the comments or rebuilt by a slow
independent expansion, not taken from the code under test.
"""

import json
import math
import random
import statistics
import unittest

from quant.qr003 import paired

A, B, C, D, E = ("2026-01-05", "2026-01-06", "2026-01-07", "2026-01-08", "2026-01-09")

# Unequal day sizes (4, 1, 3, 2, 1) so row and day weighting differ.
VARIED = [
    ("m01", A, 1, 0.50, 0.90), ("m02", A, 0, 0.40, 0.10), ("m03", A, 1, 0.70, 0.60),
    ("m04", A, 0, 0.20, 0.25), ("m05", B, 1, 0.90, 0.20), ("m06", C, 0, 0.55, 0.35),
    ("m07", C, 1, 0.45, 0.80), ("m08", C, 0, 0.05, 0.00), ("m09", D, 1, 0.30, 0.65),
    ("m10", D, 0, 0.60, 0.95), ("m11", E, 1, 1.00, 0.75),
]


def swap(rows):
    return [(i, day, y, fast, base) for i, day, y, base, fast in rows]


def slow_interval(rows, draws, seed):
    """Expand every sampled day into its rows, repeats included, then average."""
    days = sorted({row[1] for row in rows})
    rng = random.Random(seed)
    values = []
    for _ in range(draws):
        sample = []
        for _ in days:
            day = days[rng.randrange(len(days))]
            sample += [row for row in rows if row[1] == day]
        values.append(statistics.fmean(
            (base - y) ** 2 - (fast - y) ** 2 for _, _, y, base, fast in sample))
    # The inclusive method is linear interpolation at q * (n - 1); cut i is q = i / 40.
    cuts = statistics.quantiles(values, n=40, method="inclusive")
    return [cuts[0], cuts[-1]]


class SingleMarket(unittest.TestCase):
    def test_ac1_one_yes(self):
        # base (0.5-1)^2 = 0.25, fast (1-1)^2 = 0.
        self.assertEqual(paired.summarize([("m1", A, 1, 0.5, 1)]), {
            "markets": 1, "days": 1, "brier_base": 0.25, "brier_fast": 0.0,
            "improvement": 0.25, "equal_day_improvement": 0.25,
            "ci95": None, "draws": 0, "seed": 4003})

    def test_ac1_swapping_methods_reverses_sign(self):
        result = paired.summarize([("m1", A, 1, 1, 0.5)])
        self.assertEqual((result["brier_base"], result["brier_fast"]), (0.0, 0.25))
        self.assertEqual(result["improvement"], -0.25)
        self.assertEqual(result["equal_day_improvement"], -0.25)

    def test_one_day_with_many_markets_has_no_interval(self):
        rows = [row for row in VARIED if row[1] == A]
        result = paired.summarize(rows, draws=50, seed=9)
        self.assertEqual((result["markets"], result["days"]), (4, 1))
        self.assertIsNone(result["ci95"])
        self.assertEqual((result["draws"], result["seed"]), (0, 9))


class UnequalDays(unittest.TestCase):
    ROWS = [("m1", A, 1, 0.5, 1), ("m2", A, 1, 0.5, 1), ("m3", B, 1, 1, 0.5)]

    def test_ac2_point_estimates(self):
        # Differences +1/4, +1/4, -1/4: market mean 1/12, daily means +1/4 and -1/4.
        result = paired.summarize(self.ROWS)
        self.assertEqual((result["markets"], result["days"]), (3, 2))
        self.assertAlmostEqual(result["improvement"], 1 / 12, places=15)
        self.assertEqual(result["equal_day_improvement"], 0.0)
        self.assertAlmostEqual(result["brier_base"], 1 / 6, places=15)   # (1/4+1/4+0)/3
        self.assertAlmostEqual(result["brier_fast"], 1 / 12, places=15)  # (0+0+1/4)/3

    def test_ac2_four_ordered_resamples(self):
        totals = [(0.5, 2), (-0.25, 1)]  # (summed difference, markets) for A and B
        got = [paired.aggregate(totals, picks) for picks in ((0, 0), (0, 1), (1, 0), (1, 1))]
        self.assertEqual(got, [1 / 4, 1 / 12, 1 / 12, -1 / 4])


class Interval(unittest.TestCase):
    def test_ac3_identical_predictions(self):
        rows = [(i, day, y, base, base) for i, day, y, base, _ in VARIED]
        result = paired.summarize(rows)
        self.assertEqual(result["ci95"], [0.0, 0.0])
        self.assertEqual(result["improvement"], 0.0)
        self.assertEqual(result["equal_day_improvement"], 0.0)
        self.assertEqual((result["days"], result["draws"]), (5, 2000))

    def test_ac3_interpolation_on_two_draws(self):
        self.assertEqual(paired.quantile([0.0, 1.0], 0.025), 0.025)
        self.assertEqual(paired.quantile([0.0, 1.0], 0.975), 0.975)
        self.assertEqual(paired.quantile([0.0, 1.0], 0.0), 0.0)
        self.assertEqual(paired.quantile([0.0, 1.0], 1.0), 1.0)

    def test_ac4_seeded_draws_match_slow_expansion(self):
        for draws, seed in ((2, 0), (7, 1), (41, -3), (2000, 4003)):
            with self.subTest(draws=draws, seed=seed):
                result = paired.summarize(VARIED, draws=draws, seed=seed)
                self.assertEqual((result["draws"], result["seed"]), (draws, seed))
                for got, want in zip(result["ci95"], slow_interval(VARIED, draws, seed),
                                     strict=True):
                    self.assertAlmostEqual(got, want, places=12)

    def test_ac4_defaults(self):
        self.assertEqual(paired.summarize(VARIED),
                         paired.summarize(VARIED, draws=2000, seed=4003))

    def test_ac4_order_and_global_rng_do_not_matter(self):
        shuffled = random.Random(5).sample(VARIED, len(VARIED))
        for draws in (7, 2000):
            first = paired.summarize(VARIED, draws=draws)
            random.seed(123)
            random.random()
            self.assertEqual(paired.summarize(VARIED[::-1], draws=draws), first)
            self.assertEqual(paired.summarize(shuffled, draws=draws), first)

    def test_ac4_global_rng_state_is_preserved(self):
        random.seed(99)
        state = random.getstate()
        paired.summarize(VARIED)
        self.assertEqual(random.getstate(), state)

    def test_swapping_methods_mirrors_every_estimate(self):
        one, other = paired.summarize(VARIED), paired.summarize(swap(VARIED))
        self.assertEqual(other["brier_base"], one["brier_fast"])
        self.assertEqual(other["improvement"], -one["improvement"])
        self.assertEqual(other["equal_day_improvement"], -one["equal_day_improvement"])
        self.assertAlmostEqual(other["ci95"][0], -one["ci95"][1], places=12)
        self.assertAlmostEqual(other["ci95"][1], -one["ci95"][0], places=12)

    def test_output_is_plain_json(self):
        result = paired.summarize(VARIED)
        self.assertEqual(json.loads(json.dumps(result, allow_nan=False)), result)
        self.assertEqual(set(result), {
            "markets", "days", "brier_base", "brier_fast", "improvement",
            "equal_day_improvement", "ci95", "draws", "seed"})


class Rejections(unittest.TestCase):
    GOOD = ("m1", A, 1, 0.5, 0.6)

    def rejected(self, rows, **options):
        with self.assertRaises(ValueError):
            paired.summarize(rows, **options)

    def replaced(self, position, values):
        for value in values:
            row = list(self.GOOD)
            row[position] = value
            with self.subTest(position=position, value=value):
                # A valid second row: the bad one must not just be dropped.
                self.rejected([("m0", B, 0, 0.5, 0.5), tuple(row)])

    def test_ac5_empty_and_shapeless_input(self):
        for rows in ([], (), iter([]), None, 7, [None], [7], ["m1abc"], [()],
                     [self.GOOD[:4]], [self.GOOD + (0.5,)], [dict.fromkeys(range(5))]):
            with self.subTest(rows=rows):
                self.rejected(rows)

    def test_ac5_identifiers(self):
        self.replaced(0, ["", None, 1, b"m1"])
        self.rejected([self.GOOD, self.GOOD])
        self.rejected([self.GOOD, ("m1", B, 1, 0.5, 0.6)])  # repeated across days

    def test_ac5_dates(self):
        self.replaced(1, ["", None, 20260105, "2026-1-5", "20260105", "2026-02-30",
                          "2026-13-01", "2026-W02-1", "2026-01-05T00:00", "2026-01-05 ",
                          "2026-01-05\n", "0000-01-01", "\u0662026-01-05"])

    def test_ac5_labels(self):
        self.replaced(2, [None, True, False, 2, -1, 1.0, 0.0, "1"])

    def test_ac5_probabilities(self):
        bad = [None, True, False, math.nan, math.inf, -math.inf, -1e-12, 1 + 1e-12,
               -1, 2, 10 ** 400, "0.5"]
        self.replaced(3, bad)
        self.replaced(4, bad)

    def test_ac5_options(self):
        one_day = [self.GOOD]
        two_days = [self.GOOD, ("m2", B, 0, 0.5, 0.5)]
        for rows in (one_day, two_days):  # one day still validates its options
            for draws in (1, 0, -5, 2.0, True, None, "2000"):
                with self.subTest(draws=draws):
                    self.rejected(rows, draws=draws)
            for seed in (1.5, True, None, "4003"):
                with self.subTest(seed=seed):
                    self.rejected(rows, seed=seed)

    def test_ac5_endpoints_are_accepted_unclipped(self):
        # All four endpoint combinations, as ints and floats: squared errors are 0 or 1.
        result = paired.summarize([("m1", A, 0, 0, 1), ("m2", A, 1, 0.0, 1.0),
                                   ("m3", A, 0, 1, 0), ("m4", A, 1, 1.0, 0.0)])
        self.assertEqual((result["brier_base"], result["brier_fast"]), (0.5, 0.5))
        self.assertEqual(result["improvement"], 0.0)


if __name__ == "__main__":
    unittest.main()

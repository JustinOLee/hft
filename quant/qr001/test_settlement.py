"""Synthetic inputs only. Run at repository root with python3 -B -m unittest quant.qr001.test_settlement."""

import unittest
from decimal import Decimal, ROUND_HALF_EVEN, ROUND_HALF_UP
from fractions import Fraction
from statistics import mean

from quant.qr001.settlement import Tick, projection, rounded_cents


def rows(prices):
    return [Tick(i*1000, i*1000 + 50, p) for i, p in enumerate(prices)]


def estimate(data, n=60, at=60100, shifted=False):
    return projection(data, close_ms=60000, observed=n, as_of_ms=at, include_close=shifted)


class SettlementTests(unittest.TestCase):
    def test_every_prefix(self):
        for slope in (-1, 0, 1):
            data = rows([10000 + i*slope for i in range(60)])
            for n in range(1, 61):
                # A unit step at sample k contributes to all 60-k later slots,
                # including k. Sum these weights as an arithmetic progression.
                expected = 10000 + slope * Fraction((n-1)*(120-n), 120)
                at = (n-1)*1000 + 50
                self.assertEqual(estimate(data, n, at), expected)
                changed = data[:n] + [Tick(t.source_ms, t.receipt_ms, 99999) for t in data[n:]]
                self.assertEqual(estimate(changed, n, at), expected)

    def test_explicit_paths_on_both_grids(self):
        prices = [10000 + i*i % 67 for i in range(61)]
        data = rows(prices)
        for offset in (0, 1):
            for n in range(1, 61):
                prefix = prices[offset:offset+n]
                path = prefix + [prefix[-1]]*(60-n)
                at = (offset+n-1)*1000 + 50
                actual = estimate(reversed(data), n, at, shifted=bool(offset))
                self.assertEqual(actual, mean(map(Fraction, path)))

    def test_first_shock_and_strike_flip(self):
        data = rows([16000] + [10000]*60)
        self.assertEqual(estimate(data, 1, 50), 16000)
        for i in range(1, 59):
            at = i*1000 + 50
            trailing = estimate(data, i+1, at)
            running = estimate(data, i, at, shifted=True)
            self.assertEqual((trailing, running), (10100, 10000))
            self.assertTrue(trailing >= 10050 > running)

    def test_boundary_shocks(self):
        for slot, expected in [(0, (10100, 10000)), (59, (10100, 10100)), (60, (10000, 10100))]:
            prices = [10000]*61
            prices[slot] += 6000
            data = rows(prices)
            self.assertEqual((estimate(data), estimate(data, shifted=True)), expected)
        with self.assertRaises(ValueError):
            estimate(rows([10000]*60), shifted=True)

    def test_subsecond_and_outside_ticks(self):
        data = rows([10000]*60) + [Tick(200, 220, 50000), Tick(-1000, -900, 50000)]
        self.assertEqual(estimate(data), 10000)

    def test_gaps_duplicates_and_invalid_prices(self):
        data = rows([10000]*60)
        for i in range(60):
            for sample in (data[:i]+data[i+1:], data+[data[i]]):
                with self.assertRaises(ValueError):
                    estimate(sample)
        for bad in (0, -1, True, 10000.0, None):
            with self.assertRaises(ValueError):
                estimate(rows([bad]+[10000]*59))

    def test_availability_uses_receipt(self):
        data = [Tick(0, 50, 10000), Tick(1000, 2300, 16000)]
        self.assertEqual(estimate(data, 1, 2200), 10000)
        with self.assertRaises(ValueError):
            estimate(data, 2, 2200)
        self.assertEqual(estimate(data, 2, 2300), 15900)
        with self.assertRaises(ValueError):
            estimate(data, 1, 2300)
        with self.assertRaises(ValueError):
            estimate([Tick(0, -1, 10000)], 1)

    def test_invalid_prefix(self):
        for n in (0, 61, 2.5, True):
            with self.assertRaises(ValueError):
                estimate([], n)

    def test_rounding_against_decimal(self):
        for extra in range(120):
            mean = estimate(rows([10000]*59 + [10000+extra]))
            oracle = Decimal(600000 + extra) / 60
            for policy, mode in [('half_up', ROUND_HALF_UP), ('half_even', ROUND_HALF_EVEN)]:
                self.assertEqual(rounded_cents(mean, policy=policy), oracle.quantize(Decimal(1), rounding=mode))

    def test_tie_and_comparison_order(self):
        strike = 10000
        below = estimate(rows([10000]*59 + [9994]))
        self.assertLess(below, strike)
        self.assertEqual(rounded_cents(below, policy="half_up"), strike)
        half = estimate(rows([10000]*59 + [10030]))
        self.assertEqual(rounded_cents(half, policy="half_even"), 10000)
        self.assertEqual(rounded_cents(half, policy="half_up"), 10001)

    def test_opening_strike_sensitivity(self):
        opening = estimate(rows([10000]*59 + [10030]))
        closing = estimate(rows([10000]*60))
        self.assertTrue(closing >= rounded_cents(opening, policy="half_even"))
        self.assertFalse(closing >= rounded_cents(opening, policy="half_up"))

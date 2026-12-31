"""Synthetic inputs only. Run at repository root with python3 -B -m unittest quant.qr002.test_inputs."""

import math
import unittest
from enum import IntEnum

from quant.qr002.inputs import build

DAY = 86_400_000
CLOSE = 20_000 * DAY + 3_600_000
D = CLOSE - 30_000
FIRST = D - 900_000


def path(prices, first=FIRST):
    """One tick per second, received at the instant it was calculated."""
    return [(first + i * 1000, first + i * 1000, p) for i, p in enumerate(prices)]


def flat():
    return path([10000] * 901)


def at(calculation_ms):
    """Position of a whole second in the 901-tick fixtures."""
    return (calculation_ms - FIRST) // 1000


def replace(ticks, calculation_ms, *new):
    i = at(calculation_ms)
    return ticks[:i] + list(new) + ticks[i + 1:]


def run(ticks, clock="receipt", close_ms=CLOSE):
    return build(ticks, close_ms=close_ms, clock=clock)


class InputTests(unittest.TestCase):
    def status(self, ticks, clock, expected, close_ms=CLOSE):
        result = run(ticks, clock, close_ms)
        self.assertEqual(result["status"], expected)
        self.assertEqual(result["clock"], clock)
        if expected != "ok":
            self.assertEqual(result, {"status": expected, "clock": clock})
        return result

    # AC1
    def test_linear_path(self):
        ticks = path(range(10000, 10901))
        for clock in ("source", "receipt"):
            result = run(ticks, clock)
            self.assertEqual(result, {
                "status": "ok", "clock": clock,
                "prefix_cents": tuple(range(10870, 10901)),
                "sigma_900": 1.0, "sigma_60": 1.0})
            self.assertEqual(sum(result["prefix_cents"]), 337435)
            self.assertEqual(run(ticks[::-1], clock), result)

    def test_input_is_neither_sorted_nor_changed_and_may_be_a_generator(self):
        ticks = path(range(10000, 10901))[::-1]
        before = list(ticks)
        expected = run(ticks)
        self.assertEqual(ticks, before)
        self.assertEqual(run(t for t in ticks), expected)

    # AC2
    def test_flat_and_final_rise(self):
        result = run(flat())
        self.assertEqual((result["sigma_900"], result["sigma_60"]), (0.0, 0.0))
        result = run(replace(flat(), D, (D, D, 10030)))
        self.assertEqual(result["sigma_900"], 1.0)
        self.assertEqual(result["sigma_60"], math.sqrt(15))
        self.assertEqual(result["prefix_cents"], (10000,) * 30 + (10030,))

    def test_shock_positions(self):
        base = run(flat())
        early = D - 30_000  # T-60, the first prefix element
        result = run(replace(flat(), early, (early, early, 10030)))
        self.assertEqual(result["prefix_cents"], (10030,) + (10000,) * 30)
        for late in (D + 1000, D + 200):  # T-29 and just after the cutoff
            for clock in ("source", "receipt"):
                self.assertEqual(run(flat() + [(late, late, 99999)], clock),
                                 dict(base, clock=clock))

    def test_window_edges_of_both_sigmas(self):
        # A level shift is one nonzero change, ending at the first shifted second.
        def shifted(second):
            return run(path([10000 if FIRST + i * 1000 < second else 10060
                             for i in range(901)]))
        inside = shifted(D - 59_000)  # oldest of the last 60 changes
        self.assertEqual(inside["sigma_60"], math.sqrt(60))
        outside = shifted(D - 60_000)
        self.assertEqual((outside["sigma_60"], outside["sigma_900"]), (0.0, 2.0))
        oldest = shifted(FIRST + 1000)
        self.assertEqual((oldest["sigma_60"], oldest["sigma_900"]), (0.0, 2.0))

    def test_differences_stay_exact_for_large_prices(self):
        big = 10**20  # float spacing here is far wider than one cent
        result = run(path(range(big, big + 901)))
        self.assertEqual((result["sigma_900"], result["sigma_60"]), (1.0, 1.0))

    # AC3
    def test_receipt_boundary_at_cutoff(self):
        for receipt, expected in [(D - 1, "clock_order"), (D, "ok"),
                                  (D + 1, "late"), (None, "unknown_receipt")]:
            ticks = replace(flat(), D, (D, receipt, 10000))
            self.status(ticks, "receipt", expected)
            self.status(ticks, "source", "ok")

    def test_early_receipt_on_warm_up_and_beside_visible_duplicate(self):
        early = (FIRST, FIRST - 1, 10000)
        self.status(replace(flat(), FIRST, early), "receipt", "clock_order")
        self.status(replace(flat(), FIRST, early), "source", "ok")
        for pair in ([flat()[-1], (D, D - 1, 10000)], [(D, D - 1, 10000), flat()[-1]]):
            ticks = replace(flat(), D, *pair)
            self.status(ticks, "receipt", "clock_order")
            self.status(ticks, "source", "duplicate")

    def test_early_receipt_off_the_grid_has_no_effect(self):
        for calculation in (FIRST - 1000, FIRST - 200, D - 800, D + 200, D + 1000):
            self.status(flat() + [(calculation, calculation - 1, 10000)], "receipt", "ok")

    def test_late_duplicate(self):
        ticks = flat() + [(D, D + 1, 20000)]
        self.assertEqual(run(ticks), run(flat()))
        self.status(ticks, "source", "duplicate")

    def test_delayed_receipt_up_to_cutoff_is_visible(self):
        self.status(replace(flat(), FIRST, (FIRST, D, 10000)), "receipt", "ok")

    # AC4
    def test_missing_is_never_repaired(self):
        for second in (FIRST, D - 30_000, D):
            gap = replace(flat(), second)
            for clock in ("source", "receipt"):
                self.status(gap, clock, "missing")
                for near in (second - 200, second + 200):
                    self.status(gap + [(near, near, 10000)], clock, "missing")

    def test_duplicate_even_if_equal(self):
        for clock in ("source", "receipt"):
            self.status(flat() + [(D, D, 10000)], clock, "duplicate")

    def test_invalid_price(self):
        for bad in (0, -1, True, 10000.0, "10000", None):
            for second in (FIRST, D - 30_000, D):
                ticks = replace(flat(), second, (second, second, bad))
                for clock in ("source", "receipt"):
                    self.status(ticks, clock, "invalid_price")

    def test_invisible_ticks(self):
        both = replace(flat(), D, (D, D + 1, 10000), (D, None, 10000))
        for ticks in (both, both[::-1]):
            self.status(ticks, "receipt", "unknown_receipt")
        # Neither an unknown nor a late copy disturbs a visible price,
        # and an invisible price is never judged.
        self.status(flat() + [(D, None, 0), (D, D + 1, -5)], "receipt", "ok")
        self.status(replace(flat(), D, (D, D + 1, 0)), "receipt", "late")
        self.status(replace(flat(), D, (D, None, 0)), "receipt", "unknown_receipt")

    def test_duplicate_is_decided_before_price(self):
        for ticks in (flat() + [(D, D, 0)], [(D, D, 0)] + flat()):
            self.status(ticks, "receipt", "duplicate")
            self.status(ticks, "source", "duplicate")

    def test_oldest_second_decides(self):
        older, newer = FIRST + 1000, D
        faults = {
            "missing": lambda s: [],
            "clock_order": lambda s: [(s, s - 1, 10000)],
            "unknown_receipt": lambda s: [(s, None, 10000)],
            "late": lambda s: [(s, D + 1, 10000)],
            "duplicate": lambda s: [(s, s, 10000)] * 2,
            "invalid_price": lambda s: [(s, s, 0)],
        }
        for first, make_first in faults.items():
            for second, make_second in faults.items():
                ticks = replace(replace(flat(), newer, *make_second(newer)),
                                older, *make_first(older))
                with self.subTest(older=first, newer=second):
                    self.status(ticks, "receipt", first)
                    self.status(ticks[::-1], "receipt", first)

    def test_rejects_bad_clock_and_close(self):
        for clock in ("Source", "arrival", "", None, 1):
            with self.assertRaises(ValueError):
                run(flat(), clock)
        for close in (CLOSE + 1, CLOSE + 500, float(CLOSE), str(CLOSE), None, True):
            with self.assertRaises(ValueError):
                run([], close_ms=close)

    def test_rejects_bad_timestamps_anywhere_in_the_input(self):
        class Ms(IntEnum):
            D = D
        bad = [(x, D, 10000) for x in (None, True, float(D), str(D), Ms.D)]
        bad += [(D, x, 10000) for x in (True, float(D), str(D), Ms.D)]
        bad += [(D + DAY, "soon", 10000), (FIRST - DAY, 1.5, 10000)]
        for tick in bad:
            for clock in ("source", "receipt"):
                # Also when an older second would already exclude the forecast.
                for ticks in (flat() + [tick], [tick] + flat()[1:]):
                    with self.subTest(tick=tick, clock=clock), self.assertRaises(ValueError):
                        run(ticks, clock)

    def test_source_mode_ignores_receipts(self):
        for receipt in (None, 0, D + DAY):
            ticks = [(c, receipt, p) for c, _, p in path(range(10000, 10901))]
            self.status(ticks, "source", "ok")

    # AC5
    def test_future_ticks_do_not_change_the_prefix(self):
        prices = range(10000, 10901)
        future = [(D + k, D + k, p) for k, p in
                  [(200, 1), (1000, 99999), (2000, 0), (30_000, -1), (31_000, None)]]
        for clock in ("source", "receipt"):
            visible = run(path(prices), clock)
            self.assertEqual(run(path(prices) + future, clock), visible)
            self.assertEqual(run(future + path(prices), clock), visible)
        late = [(c, D + 1, p + 7) for c, _, p in path(prices)]
        self.assertEqual(run(late + path(prices)), run(path(prices)))
        # An excluded prefix keeps its status when late copies arrive.
        for ticks, expected in [(replace(flat(), D), "late"),
                                (replace(flat(), D, (D, D, 0)), "invalid_price")]:
            self.status(ticks + [(D, D + 5, 10000)], "receipt", expected)

    def test_utc_midnight_crossing(self):
        close = 20_000 * DAY + 300_000
        first = close - 930_000
        self.assertLess(first, 20_000 * DAY)
        self.assertGreater(close - 30_000, 20_000 * DAY)
        result = run(path(range(10000, 10901), first), close_ms=close)
        self.assertEqual(result["status"], "ok")
        self.assertEqual(result["prefix_cents"], tuple(range(10870, 10901)))
        self.assertEqual((result["sigma_900"], result["sigma_60"]), (1.0, 1.0))

    def test_invalid_prices_outside_the_window_are_ignored(self):
        outside = [(c, c, bad) for c in (FIRST - 1000, FIRST - 1, FIRST + 200, D + 1, D + 1000)
                   for bad in (0, -1, None, 1.5)]
        for clock in ("source", "receipt"):
            self.assertEqual(run(flat() + outside, clock), run(flat(), clock))


if __name__ == "__main__":
    unittest.main()

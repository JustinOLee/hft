"""Synthetic, offline tests for the QR-001b replication. No real market data.

Expected values are worked by hand in the comments, not taken from the code.
"""

import contextlib
import gzip
import hashlib
import io
import json
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path

from quant.qr001 import replicate as r

HOUR = int(datetime(2026, 1, 5, 10, tzinfo=timezone.utc).timestamp())
SCHEDULE = [{"close": HOUR + m * 60, "day": "2026-01-05", "half": "train"} for m in (30, 45, 60)]
NAME = r.index_name(HOUR)


def index_rows(hour=HOUR, changes=None):
    """A flat USD 100.00 hour. `changes` maps second-of-hour to a price string."""
    changes = changes or {}
    rows = []
    for i in range(18000):
        t = hour * 1000 + i * 200
        value = changes.get(i // 5, "100.00") if i % 5 == 0 else "1.00"  # subseconds must be ignored
        rows.append([t, value])
    return rows


def pack(rows):
    text = "time_ms,value\n" + "".join(f"{t},{v}\n" for t, v in rows)
    return gzip.compress(text.encode(), mtime=0)


def market(close, **over):
    m = {"ticker": f"KXBTC15M-SYN-{close}", "open": close - 900, "close": close, "strike": "100",
         "expiration_value": "100.00", "result": "yes", "status": "finalized"}
    m.update(over)
    return m


def markets():
    return [market(s["close"]) for s in SCHEDULE]


class History:
    """A synthetic history directory with matching fingerprints."""

    def __init__(self, test, rows=None, market_list=None):
        tmp = tempfile.TemporaryDirectory()
        test.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name)
        (self.path / "index").mkdir()
        data = pack(index_rows() if rows is None else rows)
        (self.path / NAME).write_bytes(data)
        contents = {
            "manifest.json": {"files": {NAME: {"sha256": hashlib.sha256(data).hexdigest()}}},
            "markets.json": markets() if market_list is None else market_list,
            "sample.json": SCHEDULE,
        }
        self.pins = {}
        for name, value in contents.items():
            raw = json.dumps(value).encode()
            (self.path / name).write_bytes(raw)
            self.pins[name] = hashlib.sha256(raw).hexdigest()

    def run(self):
        return r.run(self.path, pins=self.pins, schedule=SCHEDULE)


def drop(rows, second):
    return [row for row in rows if row[0] != (HOUR + second) * 1000]


# Second-of-hour of the first close (10:30:00) and of its trailing window.
T = 1800


class Schedule(unittest.TestCase):
    def test_full_sample_shape(self):
        s = r.build_schedule()
        closes = [x["close"] for x in s]
        self.assertEqual((len(s), len(set(closes)), len({r.hour_of(c) for c in closes})), (432, 432, 144))
        self.assertEqual({c % 3600 // 60 for c in closes}, {30, 45, 0})  # never :15
        self.assertEqual(s, r.build_schedule())

    def test_midnight_close_belongs_to_the_previous_hour(self):
        self.assertEqual(r.hour_of(HOUR + 3600), HOUR)


class Arithmetic(unittest.TestCase):
    def test_cents_is_exact_and_strict(self):
        self.assertEqual([r.cents(x) for x in ("100", "100.5", "100.05")], [10000, 10050, 10005])
        for bad in ("100.005", "0", "0.00", "-1", "nan", "1e3", "", " 1", "+1", None, 100):
            self.assertIsNone(r.cents(bad), bad)

    def test_half_cent_policies(self):
        # 30 x 100.00 + 30 x 100.01: mean USD 100.005 exactly.
        total = 30 * 10000 + 30 * 10001
        self.assertEqual((r.half_up(total), r.half_even(total)), (10001, 10000))
        # Mean 100.015: the lower cent is odd, so both go up.
        total = 30 * 10001 + 30 * 10002
        self.assertEqual((r.half_up(total), r.half_even(total)), (10002, 10002))
        # Not a half: 59 x 100.00 + 1 x 100.29 is 100.0048.
        total = 59 * 10000 + 10029
        self.assertEqual((r.half_up(total), r.half_even(total)), (10000, 10000))

    def test_unrounded_and_rounded_comparison_differ_below_the_strike(self):
        # Mean 99.999 (rounded to 100.00) against USD 100.00.
        total = 59 * 10000 + 9994
        self.assertEqual(r.half_up(total), 10000)
        self.assertEqual((r.yes_if_raw(total, 10000), r.yes_if_rounded(total, 10000)), ("no", "yes"))

    def test_exact_tie_pays_yes(self):
        self.assertEqual((r.yes_if_raw(600000, 10000), r.yes_if_rounded(600000, 10000)), ("yes", "yes"))


class Windows(unittest.TestCase):
    def test_grids_differ_by_one_second_at_each_end(self):
        # T-60 is 160.00, T is 220.00, else 100.00. Trailing mean 101, shifted 102.
        h = History(self, rows=index_rows(changes={T - 60: "160.00", T: "220.00"}),
                    market_list=[market(HOUR + T, expiration_value="101.00")] + markets()[1:])
        out = h.run()
        self.assertEqual(out["grids"]["trailing"]["expiration_value"]["match"], 3)
        # Shifted: 102 at 10:30 (wrong), 10:45 right, 11:00 has no next-hour print.
        shifted = out["grids"]["shifted"]["expiration_value"]
        self.assertEqual((shifted["match"], shifted["mismatch"], shifted["unavailable"]), (1, 1, 1))
        self.assertEqual(out["paired_grids"]["expiration_value"]["trailing_only"], 1)

    def test_top_of_hour_shifted_window_needs_the_next_hour(self):
        out = History(self).run()
        for grid, comparable, unavailable in (("trailing", 3, 0), ("shifted", 2, 1)):
            table = out["grids"][grid]["expiration_value"]
            self.assertEqual((table["comparable"], table["match"], table["unavailable"]),
                             (comparable, comparable, unavailable))
        self.assertEqual(out["grids"]["shifted"]["outcome"]["comparable"], 2)


class Damage(unittest.TestCase):
    def first_close(self, rows):
        """How the first close (10:30) alone is classified on each grid."""
        h = History(self, rows=rows, market_list=[market(HOUR + T)])
        out = h.run()
        return out, {g: out["grids"][g]["expiration_value"] for g in r.GRIDS}

    def assert_state(self, table, state):
        self.assertEqual((table[state], table["comparable"], table["match"]), (1, 0, 0))

    def test_changed_byte_in_any_input_blocks_scoring(self):
        for name in ("manifest.json", "markets.json", "sample.json", NAME):
            with self.subTest(name=name):
                h = History(self)
                data = bytearray((h.path / name).read_bytes())
                data[len(data) // 2] ^= 1
                (h.path / name).write_bytes(bytes(data))
                with self.assertRaises(r.IntegrityError):
                    h.run()

    def test_missing_input_blocks_scoring(self):
        h = History(self)
        (h.path / NAME).unlink()
        with self.assertRaises(r.IntegrityError):
            h.run()

    def test_command_line_scores_nothing_when_fingerprints_differ(self):
        h = History(self)  # synthetic files never carry the pinned real hashes
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = r.main(["--history", str(h.path)])
        self.assertEqual((code, out.getvalue()), (2, ""))
        self.assertIn("nothing scored", err.getvalue())

    def test_duplicate_timestamp(self):
        rows = index_rows()
        i = (T - 30) * 5
        rows.insert(i, list(rows[i]))  # even an identical repeat is not trusted
        out, tables = self.first_close(rows)
        self.assertEqual(out["coverage"]["index_defects"], {"duplicate_time": 1})
        for grid in r.GRIDS:
            self.assert_state(tables[grid], "invalid")

    def test_dropped_required_second(self):
        out, tables = self.first_close(drop(index_rows(), T - 30))
        self.assertEqual(out["coverage"]["index_defects"], {"missing_slot": 1})
        for grid in r.GRIDS:
            self.assert_state(tables[grid], "unavailable")
        self.assertEqual(tables["trailing"]["mismatch"], 0)

    def test_missing_t_alone_leaves_trailing_usable(self):
        out, tables = self.first_close(drop(index_rows(), T))
        self.assertEqual(tables["trailing"]["match"], 1)
        self.assert_state(tables["shifted"], "unavailable")
        self.assertEqual(out["coverage"]["index_hours_with_defects"], 1)

    def test_missing_first_trailing_second_leaves_shifted_usable(self):
        _, tables = self.first_close(drop(index_rows(), T - 60))
        self.assert_state(tables["trailing"], "unavailable")
        self.assertEqual(tables["shifted"]["match"], 1)

    def test_invalid_price(self):
        for bad in ("", "nan", "-5.00", "0.00", "100.001"):
            with self.subTest(price=bad):
                out, tables = self.first_close(index_rows(changes={T - 30: bad}))
                self.assertEqual(out["coverage"]["index_defects"], {"invalid_price": 1})
                for grid in r.GRIDS:
                    self.assert_state(tables[grid], "invalid")

    def test_unparseable_hour_yields_no_prices(self):
        rows = index_rows()
        rows[0] = ["x", "100.00"]
        out, tables = self.first_close(rows)
        self.assertEqual(out["coverage"]["index_defects"], {"unparseable_file": 1})
        for grid in r.GRIDS:
            self.assert_state(tables[grid], "unavailable")

    def test_whole_hour_rejection_is_reported_beside_the_per_second_rule(self):
        clean = History(self).run()["coverage"]["whole_hour_rejection"]
        self.assertEqual(clean, {"hours_with_spacing_defect": 0,
                                 "markets_losing_a_window": {"shifted": 0, "trailing": 0}})
        # Dropping one unneeded subsecond costs nothing per second, everything per hour.
        rows = index_rows()
        del rows[1]
        out = History(self, rows=rows).run()
        self.assertEqual(out["grids"]["trailing"]["expiration_value"]["match"], 3)
        self.assertEqual(out["coverage"]["whole_hour_rejection"],
                         {"hours_with_spacing_defect": 1,
                          "markets_losing_a_window": {"shifted": 3, "trailing": 3}})

    def test_duplicate_market_is_not_scored(self):
        again = markets() + [market(HOUR + T)]
        reused = markets()
        reused[1]["ticker"] = reused[0]["ticker"]
        for market_list, excluded in ((again, 1), (reused, 2)):
            out = History(self, market_list=market_list).run()
            self.assertEqual(out["coverage"]["markets_excluded"], {"duplicate_market": excluded})
            self.assertEqual(out["grids"]["trailing"]["expiration_value"]["comparable"], 3 - excluded)

    def test_absent_and_unreviewable_markets_are_not_losses(self):
        listed = [market(HOUR + T, expiration_value=None, result=""),
                  market(HOUR + T + 900, status="determined")]
        out = History(self, market_list=listed).run()
        self.assertEqual(out["coverage"]["markets_absent"], 1)
        self.assertEqual(out["coverage"]["markets_excluded"], {"unreviewable_not_finalized": 1})
        for metric in ("expiration_value", "outcome"):
            table = out["grids"]["trailing"][metric]
            self.assertEqual((table["unreviewable"], table["mismatch"], table["comparable"]), (1, 0, 0))


class Reporting(unittest.TestCase):
    def test_sensitivity_counts(self):
        # First close: T-30..T-1 at 100.01, so mean 100.005 (half-up 100.01, half-even 100.00).
        half = {s: "100.01" for s in range(T - 30, T)}
        # Second close: one second at 99.94, so mean 99.999 against strike 100.
        half[T + 900 - 30] = "99.94"
        listed = [market(HOUR + T, expiration_value="100.01"), market(HOUR + T + 900)]
        out = History(self, rows=index_rows(changes=half), market_list=listed).run()
        closing = out["sensitivity"]["trailing"]["closing_mean"]
        self.assertEqual((closing["exact_half_cent"], closing["half_up_and_half_even_differ"],
                          closing["published_is_half_up_only"], closing["published_is_half_even_only"]),
                         (1, 1, 1, 0))
        order = out["sensitivity"]["trailing"]["comparison_order"]
        self.assertEqual((order["unrounded_and_rounded_outcomes_differ"], order["published_follows_rounded"],
                          order["published_follows_unrounded"]), (1, 1, 0))

    def test_two_runs_print_identical_json(self):
        h = History(self)
        first, second = (json.dumps(h.run(), sort_keys=True) for _ in range(2))
        self.assertEqual(first, second)
        self.assertNotIn("KXBTC15M-SYN", first)  # aggregates only

    def test_schedule_is_compared_with_sample_json(self):
        self.assertTrue(History(self).run()["coverage"]["rebuilt_schedule_equals_sample_json"])


if __name__ == "__main__":
    unittest.main()

"""Synthetic, offline tests for the QR-004c Stage B runner. No real market data."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from quant.qr001 import replicate
from quant.qr001.test_replicate import (HOUR, NAME, SCHEDULE, History, drop, index_rows,
                                        markets)
from quant.qr004 import run_volscore, volscore

# The three closes are at seconds 1800, 2700 and 3600 of one hour.
FIRST = 1800


def load(history):
    return run_volscore.load_markets(history.path, history.pins, SCHEDULE)


def statuses(history):
    rows, _ = load(history)
    return (volscore.evaluate(rows)["status"], run_volscore.count_eligible(rows)["status"])


class Runner(unittest.TestCase):
    def test_every_close_is_scored_from_whole_second_calculation_ticks(self):
        rows, coverage = load(History(self, rows=index_rows(changes={FIRST - 930: "101.23"})))
        self.assertEqual([r[0] for r in rows], [m["ticker"] for m in markets()])
        _, day, close_ms, ticks = rows[0]
        self.assertEqual((day, close_ms), ("2026-01-05", (HOUR + FIRST) * 1000))
        self.assertEqual(len(ticks), 930)  # T-930 s .. T-1 s
        self.assertEqual(ticks[0], (close_ms - 930_000, None, 10123))
        self.assertEqual(ticks[-1], (close_ms - 1000, None, 10000))  # not the 1.00 sub-seconds
        self.assertEqual(coverage["history_starts_before_sampled_hour"], 0)
        result = volscore.evaluate(rows)
        self.assertEqual(result["status"], {"scored": 3})
        self.assertEqual(run_volscore.count_eligible(rows)["status"], {"eligible": 3})

    def test_absent_market_is_none(self):
        history = History(self, market_list=markets()[1:])
        rows, coverage = load(history)
        self.assertIsNone(rows[0][3])
        self.assertEqual(coverage["markets_absent"], 1)
        self.assertEqual(statuses(history), ({"absent": 1, "scored": 2},
                                             {"absent": 1, "eligible": 2}))

    def test_gaps_and_suspect_seconds_stay_missing(self):
        second = (HOUR + FIRST - 100) * 1000
        base = index_rows()
        at = next(i for i, row in enumerate(base) if row[0] == second)
        cases = {
            "dropped": drop(base, FIRST - 100),
            "invalid": base[:at] + [[second, "n/a"]] + base[at + 1:],
            "duplicated": base[:at + 1] + [[second, "100.00"]] + base[at + 1:],
        }
        for label, rows in cases.items():
            with self.subTest(label):
                self.assertEqual(statuses(History(self, rows=rows)),
                                 ({"missing": 1, "scored": 2}, {"eligible": 2, "missing": 1}))

    def test_missing_later_second_is_an_outcome_exclusion(self):
        history = History(self, rows=drop(index_rows(), 3595))  # only the last close needs it
        self.assertEqual(statuses(history), ({"outcome_missing": 1, "scored": 2},
                                             {"eligible": 2, "outcome_missing": 1}))

    def test_count_computes_no_score(self):
        rows, _ = load(History(self))
        with mock.patch.object(volscore, "compare", side_effect=AssertionError("scored")):
            count = run_volscore.count_eligible(rows)
        self.assertEqual((count["eligible_markets"], count["eligible_days"],
                          count["meets_minimums"]), (3, 1, False))

    def main(self, history, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = run_volscore.main(["--history", str(history.path), *args],
                                     pins=history.pins, schedule=SCHEDULE)
        return code, out.getvalue()

    def test_changed_input_scores_nothing(self):
        history = History(self)
        with open(history.path / NAME, "ab") as f:
            f.write(b"x")
        with mock.patch.object(volscore, "evaluate", side_effect=AssertionError("scored")):
            self.assertEqual(self.main(history, "--count-only"), (2, ""))
        self.assertRaises(replicate.IntegrityError, load, history)

    def test_output_is_saved_once(self):
        history = History(self)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "result.json"
            code, printed = self.main(history, "--out", str(path))
            self.assertEqual((code, path.read_text()), (0, printed))
            self.assertEqual(json.loads(printed)["result"]["clock"], "source")
            with mock.patch.object(volscore, "evaluate", side_effect=AssertionError("scored")):
                self.assertRaises(FileExistsError, self.main, history, "--out", str(path))


if __name__ == "__main__":
    unittest.main()

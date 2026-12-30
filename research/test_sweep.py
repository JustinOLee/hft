"""Offline tests for sweep.py. The backtest binary is faked: nothing is run.

    python3 -B -m unittest discover -s research -p 'test_*.py'
"""

import contextlib
import io
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import sweep

# The table as `hft lab backtest` prints it (sim.rs, `Report::header` and `row`).
HEADER = "config                     pnl $  fills  fees $  windows  traded   brier  market forecasts"
TAIL = ("  excluded(missing_spot=0,stale_spot=0,missing_book=0) ignored_deltas=0 dropped_orders=0"
        " missing_reference=0 crossed_books=0 official={} estimated={} conflicting=0 unknown=0"
        " unmatched=0 est_pnl={} open_cost={}")


def row(name, pnl, fills, traded, brier, market, est, open_cost="0.00"):
    return (f"{name:<22} {pnl:>9} {fills:>6} {0.10:>7.2f} {2:>8} {traded:>7} {brier:>7} {market:>7} {4:>9}"
            + TAIL.format(traded, 2 - traded, est, open_cost))


class SweepTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.session = tmp.name
        start = {"ts": 1000 * 1_000_000_000, "data": {"minutes": 60}}
        pathlib.Path(self.session, "session.log").write_text(json.dumps(start) + "\n")
        # Keep the generated configs inside the folder that gets removed.
        patch = mock.patch.object(tempfile, "tempdir", tmp.name)
        patch.start()
        self.addCleanup(patch.stop)

    def run_sweep(self, code, stdout="", stderr="", flags=()):
        """(command the sweep ran, its stdout, its stderr, how it exited)."""
        out, err, status = io.StringIO(), io.StringIO(), None
        result = subprocess.CompletedProcess([], code, stdout, stderr)
        argv = ["sweep.py", self.session, "--grid", "taker", *flags]
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(subprocess, "run", return_value=result) as run, \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                sweep.main()
            except SystemExit as e:
                status = e.code
        return run.call_args.args[0], out.getvalue(), err.getvalue(), status

    def test_shows_official_and_estimated_pnl_apart_and_accepts_dashes(self):
        table = "\n".join([
            "session x: 2 windows with results (1 official)", "", HEADER,
            row("000tr", "+1.50", 3, 1, "0.2100", "0.2200", "-7.25", "12.50"),
            # Nothing official on the test half: no Brier score to print.
            row("000te", "+0.00", 5, 0, "-", "-", "+9.75", "345.67"),
        ])
        _, out, _, status = self.run_sweep(0, table)
        self.assertIsNone(status)
        lines = out.splitlines()
        self.assertEqual(lines[0].split(), ["config", "train", "pnl", "est", "open_cost", "fills",
                                            "test", "pnl", "est", "open_cost", "fills", "test", "traded"])
        self.assertEqual(lines[1].split()[-9:],
                         ["+1.50", "-7.25", "12.50", "3", "+0.00", "+9.75", "345.67", "5", "0"])
        # Every number ends where its heading does.
        ends = lambda line: [m.end() for m in re.finditer(r"\S+", line)]
        headings = [ends(lines[0])[i] for i in (2, 3, 4, 5, 7, 8, 9, 10, 12)]
        self.assertEqual(ends(lines[1])[-9:], headings)
        self.assertIn("model -, market -", out)

    def test_failed_backtest_shows_its_own_error(self):
        command, out, err, status = self.run_sweep(1, stderr='Error: "coinbase.log: truncated gzip"\n')
        self.assertIn("coinbase.log: truncated gzip", err)
        self.assertTrue(status)  # a message or a nonzero number: both exit nonzero
        self.assertEqual(out, "")
        self.assertNotIn("--allow-incomplete", command)

    def test_allow_incomplete_is_passed_on_and_labelled(self):
        rows = [row(name, "+0.00", 0, 0, "-", "-", "+0.00") for name in ("000tr", "000te")]
        table = "\n".join(["INCOMPLETE: replay stopped at 5 ns", HEADER, *rows])
        command, out, _, status = self.run_sweep(0, table, flags=["--allow-incomplete"])
        self.assertIsNone(status)
        self.assertEqual(command[1:4], ["lab", "backtest", "--allow-incomplete"])
        self.assertTrue(out.startswith("INCOMPLETE: replay stopped at 5 ns\n"), out)

    def test_every_maker_setting_is_shown_both_ways(self):
        names = [f"{i:03d}{half}" for i in range(48) for half in ("tr", "te")]
        # Rows as printed, with the queue label last; 48 settings, then the note.
        table = "\n".join([HEADER, *[row(n, f"+{int(n[:3])}.00", 0, 0, "-", "-", "+0.00") + " maker_queue="
                                     + ("front" if int(n[:3]) % 2 == 0 else "back") for n in names],
                           "", "maker results with maker_queue=front assume first place in line"])
        _, out, _, status = self.run_sweep(0, table, flags=["--grid", "maker"])
        self.assertIsNone(status)
        lines = [l for l in out.splitlines() if l.startswith("M ")]
        self.assertEqual(len(lines), 48)
        for i, line in enumerate(lines):
            queue = "front" if i % 2 == 0 else "back"
            self.assertIn(f" queue={queue} ", line)
            self.assertIn(f"+{i}.00", line.split())
        # Each pair is one setting, run both ways.
        self.assertEqual(lines[0].split("queue=")[0], lines[1].split("queue=")[0])
        self.assertEqual({c.get("maker_queue") for c in sweep.grids("taker")}, {None})
        for c in sweep.grids("source"):
            self.assertEqual("maker_queue" in c, c["strategy"] == "fair_value_maker")



if __name__ == "__main__":
    unittest.main()

"""Offline tests for sweep.py. The backtest binary is faked: nothing is run.

    python3 -B -m unittest discover -s research -p 'test_*.py'
"""

import contextlib
import io
import json
import math
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import sweep

# The approved schema-1 example: what `hft lab backtest --json lab/demo
# lab/demo/config.json` prints (P-08a), which is one result of a sweep.
EXAMPLE = {
    "schema_version": 1, "integrity": "legacy_unverified", "replay_cutoff_ns": None,
    "results": [{
        "config_index": 0, "name": "synthetic", "first_window": 0, "last_window": 0,
        "config": {"name": "synthetic", "strategy": "always_up"},
        "maker_queue": "front", "fees_label": "custom", "fee_mismatch": 0,
        "exclusions": {
            "missing_spot": 0, "stale_spot": 0, "missing_book": 0, "missing_reference": 0,
            "ignored_deltas": 0, "dropped_orders": 0, "crossed_books": 0, "outdated_updates": 0,
            "sequence_gaps": 0, "unsequenced_updates": 0,
            "order_drops": {"taker_pending": 0, "maker_pending": 0, "maker_live": 0,
                            "maker_live_hundredths": 0},
        },
        "pnl": 4.875, "est_pnl": 0.0, "open_cost": 0.0, "conflict_paid": 0.0, "fees": 0.125,
        "fills": 1, "start_cash": 1000.0, "end_cash": 1004.875, "traded_windows": 1,
        "windows": 1, "official": 1, "estimated": 0, "conflicting": 0, "unknown": 0,
        "unmatched": 0, "unsettled": 0, "late_orders": 0, "trimmed_shares": 0.0,
        "depth_blocked": 0.0, "forecasts": 2, "brier_model": 0.25, "brier_market": 0.3136,
    }],
}

# The table an old binary printed (`hft lab backtest` without --json).
TABLE = ("config                     pnl $  fills  fees $  windows  traded   brier  market forecasts\n"
         "000tr                      +0.00      0    0.00        2       0       -       -         0\n")

# The session below: windows 1200..4200, so the second half starts at 2700.
TRAIN, TEST = (1200, 2400), (2700, 4200)


def document(configs, integrity="sequenced", cutoff=None):
    """A valid answer to the given config files, with nothing traded."""
    results = []
    for i, c in enumerate(configs):
        r = json.loads(json.dumps(EXAMPLE["results"][0]))
        r.update(config_index=i, name=c["name"], first_window=c["first_window"],
                 last_window=c["last_window"], maker_queue=c.get("maker_queue", "front"),
                 pnl=0.0, fees=0.0, end_cash=1000.0, fills=0, traded_windows=0,
                 forecasts=0, brier_model=None, brier_market=None)
        results.append(r)
    return {"schema_version": 1, "integrity": integrity, "replay_cutoff_ns": cutoff, "results": results}


class SweepTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = pathlib.Path(tmp.name)
        self.session, self.scratch = self.root / "session", self.root / "scratch"
        self.session.mkdir()
        self.scratch.mkdir()
        start = {"ts": 1000 * 1_000_000_000, "data": {"minutes": 60}}
        (self.session / "session.log").write_text(json.dumps(start) + "\n")
        # The sweep's temporary folder goes here, so we can see it removed.
        for patch in (mock.patch.object(tempfile, "tempdir", str(self.scratch)),
                      mock.patch.dict(os.environ)):
            patch.start()
            self.addCleanup(patch.stop)
        os.environ.pop("LAB_FIRST_WINDOW", None)
        os.environ.pop("LAB_LAST_WINDOW", None)

    def run_sweep(self, answer=document, code=0, stderr="", grid="taker", flags=()):
        """Run the sweep against a fake backtest.

        `answer` is its stdout, or a function from the configs it was given to a
        document (or to the stdout text). Sets self.command and self.configs.
        Returns (stdout, stderr, how it exited: None for success)."""
        self.command, self.configs = None, None

        def backtest(command, **kwargs):
            self.command = command
            self.configs = [json.loads(pathlib.Path(a).read_text())
                            for a in command if a.endswith(".json")]
            out = answer(self.configs) if callable(answer) else answer
            if not isinstance(out, str):
                out = json.dumps(out) + "\n"
            return subprocess.CompletedProcess(command, code, out, stderr)

        out, err, status = io.StringIO(), io.StringIO(), None
        argv = ["sweep.py", str(self.session), "--grid", grid, *flags]
        with mock.patch.object(sys, "argv", argv), \
                mock.patch.object(subprocess, "run", side_effect=backtest), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                sweep.main()
            except SystemExit as e:
                status = e.code
        self.assertEqual(list(self.scratch.iterdir()), [], "temporary folder left behind")
        return out.getvalue(), err.getvalue(), status

    def refused(self, answer, reason, **kwargs):
        out, err, status = self.run_sweep(answer, **kwargs)
        self.assertTrue(status, f"accepted, wanted: {reason}")
        self.assertEqual(out, "", "a partial table was printed")
        self.assertIn(reason, f"{status}\n{err}")
        return str(status)

    def rows(self, out):
        return [line for line in out.splitlines() if re.match(r"[TM] ", line)]

    def test_approved_example_is_accepted_as_one_result(self):
        config = {"name": "synthetic", "first_window": 0, "last_window": 0}
        integrity, cutoff, results = sweep.parse(json.dumps(EXAMPLE) + "\n", [config], False)
        self.assertEqual((integrity, cutoff), ("legacy_unverified", None))
        self.assertEqual(results[0]["pnl"], 4.875)

    def test_each_half_keeps_its_own_money_counts_and_scores(self):
        def answer(configs):
            d = document(configs)
            train, test = d["results"][0], d["results"][1]
            train.update(pnl=4.875, est_pnl=-7.25, open_cost=12.5, fills=3, traded_windows=2,
                         forecasts=4, brier_model=0.21, brier_market=0.22)
            # A perfect score is zero, which is not the same as no score.
            test.update(pnl=-1.125, est_pnl=9.75, open_cost=345.67, fills=5, traded_windows=1,
                        forecasts=1, brier_model=0.0, brier_market=0.0)
            # Order of the array does not matter; config_index does.
            d["results"].reverse()
            d["added_later"] = {"x": 1}
            train["added_later"] = train["exclusions"]["added_later"] = "ignored"
            return d

        out, _, status = self.run_sweep(answer)
        self.assertIsNone(status)
        lines = out.splitlines()
        self.assertEqual(lines[0].split(), ["config", "train", "pnl", "est", "open_cost", "fills", "traded",
                                            "test", "pnl", "est", "open_cost", "fills", "traded"])
        self.assertEqual(lines[1].split()[-10:], ["+4.88", "-7.25", "12.50", "3", "2",
                                                  "-1.12", "+9.75", "345.67", "5", "1"])
        self.assertEqual(lines[2].split()[-10:], ["+0.00", "+0.00", "0.00", "0", "0"] * 2)
        # Every number ends where its heading does.
        ends = lambda line: [m.end() for m in re.finditer(r"\S+", line)]
        headings = [ends(lines[0])[i] for i in (2, 3, 4, 5, 6, 8, 9, 10, 11, 12)]
        self.assertEqual(ends(lines[1])[-10:], headings)
        self.assertIn("model 0.0000, market 0.0000", out)
        # Session-wide market counts are not train or test counts.
        self.assertNotIn("official", out)
        self.assertNotIn("windows", out)

    def test_no_score_shows_a_dash(self):
        out, _, status = self.run_sweep()
        self.assertIsNone(status)
        self.assertIn("model -, market -", out)

    def test_one_json_backtest_with_the_split_in_each_config(self):
        self.run_sweep()
        self.assertEqual(self.command[1:4], ["lab", "backtest", "--json"])
        self.assertNotIn("--allow-incomplete", self.command)
        ranges = [(c["first_window"], c["last_window"]) for c in self.configs]
        self.assertEqual(ranges, [TRAIN, TEST] * 16)

    def test_every_setting_is_shown_in_grid_order(self):
        def answer(configs):
            d = document(configs)
            for i, r in enumerate(d["results"]):
                # Later settings do better, so sorting by test would move them.
                r.update(pnl=float(i // 2), fills=1 if i % 2 else 0)
            return d

        for grid, settings in (("maker", 48), ("source", 18), ("all", 82), ("taker", 16)):
            out, _, status = self.run_sweep(answer, grid=grid)
            self.assertIsNone(status)
            lines = self.rows(out)
            self.assertEqual(len(self.configs), 2 * settings, grid)
            self.assertEqual(len(lines), settings, grid)
            for i, (line, c) in enumerate(zip(lines, sweep.grids(grid))):
                self.assertEqual(line[:52].rstrip(), sweep.label(c))
                self.assertEqual(line.split()[-10], f"+{i}.00")
                self.assertEqual(line.split()[-5], f"+{i}.00")
                if c["strategy"] == "fair_value_maker":
                    self.assertIn(f" queue={c['maker_queue']}", line)
        # All-zero rows stay, and maker settings come in front/back pairs.
        out, _, _ = self.run_sweep(grid="maker")
        lines = self.rows(out)
        self.assertEqual(len(lines), 48)
        for front, back in zip(lines[::2], lines[1::2]):
            self.assertIn("queue=front", front)
            self.assertIn("queue=back", back)
            self.assertEqual(front.split("queue=")[0], back.split("queue=")[0])

    def test_incomplete_result_sets_are_refused(self):
        def change(edit):
            def answer(configs):
                d = document(configs)
                edit(d["results"])
                return d
            return answer

        for edit, reason in (
            (lambda r: r.pop(1), "missing result for config_index 1 "),
            (lambda r: r.pop(30), "missing result for config_index 30 "),
            (lambda r: r.clear(), "missing result for config_index 0 "),
            (lambda r: r.append(dict(r[0])), "duplicate config_index 0"),
            (lambda r: r[5].update(config_index=4), "duplicate config_index 4"),
            (lambda r: r.append(dict(r[0], config_index=32)), "unexpected config_index 32"),
            (lambda r: r[0].update(config_index=-1), "config_index"),
            (lambda r: r[1].update(config_index=True), "config_index"),
            (lambda r: r[0].update(name="000te"), "name"),
            (lambda r: r[0].update(first_window=1500), "first_window"),
            (lambda r: r[1].update(last_window=0), "last_window"),
            (lambda r: r[1].update(maker_queue="back"), "maker_queue"),
            (lambda r: r.__setitem__(3, "row"), "not an object"),
        ):
            with self.subTest(reason=reason):
                self.refused(change(edit), reason)

    def test_bad_values_are_refused(self):
        def field(key, value, where=None):
            def answer(configs):
                d = document(configs)
                target = d["results"][31]
                for part in where or ():
                    target = target[part]
                if value is KeyError:
                    del target[key]
                else:
                    target[key] = value
                return d
            return answer

        cases = [(k, v) for k in ("pnl", "est_pnl", "open_cost", "fees", "start_cash", "end_cash")
                 for v in (KeyError, None, True, "1.0", float("nan"), float("inf"), 10 ** 400)]
        cases += [(k, v) for k in ("fills", "traded_windows", "forecasts", "windows", "late_orders")
                  for v in (KeyError, None, True, 1.0, -1, "1")]
        cases += [("open_cost", -1.0), ("fees", -0.5), ("conflict_paid", -2), ("trimmed_shares", -1.0),
                  ("depth_blocked", False), ("fee_mismatch", -1), ("fees_label", 3), ("config", None),
                  ("exclusions", [])]
        for key, value in cases:
            with self.subTest(key=key, value=value):
                # NaN and Infinity are not JSON, so the whole document is refused.
                constant = type(value) is float and not math.isfinite(value)
                self.refused(field(key, value), "no usable JSON" if constant else key)
        # A number too large for a float parses as infinity.
        huge = lambda c: (json.dumps(document(c)) + "\n").replace('"pnl": 0.0', '"pnl": 1e999', 1)
        self.refused(huge, "invalid pnl")
        for key, value in (("missing_book", True), ("sequence_gaps", -1), ("order_drops", None)):
            with self.subTest(key=key, value=value):
                self.refused(field(key, value, ["exclusions"]), key)
        self.refused(field("maker_live", 0.5, ["exclusions", "order_drops"]), "maker_live")
        # A score is null exactly when nothing was forecast.
        for key in ("brier_model", "brier_market"):
            self.refused(field(key, 0.2), key)
            self.refused(field(key, KeyError), key)
            self.refused(field("forecasts", 2), "brier_model")

        def score(value):
            def answer(configs):
                d = document(configs)
                d["results"][0].update(forecasts=1, brier_model=value, brier_market=0.1)
                return d
            return answer

        for value in (True, "0.1", -0.1, None):
            with self.subTest(score=value):
                self.refused(score(value), "brier_model")

    def test_bad_envelopes_are_refused(self):
        def root(**changes):
            def answer(configs):
                d = document(configs)
                for k, v in changes.items():
                    if v is KeyError:
                        del d[k]
                    else:
                        d[k] = v
                return d
            return answer

        for version in (2, 0, "1", True, 1.0, None, KeyError):
            with self.subTest(version=version):
                self.refused(root(schema_version=version), "schema_version")
        for changes, reason in (
            ({"integrity": "fine"}, "integrity"),
            ({"integrity": KeyError}, "integrity"),
            ({"integrity": []}, "integrity"),
            ({"results": {}}, "results"),
            ({"results": KeyError}, "results"),
            ({"replay_cutoff_ns": 5}, "replay_cutoff_ns"),
            ({"integrity": "incomplete"}, "replay_cutoff_ns"),
            ({"replay_cutoff_ns": KeyError}, "replay_cutoff_ns"),
        ):
            with self.subTest(changes=changes):
                self.refused(root(**changes), reason)
        for cutoff in (None, True, 1.5, -1, "5"):
            with self.subTest(cutoff=cutoff):
                self.refused(root(integrity="incomplete", replay_cutoff_ns=cutoff),
                             "replay_cutoff_ns", flags=["--allow-incomplete"])
        # A cut recording that nobody asked to recover.
        self.refused(root(integrity="incomplete", replay_cutoff_ns=5), "--allow-incomplete")

    def test_truncated_corrupt_and_stale_output_are_refused(self):
        whole = lambda c: json.dumps(document(c)) + "\n"
        for name, answer in (
            ("empty", ""),
            ("half", lambda c: whole(c)[:500]),
            ("no newline", lambda c: whole(c)[:-1]),
            ("twice", lambda c: whole(c) * 2),
            ("text first", lambda c: "session x\n" + whole(c)),
            ("not an object", "[]\n"),
            ("old table", TABLE),
        ):
            with self.subTest(name):
                self.assertIn("rebuild", self.refused(answer, "no usable JSON"))

    def test_binary_without_json_mode_gets_a_rebuild_hint(self):
        usage = 'Error: "usage: hft lab record [--minutes N]\\n hft lab backtest [-v] DIR CONFIG.json..."\n'
        status = self.refused("", "exit status 1", code=1, stderr=usage)
        self.assertIn("rebuild", status)

    def test_failed_backtest_shows_its_own_error_and_no_table(self):
        # Even with a complete, valid document on stdout.
        out, err, status = self.run_sweep(code=1, stderr='Error: "coinbase.log: truncated gzip"\n')
        self.assertIn("coinbase.log: truncated gzip", err)
        self.assertEqual(status, "backtest failed (exit status 1)")
        self.assertEqual(out, "")

    def test_warnings_are_passed_through(self):
        warnings = "coinbase.log: legacy input, sequence and completion unverified\nwarning: fee\n"
        out, err, status = self.run_sweep(lambda c: document(c, "legacy_unverified"), stderr=warnings)
        self.assertIsNone(status)
        self.assertIn(warnings, err)
        self.assertNotIn("INCOMPLETE", out)

    def test_recovery_is_passed_on_and_labelled_with_the_exact_cutoff(self):
        cutoff = 1_234_567_890_123_456_789
        out, _, status = self.run_sweep(lambda c: document(c, "incomplete", cutoff),
                                        flags=["--allow-incomplete"])
        self.assertIsNone(status)
        self.assertEqual(self.command[1:5], ["lab", "backtest", "--json", "--allow-incomplete"])
        self.assertEqual(out.splitlines()[0], f"INCOMPLETE: replay stopped at {cutoff} ns")

    def test_inherited_window_overrides_are_refused_before_running(self):
        for name in ("LAB_FIRST_WINDOW", "LAB_LAST_WINDOW"):
            with self.subTest(name), mock.patch.dict(os.environ, {name: "1500"}):
                self.refused(document, name)
                self.assertIsNone(self.command)

    def test_temporary_folder_is_removed_when_the_binary_cannot_run(self):
        def answer(configs):
            raise FileNotFoundError("no such binary")

        self.refused(answer, "cargo build --release")


if __name__ == "__main__":
    unittest.main()

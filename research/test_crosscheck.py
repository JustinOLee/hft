"""P-05g's scripts, without the other simulator. Every input is synthetic."""

import io
import json
import os
import random
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "crosscheck")
sys.path.insert(0, HERE)
import cases  # noqa: E402
import compare  # noqa: E402
import convert  # noqa: E402
import model  # noqa: E402
import orders  # noqa: E402

NS = 10**9


def event_groups(path):
    return list(model.grouped(path))


class Cases(unittest.TestCase):
    """The model gives the results worked out by hand. P-05g saw both simulators give them too."""

    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.TemporaryDirectory()
        cases.write(cls.dir.name)
        cls.data = {}
        for name in cases.CASES:
            d = os.path.join(cls.dir.name, name)
            with redirect_stdout(io.StringIO()):
                convert.main(d, d)
            with open(os.path.join(d, "orders.jsonl")) as f:
                cls.data[name] = (event_groups(os.path.join(d, "events-1200.jsonl")), [json.loads(x) for x in f])

    @classmethod
    def tearDownClass(cls):
        cls.dir.cleanup()

    def fills(self, name, rules):
        groups, todo = self.data[name]
        sim, = model.run(groups, todo, [rules], 1500 * NS)
        return [[(f[0], round(f[1], 6), round(f[2], 6)) for f in o.fills] for o in sim.orders.values()]

    def want(self, name, key):
        want = [[((1200_000 + ms) * 10**6, float(n), round(p, 6)) for ms, n, p in o]
                for o in cases.CASES[name]["want"][key]]
        return want + [[]] * (len(self.data[name][1]) - len(want))

    def test_every_case_under_every_setting(self):
        for name in cases.CASES:
            for key, rules in (("front", model.FRONT), ("back", model.BACK), ("other", model.OTHER)):
                with self.subTest(name, setting=key):
                    self.assertEqual(self.fills(name, rules), self.want(name, key))

    def test_each_rule_that_differs_is_shown_by_a_case(self):
        """Changing one rule, from ours or from theirs, moves the case that stands for it."""
        for rule, name in {"refill": "a2-level-grows", "queue": "c2-new-price", "shorten": "c6-others-cancel",
                           "own_gone": "c10-our-own-purchase", "exact": "x2-rounding",
                           "walk": "c3-better-bids-each-time", "price_first": "c7-better-bid-is-younger", "offers": "a7-offer-below-two-bids",
                           "own_cross": "x1-up-and-down-bids", "cancel_wins": "b7-cancel-tie"}.items():
            with self.subTest(rule):
                ours = compare.replace(model.BACK, **{rule: getattr(model.OTHER, rule)})
                theirs = compare.replace(model.OTHER, **{rule: getattr(model.BACK, rule)})
                self.assertTrue(self.fills(name, ours) != self.fills(name, model.BACK)
                                or self.fills(name, theirs) != self.fills(name, model.OTHER))

    def test_the_trade_window(self):
        """800 ms: a sale 899 ms after deciding finds a bid 799 ms old, too young; one at 900 does not."""
        ev = lambda ms, **x: [{"ts_ms": 1200 * NS + ms * 10**6, **x}]
        sale = {"kind": "trade", "side": "UP", "taker": "SELL", "px": 0.4, "size": 4.0}
        todo = [{"id": 1, "t": 1200 * NS, "cancel": 1202 * NS, "maker": True, "side": "UP", "size": 10000, "price": 400}]
        groups = [ev(899, **sale), ev(900, **sale), ev(2900, **sale), ev(2901, **sale)]
        sim, = model.run(groups, todo, [model.SHIPPED], 1500 * NS)
        self.assertEqual([(f[0] // 10**6 - 1200_000, f[1]) for f in sim.orders[1].fills], [(900, 4.0), (2900, 4.0)])


class Convert(unittest.TestCase):
    def setUp(self):
        self.c = convert.Converter()
        self.c.market({"start": 1, "end": 301, "up_token": "U", "down_token": "D"})

    def change(self, seq, epoch="e"):
        return {"event_type": "price_change", "price_changes": [
            {"asset_id": "U", "side": "SELL", "price": "0.4", "size": str(seq), "seq": seq, "epoch": epoch}]}

    def test_outdated_updates_are_left_out_and_gaps_stop_it(self):
        snap = {"event_type": "book", "asset_id": "U", "bids": [], "asks": [], "seq": 10, "epoch": "e"}
        run = lambda m: [e["size"] for _, e in self.c.convert(2 * NS, [m]) if not e["snapshot"]]
        run(snap)
        self.assertEqual([run(self.change(n)) for n in (9, 10, 11, 11, 12)], [[], [], [11.0], [], [12.0]])
        self.assertEqual(self.c.counts["outdated"], 3)
        for bad in (self.change(14), self.change(13, "other")):
            with self.assertRaises(ValueError):
                run(bad)

    def test_only_open_markets(self):
        for ts, n in ((NS - 1, 0), (NS, 1), (301 * NS - 1, 1), (301 * NS, 0)):
            sale = {"event_type": "last_trade_price", "asset_id": "D", "side": "BUY", "price": "0.4", "size": "1"}
            self.assertEqual(len(list(self.c.convert(ts, [sale]))), n)


class Orders(unittest.TestCase):
    def test_the_same_seed_gives_the_same_wishes(self):
        segments = [(1, 10 * NS, 50 * NS), (2, 100 * NS, 200 * NS)]
        a, b = (orders.wishes(random.Random(orders.SEED), segments) for _ in range(2))
        self.assertEqual(a, b)
        self.assertGreaterEqual(len(a), orders.TAKERS + orders.MAKERS)

    def test_prices(self):
        w = {"maker": True, "place": "new"}
        self.assertEqual(orders.price(w, 400, 420, False), 410)
        self.assertIsNone(orders.price(w, 400, 410, False))  # no room yet
        self.assertEqual(orders.price(w, 400, 410, True), 400)
        self.assertEqual(orders.price({**w, "place": "behind"}, 400, 410, False), 390)
        self.assertEqual(orders.price({**w, "place": "join"}, 20, 21, False), 20)
        self.assertEqual(orders.price({"maker": False, "steps": 5}, 400, 960, False), 990)
        self.assertIsNone(orders.price({"maker": False, "steps": 5}, 400, None, False))


class Compare(unittest.TestCase):
    def test_what_counts_as_a_match(self):
        a = [[1, 10.0, 0.4, 0.1, "Offer"]]
        self.assertTrue(compare.same_taker([], []))
        self.assertFalse(compare.same_taker(a, []))
        self.assertTrue(compare.same_taker(a, [[1, 10.02, 0.40005, 0.1, 2]]))
        self.assertFalse(compare.same_taker(a, [[1, 10.02, 0.4, 0.1, 1]]))
        self.assertFalse(compare.same_taker(a, [[1, 10.0, 0.4002, 0.1, 1]]))
        self.assertFalse(compare.same_maker(a, [[2, 10.0, 0.4]], False, False))
        self.assertFalse(compare.same_maker([], [], True, False))

    def test_duplicate_and_missing_orders_stop_comparison(self):
        with tempfile.NamedTemporaryFile("w") as f:
            f.write('{"id":1}\n' * 2)
            f.flush()
            with self.assertRaisesRegex(ValueError, "duplicate"):
                compare.load(f.name)
        with self.assertRaisesRegex(ValueError, "missing"):
            compare.verify({}, {"front": {}}, [{"id": 1}])

    def test_model_must_reproduce_each_fill_and_maker_end(self):
        orders = [{"id": 1, "maker": True}]
        fills = [[1, 1.0, 0.4]]
        modelled = {1: {"front": (fills, "filled")}}
        for actual, end in [([], "Filled"), (fills, "Cancelled"), ([[2, 1.0, 0.4]], "Filled")]:
            with self.subTest(end=end, fills=actual), self.assertRaisesRegex(ValueError, "unexplained"):
                compare.verify(modelled, {"front": {1: {"fills": actual, "end": end}}}, orders)
        self.assertFalse(compare.same_maker(fills, fills, "filled", "cancelled"))
        self.assertFalse(compare.same_maker(fills, [[1, 1.0, 0.41]], "filled", "filled"))

    def test_causes_are_the_smallest_sufficient_sets(self):
        hit, miss = ([[1, 1.0, 0.4, 0]], False), ([], False)
        mixes = {frozenset(): miss, frozenset("a"): miss, frozenset("b"): hit, frozenset("ab"): hit}
        self.assertEqual(compare.causes(True, mixes), ["b"])


class Harness(unittest.TestCase):
    def test_the_copy_script_parses(self):
        for name in ["run_ours.sh", "sandbox.sh"]:
            subprocess.run(["bash", "-n", os.path.join(HERE, name)], check=True)


if __name__ == "__main__":
    unittest.main()

"""Synthetic-market checks for kl01_lag.py. Offline and deterministic.

BRTI is a random walk with known volatility; trade prices follow the true q,
computed here by separate code with the true volatility. Expected profits are
worked out from that q and from events found here, not from the code under
test.

    python3 -m unittest discover -s research -p 'test_kl01_lag.py'
"""
import contextlib
import copy
import datetime
import functools
import gzip
import io
import json
import math
import os
import random
import tempfile
import unittest

import kl01_lag as lag

SIGMA = 5.0                     # dollars per square-root second
FIRST_DAY = datetime.datetime(2026, 11, 24, tzinfo=datetime.timezone.utc)


def true_q(value, t, close, strike):
    """q at t (ms) from value(label_ms), by summing independent increments."""
    seconds = range(close - 60_000, close, 1_000)
    spot = value(t)
    total = sum(value(u) if u <= t else spot for u in seconds)
    ahead = [(u - t) / 1000 for u in seconds if u > t]
    if not ahead:
        return 1.0 if total / 60 >= strike else 0.0
    variance, previous = 0.0, 0.0
    for k, horizon in enumerate(ahead):
        # The increment over (previous, horizon] enters every later value.
        variance += (horizon - previous) * (len(ahead) - k) ** 2
        previous = horizon
    return lag.phi((total / 60 - strike) / (SIGMA * math.sqrt(variance) / 60))


class Market:
    def __init__(self, ticker, close, strike, hour, values, day, half="train"):
        self.ticker, self.close, self.strike = ticker, close, strike
        self.hour, self.values = hour, values
        self.day, self.half = day, half
        # true q at every grid point from 185 s before close until it
        self.q = {t: true_q(self.value, t, close, strike)
                  for t in range(close - 185_000, close, 200)}

    def value(self, t):
        return self.values[(t - self.hour) // 200]

    def q_at(self, t):
        t = min(self.close - 200, max(self.close - 185_000, t))
        return self.q[t - (t - self.close) % 200]

    def events(self):
        """The specification's event rule applied to the true q."""
        found, previous = [], -10**18
        for t in range(self.close - 175_000, self.close - 4_999, 200):
            move = self.q[t] - self.q[t - 1_000]
            if abs(move) >= 0.03 and t - previous >= 2_000:
                previous = t
                found.append((t, 1 if move > 0 else -1))
        return found


@functools.lru_cache(maxsize=None)
def build_markets(days, hours_per_day, closes=(3600,), seed=1):
    """`closes` are offsets in seconds within each hour."""
    rng = random.Random(seed)
    markets = []
    for d in range(days):
        date = FIRST_DAY + datetime.timedelta(days=d)
        for h in range(hours_per_day):
            hour = int((date + datetime.timedelta(hours=h)).timestamp()) * 1000
            price, values = 60_000.0, []
            for _ in range(18_000):
                price += rng.gauss(0, SIGMA * math.sqrt(0.2))
                values.append(round(price, 2))
            for offset in closes:
                close = hour + offset * 1000
                strike = values[(offset - 900) * 5] + rng.gauss(0, 20)
                markets.append(Market(f"SYN-{d:02d}-{h:02d}-{offset}", close, round(strike, 2),
                                      hour, values, date.strftime("%Y-%m-%d")))
    return markets


def follow(delay_ms, half_spread):
    """Trade price = true q, `delay_ms` late (negative: early)."""
    def prices(market, rng):
        def price(t_ms, side):
            return market.q_at(int(t_ms) - delay_ms) + side * half_spread
        return price
    return prices


def unrelated(half_spread):
    def prices(market, rng):
        path, p = [], 0.5
        for _ in range(1801):
            p += rng.gauss(0, 0.004)
            p = 0.4 - p if p < 0.2 else 1.6 - p if p > 0.8 else p
            path.append(p)
        return lambda t_ms, side: path[int(t_ms - market.close + 180_000) // 100] + side * half_spread
    return prices


def make_trades(market, prices, gap_ms, seed):
    """Rows (created_us, yes_price, count, taker_side, is_block), about one per gap."""
    rng = random.Random(f"{seed}:{market.ticker}")
    price = prices(market, rng)
    rows = []
    t = (market.close - 180_000) + rng.random() * gap_ms
    while t < market.close:
        side = 1 if rng.random() < 0.5 else -1
        p = min(1.0, max(0.0, price(t, side)))
        rows.append((int(t * 1000), f"{p:.6f}", "10.00", "yes" if side > 0 else "no", "false"))
        t += gap_ms * (0.5 + rng.random())
    return rows


def write_gz(path, header, rows):
    with open(path, "wb") as raw, gzip.GzipFile("", "wb", 1, raw, mtime=0) as z:
        z.write((header + "\n" + "".join(",".join(map(str, r)) + "\n" for r in rows)).encode())


def write_dataset(folder, markets, prices, gap_ms=40, seed=2):
    os.makedirs(os.path.join(folder, "trades"), exist_ok=True)
    os.makedirs(os.path.join(folder, "index"), exist_ok=True)
    sample, listed, hours = [], [], {}
    for m in markets:
        sample.append(dict(close=m.close // 1000, day=m.day, half=m.half))
        final = sum(m.value(u) for u in range(m.close - 60_000, m.close, 1000)) / 60
        listed.append(dict(ticker=m.ticker, open=m.close // 1000 - 900, close=m.close // 1000,
                           strike=str(m.strike), expiration_value=f"{final:.2f}",
                           result="yes" if round(final, 2) >= m.strike else "no",
                           status="finalized", day=m.day, half=m.half))
        hours[m.hour] = m.values
        write_gz(os.path.join(folder, "trades", f"{m.ticker}.csv.gz"),
                 "created_us,yes_price,count,taker_side,is_block",
                 make_trades(m, prices, gap_ms, seed))
    for hour, values in hours.items():
        name = datetime.datetime.fromtimestamp(hour / 1000, datetime.timezone.utc)
        write_gz(os.path.join(folder, "index", name.strftime("%Y%m%dT%H") + ".csv.gz"),
                 "time_ms,value", ((hour + i * 200, v) for i, v in enumerate(values)))
    for name, data in (("sample.json", sample), ("markets.json", listed)):
        with open(os.path.join(folder, name), "w") as f:
            json.dump(data, f)


TEMP = []


def tearDownModule():
    for folder in TEMP:
        folder.cleanup()


def folder():
    TEMP.append(tempfile.TemporaryDirectory())
    return TEMP[-1].name


KINDS = dict(late=follow(1_000, 0.0), instant=follow(0, 0.005),
             early=follow(-500, 0.0), unrelated=unrelated(0.005))


@functools.lru_cache(maxsize=None)
def analysed(kind, shift=0):
    return dataset(kind), lag.analyse(dataset(kind), "train", shift)


@functools.lru_cache(maxsize=None)
def dataset(kind):
    out = folder()
    write_dataset(out, build_markets(8, 8), KINDS[kind])
    return out


def expected(delay_ms, half_spread, price_lag_ms):
    """Cents, from the true q and events found here, not from the code under test.

    With trades every few ms a buyer pays the price at t+d. Two values of the
    gross profit are returned:
    theory: q is a martingale, so the later price is on average q as known at
    t, or at t+d-lag if that is later;
    path: the same using what these random walks actually did 9 to 11 s on,
    which removes their sampling noise from the comparison.
    """
    theory, path, fees = [], [], []
    for market in build_markets(8, 8):
        for t, direction in market.events():
            entry = t + delay_ms
            seen = market.q_at(entry - price_lag_ms)
            known = market.q_at(max(t, entry - price_lag_ms))
            later = [market.q_at(u - price_lag_ms)
                     for u in range(entry + 9_000, entry + 11_001, 100)
                     if u < market.close]
            if entry + 11_000 > market.close:
                later = [market.q_at(u - price_lag_ms)
                         for u in range(market.close - 2_000, market.close, 100)]
            paid = (seen if direction > 0 else 1 - seen) + half_spread
            theory.append(direction * (known - seen) - half_spread)
            path.append(direction * (sum(later) / len(later) - seen) - half_spread)
            fees.append(0.07 * paid * (1 - paid))
    n = len(theory)
    return 100 * sum(theory) / n, 100 * sum(path) / n, 100 * sum(fees) / n, n


def m2(data, delay, s="all"):
    return data["results"][s]["m2"][str(delay)]


class AcceptanceTest(unittest.TestCase):
    def test_ac1_price_one_second_late(self):
        _, data = analysed("late")
        for s in lag.SLICES:
            peak = data["results"][s]["m1"]["correlation"]["peak_lag_ms"]
            self.assertLessEqual(abs(peak - 1000), 100, s)
        theory, path, _, n = expected(250, 0.0, 1_000)
        early, late = m2(data, 250), m2(data, 2000)
        self.assertAlmostEqual(early["signals"] / n, 1, delta=0.1)
        self.assertGreater(theory, 3.0)
        self.assertAlmostEqual(early["markout_before_fees"]["mean"], path, delta=0.4)
        self.assertAlmostEqual(early["markout_before_fees"]["mean"], theory, delta=1.0)
        self.assertGreater(early["markout_before_fees"]["low"], 0)
        # "About none": the expectation is zero; what is left is the noise of
        # these walks, which the path value reproduces.
        theory_late, path_late, _, _ = expected(2000, 0.0, 1_000)
        self.assertEqual(theory_late, 0.0)
        self.assertAlmostEqual(late["markout_before_fees"]["mean"], path_late, delta=0.4)
        self.assertLess(abs(late["markout_before_fees"]["mean"]), 0.25 * theory)

    def test_ac2_instant_price_with_spread_loses_costs(self):
        _, data = analysed("instant")
        for delay in lag.DELAYS:
            theory, path, fees, _ = expected(delay, 0.005, 0)
            self.assertAlmostEqual(theory, -0.5)
            r = m2(data, delay)
            self.assertAlmostEqual(r["markout"]["mean"], path - fees, delta=0.3, msg=delay)
            self.assertAlmostEqual(r["markout"]["mean"], theory - fees, delta=1.0, msg=delay)
            self.assertAlmostEqual(r["fee"]["mean"], fees, delta=0.05, msg=delay)
            self.assertLess(r["markout"]["high"], 0, delay)
        self.assertEqual(data["primary"]["decision"], "not worth pursuing at our speed")

    def test_ac3_price_leads(self):
        _, data = analysed("early")
        m1 = data["results"]["all"]["m1"]
        self.assertLessEqual(abs(m1["correlation"]["peak_lag_ms"] + 500), 100)
        # Most of the move is done before the index shows it.
        _, late = analysed("late")
        self.assertGreater(m1["paths"]["share_done"]["0"]["value"],
                           late["results"]["all"]["m1"]["paths"]["share_done"]["0"]["value"] + 0.3)
        for delay in lag.DELAYS:
            r = m2(data, delay)
            self.assertLess(r["markout_before_fees"]["low"], 0.3, delay)
            self.assertLess(r["markout_before_fees"]["mean"], 0.5, delay)
            self.assertLess(r["markout"]["high"], 0, delay)

    def test_ac4_unrelated_price(self):
        _, data = analysed("unrelated")
        result = data["results"]["all"]
        total = result["m1"]["paths"]["total_move_cents"]
        self.assertLess(total["low"], 0)
        self.assertGreater(total["high"], 0)
        self.assertLess(abs(result["m1"]["correlation"]["peak"]), 0.05)
        for delay in lag.DELAYS:
            r = m2(data, delay)
            costs = 0.5 + r["fee"]["mean"]
            self.assertAlmostEqual(r["markout"]["mean"], -costs, delta=0.5, msg=delay)
        primary = m2(data, 250)
        costs = 0.5 + primary["fee"]["mean"]
        self.assertLess(primary["markout"]["low"], -costs)
        self.assertGreater(primary["markout"]["high"], -costs)

    def test_ac5_seven_second_shift_removes_profit(self):
        _, plain = analysed("late")
        _, shifted = analysed("late", 7000)
        real = m2(plain, 250)["markout_before_fees"]["mean"]
        for r in (m2(shifted, 250), plain["placebo"]["m2"]["all"]["250"]):
            self.assertLess(abs(r["markout_before_fees"]["mean"]), 0.25 * real)
            self.assertLess(r["markout"]["high"], 0)
        self.assertEqual(plain["placebo"]["m2"]["all"]["250"], m2(shifted, 250))


class QTest(unittest.TestCase):
    CLOSE = 1_000_000_000

    def q(self, before_ms, known, known_sum, spot, strike, sigma=1.0):
        return lag.q_value(self.CLOSE - before_ms, self.CLOSE, strike, spot, known_sum, known, sigma)

    def test_ac6_hand_worked_before_the_window(self):
        # 62 s before close: horizons 2..61 s. f=2, n=60:
        # variance of the average = (2*3600 + 60*59*119/6) / 3600 = 77410/3600.
        sd = math.sqrt(77410 / 3600)
        self.assertAlmostEqual(self.q(62_000, 0, 0.0, 100.0, 100.0 - sd), 0.8413447461, places=9)

    def test_ac6_hand_worked_inside_the_window(self):
        # 30 s before close: 31 seconds known (all 101), 29 to come at 100.
        # variance = (29^2 + 29*28*57/6) / 3600 = 8555/3600.
        mean = (31 * 101 + 29 * 100) / 60
        sd = math.sqrt(8555 / 3600)
        self.assertAlmostEqual(self.q(30_000, 31, 31 * 101.0, 100.0, mean + sd),
                               1 - 0.8413447461, places=9)

    def test_ac6_hand_worked_last_second(self):
        # 1.4 s before close one value is left, 0.4 s ahead: sd = sqrt(0.4)/60.
        mean = (59 * 100 + 106) / 60
        sd = math.sqrt(0.4) / 60
        self.assertAlmostEqual(self.q(1_400, 59, 5900.0, 106.0, mean - sd), 0.8413447461, places=9)
        # Nothing left: certain either way, with equality counting as YES.
        self.assertEqual(self.q(1_000, 60, 6000.0, 5.0, 100.0), 1.0)
        self.assertEqual(self.q(400, 60, 6000.0, 500.0, 100.01), 0.0)

    def test_ac6_monte_carlo(self):
        rng = random.Random(6)
        for before_ms, known in ((90_000, 0), (30_400, 30), (3_200, 57)):
            t = self.CLOSE - before_ms
            seconds = range(self.CLOSE - 60_000, self.CLOSE, 1000)
            ahead = [(u - t) / 1000 for u in seconds if u > t]
            self.assertEqual(len(ahead), 60 - known)
            strike, draws, wins = 100.3, 20_000, 0
            for _ in range(draws):
                walk, previous, total = 100.0, 0.0, known * 100.5
                for horizon in ahead:
                    walk += rng.gauss(0, 2.0 * math.sqrt(horizon - previous))
                    previous = horizon
                    total += walk
                wins += total / 60 >= strike
            q = self.q(before_ms, known, known * 100.5, 100.0, strike, sigma=2.0)
            self.assertLess(abs(wins / draws - q), 4 * math.sqrt(q * (1 - q) / draws), before_ms)

    def test_model_matches_brute_force(self):
        market = build_markets(1, 1)[0]
        times = list(range(market.hour, market.hour + 3_600_000, 200))
        model = lag.Model(times, market.values, market.close, market.strike)
        for t in range(market.close - 175_000, market.close - 5_000, 7_400):
            changes = [market.value(t - k * 1000) - market.value(t - (k + 1) * 1000)
                       for k in range(900)]
            sigma = math.sqrt(sum(c * c for c in changes) / 900)
            seconds = [u for u in range(market.close - 60_000, market.close, 1000) if u <= t]
            want = lag.q_value(t, market.close, market.strike, market.value(t),
                               sum(map(market.value, seconds)), len(seconds), sigma)
            self.assertAlmostEqual(model.q(t)[0], want, places=9)


class NoLookAheadTest(unittest.TestCase):
    def test_ac7_later_data_cannot_change_a_decision(self):
        market = max(build_markets(8, 8), key=lambda m: len(m.events()))
        times = list(range(market.hour, market.hour + 3_600_000, 200))
        rows = make_trades(market, follow(1_000, 0.005), 100, 3)

        def run(values, rows):
            path, _ = lag.q_path(lag.Model(times, values, market.close, market.strike))
            return lag.find_events(path, market.close), lag.Trades(rows, market.close)

        events, trades = run(market.values, rows)
        self.assertGreater(len(events), 5)
        rng = random.Random(7)
        for t, direction in events[:: max(1, len(events) // 8)]:
            values = [v + rng.gauss(0, 500) if time > t else v
                      for time, v in zip(times, market.values)]
            changed_events, _ = run(values, rows)
            self.assertEqual([e for e in changed_events if e[0] <= t],
                             [e for e in events if e[0] <= t])
            before = lag.score(trades, market.close, t, direction, 250, "yes")
            altered = [r if r[0] <= before["entered"] else (r[0], f"{rng.random():.4f}", *r[2:])
                       for r in rows]
            _, changed_trades = run(market.values, altered)
            after = lag.score(changed_trades, market.close, t, direction, 250, "yes")
            for key in ("entered", "price", "fee"):
                self.assertEqual(before[key], after[key], key)
            self.assertGreaterEqual(before["entered"], (t + 250) * 1000)

    def test_entry_rules(self):
        close = 1_000_000
        def at(seconds, price, side, count=1, block="false"):
            return (int(seconds * 1e6), price, count, side, block)
        rows = [at(900.0, 0.40, "yes"), at(900.3, 0.10, "yes", block="true"),
                at(900.4, 0.20, "no"), at(900.5, 0.50, "yes"), at(900.5, 0.60, "yes", 3),
                at(909.6, 0.70, "no"), at(911.0, 0.90, "yes")]
        trades = lag.Trades(rows, close)
        r = lag.score(trades, close, 900_000, 1, 250, "no")
        self.assertEqual(r["entered"], 900_500_000)
        self.assertAlmostEqual(r["price"], 0.575)           # both fills, by size
        self.assertAlmostEqual(r["markout"], 0.80 - 0.575)  # trades 9 to 11 s later
        self.assertAlmostEqual(r["settlement"], -0.575)
        no = lag.score(trades, close, 900_000, -1, 250, "no")
        self.assertAlmostEqual(no["price"], 0.80)           # NO taker pays 1 - yes
        self.assertAlmostEqual(no["settlement"], 0.20)
        self.assertIsNone(lag.score(trades, close, 901_000, 1, 250, "no"))
        # Near the close the last trades stand in for the price 10 s later.
        end = lag.Trades([at(994.0, 0.4, "yes"), at(998.5, 0.8, "no"), at(999.5, 0.9, "yes")], close)
        r = lag.score(end, close, 993_500, 1, 250, None)
        self.assertTrue(r["truncated"])
        self.assertAlmostEqual(r["markout"], 0.85 - 0.4)
        self.assertIsNone(r["settlement"])


class MethodLimitTest(unittest.TestCase):
    def test_m3_slope_is_one_from_bid_ask_bounce_alone(self):
        """q and the mid never move, so there is nothing to predict, yet the
        specified regression on the last trade price reports a slope of 1."""
        out, rng = lag.Collector(), random.Random(11)
        close = 1_000_000_000
        path = {t: 0.5 for t in range(close - 176_000, close, 200)}
        for n in range(200):
            rows = []
            for t in range(close - 180_000, close, 100):
                side = rng.choice((1, -1))
                rows.append((t * 1000, str(0.5 + 0.01 * side), "1",
                             "yes" if side > 0 else "no", "false"))
            lag.add_price_level(out, str(n), "day", lag.Trades(rows, close), close, path, "yes")
        boot = lag.Bootstrap(["day"])
        self.assertAlmostEqual(boot.interval(out.m3_regression["all"], lag.slope)[0], 1, delta=0.1)
        # On the two-sided price the gap is zero and no slope exists.
        self.assertIsNone(boot.interval(out.m3_mid["all"], lag.slope)[0])


class BootstrapTest(unittest.TestCase):
    def test_ac8_resamples_days(self):
        rng = random.Random(8)
        pairs = []
        for day in range(20):
            effect = rng.gauss(0, 1.0)
            pairs += [(day, effect + rng.gauss(0, 1.0)) for _ in range(100)]
        boot = lag.Bootstrap(range(20))
        r = boot.mean(pairs)
        values = [v for _, v in pairs]
        mean = sum(values) / len(values)
        independent = 2 * 1.96 * math.sqrt(sum((v - mean) ** 2 for v in values)
                                           / (len(values) - 1) / len(values))
        self.assertGreater(r["high"] - r["low"], 4 * independent)
        self.assertAlmostEqual(r["mean"], mean)
        self.assertEqual(len(boot.draws), 2000)
        self.assertEqual(r, lag.Bootstrap(range(20)).mean(pairs))
        # Whole days: with identical events inside each day, only day draws matter.
        same = boot.mean([(d, float(d)) for d in range(20) for _ in range(5)])
        self.assertEqual(same, boot.mean([(d, float(d)) for d in range(20)]) | {"n": 100})

    def test_one_day_has_no_interval(self):
        self.assertIsNone(lag.Bootstrap(["a"]).mean([("a", 1.0), ("a", 2.0)])["low"])


class DecisionTest(unittest.TestCase):
    """The rule itself, on made-up intervals in cents."""
    REJECT = "not worth pursuing at our speed"

    def decide(self, markout, balanced=(0.2, 2.0), settlement=1.0):
        def interval(bounds):
            return dict(zip(("low", "high"), bounds))
        return lag.decide(dict(markout=interval(markout), settlement=dict(mean=settlement),
                               diagnostic_side_balanced_markout=interval(balanced)))

    def test_small_upper_bound_rejects_despite_other_evidence(self):
        self.assertEqual(self.decide((0.1, 0.4)), self.REJECT)
        self.assertEqual(self.decide((0.1, 0.499999)), self.REJECT)
        self.assertEqual(self.decide((-1.4, -0.3)), self.REJECT)
        # Rejection rests on the primary interval alone.
        self.assertEqual(self.decide((0.1, 0.4), (None, None), None), self.REJECT)

    def test_upper_bound_of_exactly_half_a_cent_does_not_reject(self):
        self.assertEqual(self.decide((0.1, 0.5)), "promising")
        self.assertEqual(self.decide((-0.1, 0.5)), "inconclusive")

    def test_promising_needs_every_condition(self):
        self.assertEqual(self.decide((0.1, 2.0)), "promising")
        self.assertEqual(self.decide((0.1, 2.0), settlement=0.0), "promising")
        self.assertEqual(self.decide((0.1, 2.0), settlement=-0.01), "inconclusive")
        self.assertEqual(self.decide((0.0, 2.0)), "inconclusive")
        for balanced in ((0.0, 2.0), (-0.1, 2.0), (None, None)):
            self.assertEqual(self.decide((0.1, 2.0), balanced), "inconclusive", balanced)

    def test_missing_primary_evidence_is_explicit(self):
        self.assertEqual(self.decide((None, None)),
                         "cannot decide: no interval for the primary markout")
        self.assertEqual(self.decide((0.1, 2.0), settlement=None),
                         "cannot decide: no settlement result")

    def test_rule_reads_the_summary_table(self):
        def decision(balanced):
            row = dict(price=0.5, fee=0.01, markout=0.05, settlement=0.05, balanced=balanced,
                       same_side=0.5, truncated=False, fallback=False)
            rows = [(day, row) for day in ("a", "b")]
            return lag.decide(lag.summarize_buys(rows, lag.Bootstrap(["a", "b"], draws=20)))
        self.assertEqual(decision(0.05), "promising")
        self.assertEqual(decision(0.005), "inconclusive")   # positive only before the fee
        self.assertEqual(decision(None), "inconclusive")


class ReportingTest(unittest.TestCase):
    def test_ac9_problems_are_counted(self):
        out = folder()
        busiest = sorted(build_markets(2, 8, seed=9), key=lambda m: -len(m.events()))[:8]
        markets = [copy.copy(m) for m in busiest]
        unlisted, no_file, empty, no_index, quiet, sparse, unsettled, normal = markets
        quiet.strike = quiet.strike + 100_000                # q stays 0: no events
        quiet.q = {t: 0.0 for t in quiet.q}
        write_dataset(out, markets, follow(1_000, 0.005), gap_ms=100)
        path = os.path.join(out, "markets.json")
        with open(path) as f:
            listed = [m for m in json.load(f) if m["ticker"] != unlisted.ticker]
        for m in listed:
            if m["ticker"] == unsettled.ticker:
                m["result"] = ""
        with open(path, "w") as f:
            json.dump(listed, f)
        header = "created_us,yes_price,count,taker_side,is_block"
        trades = lambda m: os.path.join(out, "trades", f"{m.ticker}.csv.gz")
        os.remove(trades(no_file))
        write_gz(trades(empty), header, [])
        # One trade every 7 s: most events find nobody to trade with within 1 s.
        write_gz(trades(sparse), header,
                 make_trades(sparse, follow(1_000, 0.005), 7_000, 1)
                 + [(1, "0.5", "1", "yes", "false"), (sparse.close * 1000 - 5, "0.5", "1", "no", "true")])
        hour = datetime.datetime.fromtimestamp(no_index.hour / 1000, datetime.timezone.utc)
        os.remove(os.path.join(out, "index", hour.strftime("%Y%m%dT%H") + ".csv.gz"))

        data = lag.analyse(out, "train", draws=100)
        counts, lists = data["counts"], data["markets_affected"]
        self.assertEqual(counts["scheduled"], 8)
        self.assertEqual(counts["analysed"], 6)
        self.assertEqual(lists["not_listed"], [unlisted.close // 1000])
        self.assertEqual(lists["no_trade_file"], [no_file.ticker])
        self.assertEqual(lists["no_trades"], [empty.ticker])
        self.assertEqual(lists["no_q_at_all"], [no_index.ticker])
        self.assertEqual(set(lists["no_events"]), {no_index.ticker, quiet.ticker})
        self.assertEqual(counts["q_undefined_grid_points"]["no_index_value"], 856)
        self.assertEqual(counts["block_trades_excluded"], 1)
        self.assertEqual(counts["trades_outside_window"], 1)
        self.assertEqual(counts["unknown_result"], 1)
        self.assertGreater(counts["m1_events_without_a_price_5s_before"], 0)
        r = m2(data, 250)
        self.assertGreater(r["no_entry"], 0)
        self.assertGreater(r["settlement_unknown"], 0)
        self.assertEqual(r["signals"], r["filled"] + r["no_entry"])
        self.assertEqual(r["signals"], data["results"]["all"]["events"])

    def test_command_line_is_deterministic_and_warns_on_test_half(self):
        out = folder()
        markets = [copy.copy(m) for m in build_markets(2, 1, seed=10)]
        markets[1].half = "test"
        write_dataset(out, markets, follow(1_000, 0.005), gap_ms=200)
        texts = []
        for name in ("a.json", "b.json"):
            stdout, stderr = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                lag.main([out, "--half", "test", "--json", os.path.join(out, name)])
            self.assertIn("examined once", stderr.getvalue())
            self.assertIn("Primary", stdout.getvalue())
            with open(os.path.join(out, name)) as f:
                texts.append((stdout.getvalue(), f.read()))
        self.assertEqual(*texts)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            lag.main([out, "--half", "train", "--shift-ms", "-1"])


if __name__ == "__main__":
    unittest.main()

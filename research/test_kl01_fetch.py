"""Offline tests for kl01_fetch.py: a fake server on localhost and a fake `hft`."""

import json
import os
import shutil
import sys
import tempfile
import threading
import unittest
import urllib.parse
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import kl01_fetch as k

CLOSE = 1795482000 + 1800  # any close on a half hour


def iso(us):
    t = datetime.fromtimestamp(us // 1_000_000, timezone.utc)
    return t.strftime("%Y-%m-%dT%H:%M:%S") + f".{us % 1_000_000:06d}Z"


def trade(tid, us, block=False):
    return {"trade_id": tid, "created_time": iso(us), "yes_price_dollars": "0.5100",
            "count_fp": "3.00", "taker_side": "yes", "is_block_trade": block}


class Server:
    """Answers from a script: each entry is (status, dict) or "cut"."""

    def __init__(self):
        self.script, self.seen = [], []
        owner = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                url = urllib.parse.urlparse(self.path)
                owner.seen.append((url.path, dict(urllib.parse.parse_qsl(url.query))))
                step = owner.script.pop(0) if owner.script else (500, {})
                if step == "cut":
                    self.send_response(200)
                    self.send_header("Content-Length", "1000")
                    self.end_headers()
                    self.wfile.write(b'{"trades": [')
                    self.close_connection = True
                    return
                body = json.dumps(step[1]).encode()
                self.send_response(step[0])
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_):
                pass

        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.httpd.server_port}"

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()


class Tests(unittest.TestCase):
    def setUp(self):
        self.out = tempfile.mkdtemp()
        self.server = Server()
        self.sleeps = []
        self.client = k.Client(self.out, api=self.server.url, sleep=self.sleeps.append, tries=3)
        self.market = {"ticker": "T", "close": CLOSE}
        self.path = os.path.join(self.out, "trades", "T.csv.gz")

    def tearDown(self):
        self.server.close()
        shutil.rmtree(self.out)

    def test_sample_matches_the_ticket(self):
        s = k.sample()
        self.assertEqual(len(s), 432)
        self.assertEqual(len({k.hour_of(x["close"]) for x in s}), 144)
        self.assertEqual(sum(x["half"] == "train" for x in s), 216)
        hours = lambda day: sorted({datetime.fromtimestamp(k.hour_of(x["close"]), timezone.utc).hour
                                    for x in s if x["day"] == day})
        self.assertEqual(hours("2026-11-24"), [8, 17, 21, 22])
        self.assertEqual(hours("2026-12-29"), [7, 9, 12, 22])

    def test_paging_overlap_window_and_order(self):
        us, lo = CLOSE * 1_000_000, (CLOSE - 180) * 1_000_000
        first = [trade("late", us), trade("c", us - 1), trade("b", lo + 5)]
        second = [trade("b", lo + 5), trade("a", lo + 5, block=True), trade("z", lo), trade("early", lo - 1)]
        self.server.script = [(200, {"trades": first, "cursor": "p2"}), (200, {"trades": second, "cursor": ""})]
        k.fetch_trades(self.client, self.market)
        rows = k.read_csv_gz(self.path)
        self.assertEqual([r[0] for r in rows], [str(lo), str(lo + 5), str(lo + 5), str(us - 1)])
        self.assertEqual([r[4] for r in rows], ["0", "1", "0", "0"])  # ties: by trade id
        self.assertEqual(rows[0][1:4], ["0.5100", "3.00", "yes"])
        self.assertEqual(self.server.seen[1][1]["cursor"], "p2")
        meta = k.read_json(os.path.join(self.out, "meta", "trades", "T.csv.gz.json"))
        self.assertEqual((meta["rows"], meta["repeated_trades_dropped"]), (4, 1))

    def test_429_backs_off_and_slows_down(self):
        self.server.script = [(429, {}), (429, {}), (200, {"trades": []})]
        k.fetch_trades(self.client, self.market)
        self.assertIn(2.0, self.sleeps)
        self.assertIn(4.0, self.sleeps)
        self.assertGreater(self.client.interval, k.START_INTERVAL)
        with open(os.path.join(self.out, "requests.log")) as f:
            self.assertEqual([line.split()[-1] for line in f], ["429", "429", "200"])

    def test_rate_never_above_four_per_second(self):
        self.assertEqual(k.Client(self.out, interval=0.01).interval, 0.25)

    def test_cut_off_page_is_retried(self):
        self.server.script = ["cut", (200, {"trades": [trade("a", CLOSE * 1_000_000 - 1)]})]
        k.fetch_trades(self.client, self.market)
        self.assertEqual(len(k.read_csv_gz(self.path)), 1)

    def test_failure_part_way_leaves_no_file_and_resume_works(self):
        page = {"trades": [trade("b", CLOSE * 1_000_000 - 1)], "cursor": "p2"}
        self.server.script = [(200, page), "cut", "cut", "cut"]
        with self.assertRaises(k.FetchError):
            k.fetch_trades(self.client, self.market)
        self.assertFalse(os.path.exists(self.path))
        self.server.script = [(200, page), (200, {"trades": [trade("a", CLOSE * 1_000_000 - 2)]})]
        k.fetch_trades(self.client, self.market)
        self.assertEqual(len(k.read_csv_gz(self.path)), 2)
        asked = len(self.server.seen)
        k.fetch_trades(self.client, self.market)  # finished: no request
        self.assertEqual(len(self.server.seen), asked)

    def test_no_trades(self):
        self.server.script = [(200, {"trades": [], "cursor": ""})]
        k.fetch_trades(self.client, self.market)
        self.assertEqual(k.read_csv_gz(self.path), [])
        self.assertTrue(k.finished(self.out, "trades/T.csv.gz"))

    def fake_hft(self, body):
        path = os.path.join(self.out, "fake-hft")
        with open(path, "w") as f:
            f.write(f"#!{sys.executable}\nimport json, os, sys\n{body}\n")
        os.chmod(path, 0o755)
        self.client.hft, self.client.hft_cwd = path, self.out
        self.client.index_interval = 0

    def test_index_retries_a_taken_log_name_and_a_429(self):
        self.fake_hft(
            "n = len(open('n').read()) if os.path.exists('n') else 0\n"
            "open('n', 'a').write('x')\n"
            "if n == 0: sys.exit('File exists')\n"
            "if n == 1: print('HTTP 429', file=sys.stderr); print('{}'); sys.exit()\n"
            "print(json.dumps({'data': {'payload': [{'time': 5, 'value': '1.50'}]}}))")
        self.assertEqual(self.client.index_hour(3600), [[5, "1.50"]])

    def test_final_average_rounds_half_up(self):
        values = {s * 1000: "1.00" for s in range(CLOSE - 60, CLOSE)}
        values[(CLOSE - 1) * 1000] = "1.30"  # mean 1.005
        self.assertEqual(str(k.final_average(values, CLOSE)), "1.01")
        del values[(CLOSE - 60) * 1000]
        self.assertIsNone(k.final_average(values, CLOSE))

    def test_one_day_end_to_end(self):
        day = [s for s in k.sample() if s["day"] == "2026-11-24"]
        hours = sorted({k.hour_of(s["close"]) for s in day})
        self.fake_hft(
            "from datetime import datetime\n"
            "stamp = sys.argv[2].split('timestamp=')[1].replace('Z', '+00:00')\n"
            "t = int(datetime.fromisoformat(stamp).timestamp()) * 1000\n"
            "print(json.dumps({'data': {'payload': [{'time': t + i * 200, 'value': '7.00'}"
            " for i in range(18000)]}}))")
        for start in hours:
            markets = [{"ticker": f"M{c}", "open_time": iso((c - 900) * 1_000_000), "close_time": iso(c * 1_000_000),
                        "floor_strike": 6.5, "expiration_value": "7.00", "result": "yes", "status": "finalized"}
                       for c in (start + 3600, start + 2700, start + 1800, start + 900)]
            self.server.script.append((200, {"markets": markets, "cursor": ""}))
            self.server.script += [(200, {"trades": []})] * 3
        self.client.interval = 0
        manifest = k.run(self.client, days=1)
        self.assertEqual((manifest["markets_found"], manifest["index_files"], manifest["trade_files"]), (12, 4, 12))
        self.assertEqual(manifest["final_average_check"]["matches"], 12)
        self.assertEqual(manifest["failures_this_run"], [])
        self.assertEqual(k.read_json(os.path.join(self.out, "markets.json"))[0]["strike"], "6.5")


if __name__ == "__main__":
    unittest.main()

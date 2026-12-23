"""Synthetic fixtures for offline capture checks. No network or credentials."""
import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from decimal import Decimal
from pathlib import Path

from brti_capture import align, index_rows, messages, quotes
from brti_history import compare
from brti_response import pairs


class CaptureTest(unittest.TestCase):
    def test_delta_and_local_order(self):
        snapshot = {"type": "orderbook_snapshot", "msg": {
            "market_ticker": "T", "yes_dollars_fp": [["0.50", "2.00"], ["0.49", "1.00"]],
            "no_dollars_fp": [["0.48", "5.00"]]}}
        remove = {"type": "orderbook_delta", "msg": {
            "market_ticker": "T", "price_dollars": "0.50", "side": "yes", "delta_fp": "-2.00"}}
        rows = [{"local_ns": t} for t in (1, 3, 4)]
        align(rows, quotes([(2, snapshot), (3, remove)], "T"))
        self.assertIsNone(rows[0]["bid"])
        self.assertEqual(rows[1]["bid"], Decimal("0.50"))  # tie excludes the removal
        self.assertEqual(rows[2]["bid"], Decimal("0.49"))
        self.assertEqual(rows[2]["ask"], Decimal("0.52"))
        with self.assertRaisesRegex(ValueError, "invalid delta"):
            list(quotes([(2, snapshot), (3, remove), (4, remove)], "T"))

    def test_missing_sequence_and_unfinished_session(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "feed.log"
            def line(ts, kind, data):
                return json.dumps(dict(ts=ts, kind=kind, data=data)) + "\n"
            start = line(1, "start", {"ticker": "T", "version": 1})
            ack = line(2, "ws_in", json.dumps({"type": "subscribed", "msg": {"channel": "c", "sid": 1}}))
            for seq, reason in [(1, "unfinished"), (2, "expected sid")]:
                path.write_text(start + ack + line(3, "ws_in", json.dumps({"type": "data", "sid": 1, "seq": seq})))
                with self.assertRaisesRegex(ValueError, reason):
                    list(messages(path, "c", "T"))

    def test_clock_offsets_and_silent_index(self):
        def tick(t):
            raw = json.dumps({"id": "BRTI", "time": t, "value": "50000.01"})
            return t * 1_000_000, dict(type="cfbenchmarks_value", sending_ts_ms=t+72,
                                       msg=dict(index_id="BRTI", received_at=t+70, data=raw))
        row = next(index_rows([tick(1000)]))
        self.assertEqual(row["source_to_received_ms"], 70)
        self.assertEqual(row["received_to_send_ms"], 2)
        self.assertEqual(row["local_minus_send_ms"], -72)
        with self.assertRaisesRegex(ValueError, "time gap"):
            list(index_rows([tick(1000), tick(3000)]))

    def test_projection_and_stale_quote_exclusion(self):
        a = dict(source_ms=841000, local_ns=1_000_000_000, book_ns=900_000_000,
                 bid="0.31", ask="0.33", running="100", price="100", count=1)
        b = dict(a, source_ms=842000, local_ns=2_000_000_000, book_ns=1_900_000_000,
                 price="200", running="150", count=2)
        self.assertEqual(list(pairs([a, b], 900000))[0][0], 100)
        b["book_ns"] = 500_000_000
        self.assertEqual(list(pairs([a, b], 900000)), [])

    def test_half_open_history_and_missing_second(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            market = dict(ticker="KXBTC15M-TEST", close_time="1970-01-01T00:15:00Z",
                          expiration_value="101.00")
            (directory / "settled.json").write_text(json.dumps({"markets": [market]}))
            ticks = [dict(time=t*1000, value="100") for t in range(841, 900)]
            ticks += [dict(time=840000, value="160"), dict(time=900000, value="800"),
                      dict(time=855200, value="900")]
            path = directory / "history.json"
            path.write_text(json.dumps({"data": {"payload": ticks}}))
            with redirect_stdout(io.StringIO()) as out:
                compare(directory)
                self.assertIn("1/1 exact", out.getvalue())
                path.write_text(json.dumps({"data": {"payload": ticks[1:]}}))
                with self.assertRaisesRegex(ValueError, "no complete"):
                    compare(directory)


if __name__ == "__main__":
    unittest.main()

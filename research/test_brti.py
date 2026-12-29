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

    def minute(self):
        return [dict(source_ms=840000+i*1000, local_ns=(i+1)*10**9,
                     book_ns=(i+1)*10**9-10**6, bid="0.31", ask="0.33",
                     price="100" if i else "160", running="100", count=i)
                for i in range(60)]

    def test_projection_includes_open_and_excludes_close(self):
        rows = self.minute()
        rows.append(dict(rows[-1], source_ms=900000, price="900"))
        self.assertEqual([p for p, *_ in pairs(rows, 900000)], [101]*58)
        rows[2]["price"] = "220"
        rows[2]["book_ns"] = 1
        result = list(pairs(rows, 900000))
        self.assertEqual(len(result), 56)
        self.assertEqual(result[0][0], 103)  # stale quote, still a valid index price

    def test_future_price_cannot_change_signal(self):
        rows = self.minute()
        rows[2]["price"] = "220"
        rows[-1]["price"] = "800"
        values = [p for p, *_ in pairs(rows, 900000)]
        self.assertEqual(values, [101, 217] + [103]*56)

    def test_bad_projection_inputs(self):
        rows = self.minute()
        for bad in [rows[1:], rows[:-1], rows[:7]+rows[8:], rows[:7]+rows[6:],
                    rows[:8]+[dict(rows[8], local_ns=1)]+rows[9:]]:
            with self.assertRaises(ValueError):
                list(pairs(bad, 900000))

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

"""Synthetic fixtures for offline capture checks. No network or credentials."""
import csv
import gzip
import io
import json
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from decimal import Decimal
from pathlib import Path

from brti_capture import align, index_rows, messages, quotes, report
from brti_history import compare
from brti_response import describe, pairs


def capture_logs(book_quiet=range(10, 40), book_seqs=None, ok=True, book_end=None, heartbeats=True):
    """A synthetic one-minute capture as text. Index tick i arrives at 1000+i
    seconds; the book changes 1 ms before each tick except those in book_quiet.
    Both subscribe at 999 s and end at 1061 s. As Kalshi does, the book gets a
    Ping after each 10 s without data, and here one after the last tick."""
    def line(ts, kind, data):
        return json.dumps(dict(ts=ts, kind=kind, data=data)) + "\n"

    def log(channel, frames, end, ok=True, heartbeats=False):
        heard = 999 * 10**9
        text = line(1, "start", {"version": 1, "ticker": "T"}) + line(heard, "ws_out", "subscribe")
        text += line(heard, "ws_in", json.dumps({"type": "subscribed", "msg": {"channel": channel, "sid": 1}}))
        for ts, frame in frames + [(end, None)]:
            while heartbeats and ts - heard > 10 * 10**9:
                heard += 10 * 10**9
                text += line(heard, "ws_ping", 9)
            if frame:
                text += line(ts, "ws_in", json.dumps(frame))
                heard = ts
        if heartbeats and end > 1060 * 10**9:
            text += line(end - 10**8, "ws_ping", 9)
        return text + line(end, "capture_end", {"ok": ok})

    end = 1061 * 10**9
    ticks, books = [], []
    for i in range(61):
        at, source = (1000 + i) * 10**9, 840000 + i * 1000
        raw = json.dumps({"id": "BRTI", "time": source, "value": "100" if i else "160"})
        ticks.append((at, dict(type="cfbenchmarks_value", sid=1, seq=i + 1, sending_ts_ms=source,
                               msg=dict(index_id="BRTI", received_at=source, data=raw))))
        if i == 0:
            books.append((at - 10**6, dict(type="orderbook_snapshot", msg=dict(
                market_ticker="T", yes_dollars_fp=[["0.31", "5"]], no_dollars_fp=[["0.67", "5"]]))))
        elif i not in book_quiet:
            books.append((at - 10**6, dict(type="orderbook_delta", msg=dict(
                market_ticker="T", price_dollars="0.20", side="yes", delta_fp="1"))))
    for n, (_, frame) in enumerate(books, 1):
        frame.update(sid=1, seq=n)
    for n, seq in (book_seqs or {}).items():
        books[n][1]["seq"] = seq
    if book_end:
        books = [b for b in books if b[0] < book_end]
    return {"book": log("orderbook_delta", books, book_end or end, ok, heartbeats),
            "brti": log("cfbenchmarks_value", ticks, end)}


def write_capture(directory, logs, suffix=".log.gz"):
    for feed, text in logs.items():
        data = text.encode()
        (directory / (feed + suffix)).write_bytes(gzip.compress(data) if suffix.endswith(".gz") else data)


def run_report(directory):
    """Return the printed lines and the CSV text."""
    output = directory / "aligned.csv"
    output.unlink(missing_ok=True)
    with redirect_stdout(io.StringIO()) as out:
        report(directory, output)
    return out.getvalue(), output.read_text()


def table(text):
    header, *rows = [line.split() for line in text.splitlines()[1:]]
    # "1000 ms" splits in two; join it back.
    return [dict(zip(header, [" ".join(r[:len(r) - len(header) + 1])] + r[len(r) - len(header) + 1:]))
            for r in rows]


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
        result = list(pairs(rows, 900000, 10**9))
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

    def test_compressed_and_plain_captures_give_identical_results(self):
        with tempfile.TemporaryDirectory() as tmp:
            results = []
            for suffix in (".log", ".log.gz"):
                directory = Path(tmp) / suffix[1:]
                directory.mkdir()
                write_capture(directory, capture_logs(), suffix)
                results.append(run_report(directory))
            self.assertEqual(*results)
            self.assertIn("61 index ticks, 31 book frames", results[0][0])

    def test_damaged_gzip_is_rejected_by_name(self):
        for feed in ("book", "brti"):
            data = gzip.compress(capture_logs()[feed].encode())
            damaged = {
                "cut mid-stream": data[:len(data) // 2],
                "no trailer": data[:-8],
                "bad checksum": data[:-8] + bytes([data[-8] ^ 1]) + data[-7:],
                "bad body": data[:20] + bytes(20) + data[40:],
                "empty file": b"",
            }
            for name, content in damaged.items():
                with self.subTest(feed=feed, damage=name), tempfile.TemporaryDirectory() as tmp:
                    directory = Path(tmp)
                    write_capture(directory, capture_logs())
                    (directory / f"{feed}.log.gz").write_bytes(content)
                    with redirect_stdout(io.StringIO()) as out:
                        with self.assertRaisesRegex(ValueError, f"{feed}.log.gz"):
                            report(directory, directory / "aligned.csv")
                    self.assertEqual(out.getvalue(), "")
                    self.assertFalse((directory / "aligned.csv").exists())

    def test_both_or_neither_file(self):
        for feed in ("book", "brti"):
            with self.subTest(feed=feed), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                write_capture(directory, capture_logs())
                (directory / f"{feed}.log").write_text(capture_logs()[feed])
                with self.assertRaisesRegex(ValueError, f"both {feed}.log and"):
                    report(directory, None)
                (directory / f"{feed}.log").unlink()
                (directory / f"{feed}.log.gz").unlink()
                with self.assertRaisesRegex(ValueError, f"neither {feed}.log nor"):
                    report(directory, None)

    def test_quiet_book_is_kept_without_an_age_limit(self):
        # The book is unchanged for 30 s: ticks 10..39 see the change made just
        # before tick 9. At 1 s, ticks 10..39 are stale, which removes the pairs
        # starting at ticks 9..39: 31 of the 58 (starting ticks 1..58).
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            write_capture(directory, capture_logs())
            run_report(directory)
            with (directory / "aligned.csv").open(newline="") as f:
                rows = list(csv.DictReader(f))
            self.assertEqual(len(list(pairs(rows, 900000))), 58)
            self.assertEqual(len(list(pairs(rows, 900000, 10**9))), 27)

    def test_side_by_side_rows(self):
        # Ages at ticks 9..39 are 1 ms, 1001 ms, ... 30001 ms; all others 1 ms.
        rows = self.minute()
        for i in range(10, 40):
            rows[i]["book_ns"] = rows[9]["book_ns"]
        def run(*extra):
            with redirect_stdout(io.StringIO()) as out:
                describe(iter(rows), 900000, Decimal("50"), *extra)
            return table(out.getvalue())
        unlimited, one_second = run()
        self.assertEqual([unlimited[k] for k in ("limit", "eligible", "ties", "excluded")],
                         ["none", "58", "0", "0"])
        # 59 distinct quotes (ticks 1..59), 30 of them older than 1 ms: 1001..30001.
        self.assertEqual((unlimited["age_median_ms"], unlimited["age_max_ms"]), ("1001.0", "30001.0"))
        self.assertEqual([one_second[k] for k in ("limit", "eligible", "excluded", "age_max_ms")],
                         ["1000 ms", "27", "31", "1.0"])
        third = run(5001)[2]
        # Ticks 10..14 are within 5001 ms, so pairs starting at 14..39 drop out.
        self.assertEqual([third[k] for k in ("limit", "eligible", "excluded", "age_max_ms")],
                         ["5001 ms", "32", "26", "5001.0"])
        rows = [dict(r, ask="") for r in self.minute()]
        self.assertEqual({r["mean_cents"] for r in run()}, {"-"})

    def test_command_line_extra_row(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "aligned.csv"
            rows = self.minute()
            with path.open("w", newline="") as f:
                writer = csv.DictWriter(f, fieldnames=list(rows[0]))
                writer.writeheader()
                writer.writerows(rows)
            script = Path(__file__).with_name("brti_response.py")
            command = [sys.executable, "-B", str(script), str(path), "900000", "50"]
            run = lambda *extra: subprocess.run(command + list(extra), capture_output=True, text=True)
            self.assertEqual(len(table(run().stdout)), 2)
            self.assertEqual(len(table(run("--max-quote-age-ms", "5000").stdout)), 3)
            self.assertNotEqual(run("--max-quote-age-ms", "0").returncode, 0)

    def test_unusable_quotes_are_excluded_at_any_age(self):
        bad = {"no quote yet": dict(book_ns="", bid="", ask=""), "no ask": dict(ask=""),
               "no bid": dict(bid=""), "crossed": dict(bid="0.34"), "locked": dict(bid="0.33")}
        for name, change in bad.items():
            for limit in (None, 10**9, 60 * 10**9):
                rows = self.minute()
                rows[20].update(change)
                with self.subTest(name=name, limit=limit):
                    self.assertEqual(len(list(pairs(rows, 900000, limit))), 56)

    def test_gap_or_failed_capture_is_rejected_before_output(self):
        for logs, reason in [(capture_logs(book_seqs={5: 7}), "expected sid"),
                             (capture_logs(ok=False), "failed capture")]:
            with self.subTest(reason), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                write_capture(directory, logs)
                with self.assertRaisesRegex(ValueError, reason):
                    report(directory, directory / "aligned.csv")
                self.assertFalse((directory / "aligned.csv").exists())

    def test_no_quote_after_the_book_capture_ended(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            write_capture(directory, capture_logs(book_quiet=(), book_end=1050 * 10**9))
            _, text = run_report(directory)
            rows = list(csv.DictReader(io.StringIO(text)))
            self.assertEqual([bool(r["bid"]) for r in rows], [True] * 50 + [False] * 11)

    def rewrite_book(self, directory, frames, end, pings=()):
        """Replace the book log: subscribed at 999 s, then the given times in seconds."""
        lines = capture_logs()["book"].splitlines()
        start, ack, snapshot = json.loads(lines[0]), json.loads(lines[2]), json.loads(lines[3])
        events = [start, dict(ts=999 * 10**9, kind="ws_out", data="subscribe"), ack]
        for n, at in enumerate(frames):
            frame = json.loads(snapshot["data"])
            frame["seq"] = n + 1
            events.append(dict(ts=int(at * 10**9), kind="ws_in", data=json.dumps(frame)))
        events += [dict(ts=int(at * 10**9), kind="ws_ping", data=9) for at in pings]
        events.sort(key=lambda e: e["ts"])
        events.append(dict(ts=int(end * 10**9), kind="capture_end", data={"ok": True}))
        write_capture(directory, {"book": "".join(json.dumps(e) + "\n" for e in events)})

    def test_book_silence_over_the_limit_is_rejected(self):
        # 20 s of silence: before the first frame, between frames, at the end.
        cases = {"start": ([1019, 1030], 1031, []), "middle": ([1000, 1020], 1026, [1025]),
                 "end": ([1000], 1020, [])}
        for name, (frames, end, pings) in cases.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                write_capture(directory, capture_logs())
                self.rewrite_book(directory, frames, end, pings)
                with self.assertRaisesRegex(ValueError, r"book.log.gz: book silent for 20.000 s"):
                    report(directory, directory / "aligned.csv")
                self.assertFalse((directory / "aligned.csv").exists())

    def test_silence_exactly_at_the_limit_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            write_capture(directory, capture_logs())
            self.rewrite_book(directory, [1000, 1015], 1030)
            self.assertIn("longest book silence 15.000 s", run_report(directory)[0])
            self.rewrite_book(directory, [1000, 1015.000001], 1030)
            with self.assertRaisesRegex(ValueError, "book silent for 15.000 s"):
                report(directory, None)

    def test_old_capture_without_pings(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            write_capture(directory, capture_logs(heartbeats=False))
            with self.assertRaisesRegex(ValueError, "31.000 s.*liveness cannot be shown"):
                report(directory, None)
            write_capture(directory, capture_logs(book_quiet=(), heartbeats=False))
            self.assertIn("longest book silence 1.001 s", run_report(directory)[0])

    def test_quotes_are_blank_after_the_last_book_frame_or_ping(self):
        # Last frame at 1040 s; the capture runs on to 1050 s without a sound.
        for pings, kept in (([], 41), ([1045], 46)):
            with self.subTest(pings=pings), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                write_capture(directory, capture_logs())
                self.rewrite_book(directory, [999.5, 1012, 1025, 1040], 1050, pings)
                rows = list(csv.DictReader(io.StringIO(run_report(directory)[1])))
                # A tick at the very instant of the frame or Ping is still confirmed.
                self.assertEqual([bool(r["bid"]) for r in rows], [True] * kept + [False] * (61 - kept))

    def test_pings_change_neither_sequence_nor_book(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            write_capture(directory, capture_logs(book_quiet=()))
            plain = run_report(directory)[1]
            lines = []
            for text in capture_logs(book_quiet=())["book"].splitlines():
                lines.append(text)
                event = json.loads(text)
                if event["kind"] != "capture_end":
                    lines.append(json.dumps(dict(ts=max(event["ts"], 999 * 10**9), kind="ws_ping", data=9)))
            write_capture(directory, {"book": "\n".join(lines) + "\n"})
            self.assertEqual(run_report(directory)[1], plain)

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

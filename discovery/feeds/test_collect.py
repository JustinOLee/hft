"""Offline tests. Inputs are made up, and any network use fails."""

import contextlib
import io
import json
import pathlib
import socket
import sys
import tempfile
import unittest
import urllib.request
from unittest import mock

from discovery.feeds import collect

HERE = pathlib.Path(__file__).parent
ARXIV = (HERE / "made_up_arxiv.xml").read_bytes()
HN = (HERE / "made_up_hn.json").read_bytes()
NOW = "2000-02-01T00:00:00Z"
LATER = "2000-03-01T00:00:00Z"
_offline = False


class NetworkUsed(Exception):
    pass


def _audit(event, _):
    # An audit hook sees sockets however they are made. It cannot be removed,
    # so it only acts while this module's tests run.
    if _offline and (event.startswith("socket.") or event == "urllib.Request"):
        raise NetworkUsed(event)


sys.addaudithook(_audit)


def setUpModule():
    global _offline
    _offline = True


def tearDownModule():
    global _offline
    _offline = False


def records(log):
    return [json.loads(line) for line in log.splitlines()]


def story(number, **changes):
    return {"id": number, "type": "story", "time": 946782245,
            "title": f"Made up {number}", "url": f"https://example.com/{number}"} | changes


def encode(value):
    return json.dumps(value).encode()


def feed(entry_id="http://arxiv.org/abs/0000.00009v1", title="Made up",
         published="2000-01-02T03:04:05Z", prolog=""):
    return (f'{prolog}<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>{entry_id}</id>'
            f"<published>{published}</published><title>{title}</title></entry></feed>")


class CommandCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = pathlib.Path(directory.name)
        self.log = self.directory / "new/ideas.jsonl"

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = collect.main([*args, "--log", str(self.log)])
        return code, out.getvalue() + err.getvalue()

    def collect_bytes(self, source, data):
        path = self.directory / "input"
        path.write_bytes(data)
        return self.run_main(source, "--from", str(path))


class NetworkGuard(unittest.TestCase):
    def test_network_use_fails(self):
        for attempt in (socket.socket,
                        lambda: socket.getaddrinfo("example.com", 443),
                        lambda: urllib.request.urlopen("https://example.com")):
            with self.assertRaises(NetworkUsed):
                attempt()


class Parsing(unittest.TestCase):
    def test_arxiv_sample(self):
        first, second = collect.parse("arxiv", ARXIV)
        self.assertEqual(first, {
            "source": "arxiv", "id": "0000.00001",
            "link": "https://arxiv.org/abs/0000.00001",
            "title": "Made up: queue position in an imaginary prediction market",
            "published": "2000-01-02T03:04:05Z"})
        self.assertEqual(second["title"], "Made up: fees & fills")
        self.assertEqual(second["published"], "2000-01-03T05:00:00Z")

    def test_hn_sample(self):
        first, second = collect.parse("hn", HN)
        self.assertEqual(first, {
            "source": "hn", "id": "1", "link": "https://example.com/replay",
            "title": "Made up: replaying a feed & its gaps",
            "published": "2000-01-02T03:04:05Z"})
        self.assertEqual(second["link"], "https://news.ycombinator.com/item?id=2")

    def test_cap(self):
        items = collect.parse("hn", encode([story(n) for n in range(1, 31)]))
        self.assertEqual([item["id"] for item in items], [str(n) for n in range(1, 21)])
        entries = "".join(
            f"<entry><id>http://arxiv.org/abs/0000.{n:05}v1</id><title>Made up</title>"
            "<published>2000-01-02T03:04:05Z</published></entry>" for n in range(30))
        data = f'<feed xmlns="http://www.w3.org/2005/Atom">{entries}</feed>'.encode()
        self.assertEqual(len(collect.parse("arxiv", data)), 20)


class Merging(CommandCase):
    def test_rerun_adds_no_duplicates(self):
        self.assertEqual(self.collect_bytes("arxiv", ARXIV), (0, "added 2 of 2 items\n"))
        before = self.log.read_bytes()
        self.assertEqual(self.collect_bytes("arxiv", ARXIV), (0, "added 0 of 2 items\n"))
        self.assertEqual(self.log.read_bytes(), before)
        self.assertEqual(sorted(p.name for p in self.log.parent.iterdir()), ["ideas.jsonl"])

    def test_record_fields(self):
        log = collect.merge(b"", collect.parse("hn", HN), NOW)
        self.assertEqual(records(log)[0], collect.parse("hn", HN)[0] | {
            "collected": NOW, "finder": "feed", "agent_minutes": None,
            "user_minutes": None, "verdict": "new", "reason": "", "outcome": ""})

    def test_kept_verdict(self):
        items = collect.parse("hn", encode([story(1)]))
        record = records(collect.merge(b"", items, NOW))[0]
        record |= {"verdict": "park", "reason": "made up reason", "user_minutes": 3}
        edited = json.dumps(record, separators=(",", ":")).encode()  # no final newline
        self.assertEqual(collect.merge(edited, items, LATER), edited)
        changed = collect.parse("hn", encode([story(1, title="Retitled"), story(2)]))
        log = collect.merge(edited, changed, LATER)
        self.assertTrue(log.startswith(edited + b"\n"))
        self.assertEqual([r["verdict"] for r in records(log)], ["park", "new"])

    def test_hand_added_item(self):
        code, _ = self.run_main("add", "http://arxiv.org/pdf/0000.00001v1.pdf",
                                "--title", "Found by hand", "--finder", "user")
        self.assertEqual(code, 0)
        self.run_main("add", "https://news.ycombinator.com/item?id=1", "--title", "A thread")
        before = self.log.read_bytes()
        self.collect_bytes("arxiv", ARXIV)
        self.collect_bytes("hn", HN)
        log = self.log.read_bytes()
        self.assertTrue(log.startswith(before))
        self.assertEqual([(r["source"], r["finder"]) for r in records(log)], [
            ("hand", "user"), ("hand", "user"), ("arxiv", "feed"), ("hn", "feed")])

    def test_mixed_sources(self):
        items = collect.parse("arxiv", ARXIV) + collect.parse("hn", HN)
        log = collect.merge(b"", items, NOW)
        self.assertEqual(len(records(log)), 4)
        self.assertEqual(collect.merge(log, items, LATER), log)
        # The same number under another source is another item.
        other = items[2] | {"source": "made-up", "link": "https://example.com/other"}
        self.assertEqual(len(records(collect.merge(log, [other], LATER))), 5)
        # The same link from two sources is one item.
        linked = collect.parse("hn", encode(story(9, url=items[0]["link"])))
        self.assertEqual(collect.merge(log, linked, LATER), log)


class Refusals(CommandCase):
    def assert_refused(self, source, *inputs):
        for data in inputs:
            with self.subTest(source=source, data=data[:200]):
                code, message = self.collect_bytes(source, data)
                self.assertEqual(code, 1, message)
                self.assertIn("refused", message)
                self.assertEqual(self.log.read_bytes(), self.before)

    def setUp(self):
        super().setUp()
        self.log.parent.mkdir()
        self.before = collect.merge(b"", collect.parse("hn", HN), NOW)
        self.log.write_bytes(self.before)

    def test_malformed_input(self):
        self.assert_refused(
            "arxiv", b"", b"<feed", b"<html/>", ARXIV[:-10],
            b'<?xml version="1.0" encoding="nonsense"?><feed/>',
            feed("http://arxiv.org/api/errors#made_up").encode(),
            feed(published="yesterday").encode(),
            feed(published="2000-01-02T03:04:05").encode(),
            feed(title="").encode())
        self.assert_refused(
            "hn", b"", b"[", b"\xff", b'"text"', b'{"error": "made up"}',
            b"[" * 100_000, encode([story(5), {"type": "story"}]),
            encode([story(5), story(6, time="soon")]), encode(story(5, time=10**20)),
            encode(story(5, title=7)))

    def test_control_characters(self):
        self.assert_refused("arxiv", feed(title="a&#x85;b").encode(),
                            feed(title="a&#x202e;b").encode())
        self.assert_refused("hn", *(encode(story(5, title=f"a{c}b"))
                                    for c in ("\x1b", "\x00", "\x1c", "\u2028", "\u202e", "\ud800")))
        # html.unescape drops a reference to a control character instead.
        item = collect.parse("hn", encode(story(5, title="a&#x1b;b")))[0]
        self.assertEqual(item["title"], "ab")

    def test_doctype(self):
        bomb = feed(title="&b;", prolog='<!DOCTYPE feed [<!ENTITY a "aaaa">'
                                       '<!ENTITY b "&a;&a;&a;">]>')
        self.assert_refused(
            "arxiv", bomb.encode(), bomb.encode("utf-16"),
            feed(prolog="<!DOCTYPE feed>").encode())
        with self.assertRaisesRegex(ValueError, "DOCTYPE"):
            collect.parse("arxiv", bomb.encode("utf-16"))

    def test_oversized_input(self):
        padding = b" " * collect.MAX_BYTES
        self.assert_refused("hn", encode(story(5)) + padding)
        self.assert_refused("arxiv", ARXIV + padding)
        with self.assertRaisesRegex(ValueError, "too large"):
            collect.parse("hn", encode(story(5)) + padding)

    def test_non_web_links(self):
        links = ("javascript:alert(1)", "file:///etc/hosts", "ftp://example.com/a", "//example.com",
                 "example.com", "https://", "https://user:pw@example.com", "https://[bad",
                 "https://example.com:port", "https://example.com/a b",
                 "https://example.com/\n", "https://example.com/\x1b")
        self.assert_refused("hn", *(encode([story(5), story(6, url=link)]) for link in links))
        for link in links:
            with self.subTest(link=link):
                self.assertEqual(self.run_main("add", link, "--title", "Made up")[0], 1)
                self.assertEqual(self.log.read_bytes(), self.before)

    def test_bad_log_is_left_alone(self):
        for bad in (b"not json\n", b"[1]\n", b'{"source": "hn"}\n'):
            self.log.write_bytes(self.before + bad)
            self.assertEqual(self.collect_bytes("arxiv", ARXIV)[0], 1)
            self.assertEqual(self.log.read_bytes(), self.before + bad)

    def test_failed_rename_keeps_the_log(self):
        with mock.patch.object(collect.os, "replace", side_effect=OSError("made up")):
            self.assertEqual(self.collect_bytes("arxiv", ARXIV)[0], 1)
        self.assertEqual(self.log.read_bytes(), self.before)
        self.assertEqual([p.name for p in self.log.parent.iterdir()], ["ideas.jsonl"])


class Fetching(CommandCase):
    """The network call itself is replaced, so nothing is contacted."""

    def test_hn_reads_the_list_then_at_most_twenty_items(self):
        seen = []

        def fake(url):
            seen.append(url)
            if url.endswith("topstories.json"):
                return encode(list(range(1, 31)))
            return encode(story(int(url.rsplit("/", 1)[1].removesuffix(".json"))))

        with mock.patch.object(collect, "_get", fake):
            self.assertEqual(self.run_main("hn", "--fetch"), (0, "added 20 of 20 items\n"))
        self.assertEqual(len(seen), 21)
        self.assertTrue(all(url.startswith(collect.HN_URL) for url in seen))

    def test_arxiv_makes_one_request_and_files_need_none(self):
        with mock.patch.object(collect, "_get", return_value=ARXIV) as get:
            self.collect_bytes("arxiv", ARXIV)
            get.assert_not_called()
            self.run_main("arxiv", "--fetch")
            get.assert_called_once_with(collect.ARXIV_URL)

    def test_get_limits_size_and_time_and_names_no_one(self):
        response = mock.MagicMock()
        response.__enter__.return_value = io.BytesIO(b"x" * (collect.MAX_BYTES + 5))
        with mock.patch.object(urllib.request.OpenerDirector, "open",
                               return_value=response) as opened, \
                mock.patch.object(urllib.request, "Request") as request:
            with self.assertRaisesRegex(ValueError, "too large"):
                collect._get(collect.ARXIV_URL)
        self.assertEqual(opened.call_args.kwargs["timeout"], collect.TIMEOUT)
        self.assertEqual(request.call_args.kwargs["headers"], {"User-Agent": "idea-collector/1.0"})


if __name__ == "__main__":
    unittest.main()

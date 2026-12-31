#!/usr/bin/env python3
"""Collect research ideas from free official feeds into one log.

    python3 discovery/feeds/collect.py arxiv --from FILE
    python3 discovery/feeds/collect.py hn --from FILE
    python3 discovery/feeds/collect.py arxiv --fetch        # opt-in network use
    python3 discovery/feeds/collect.py add LINK --title TEXT --finder user

The log is data/discovery/ideas.jsonl (ignored by Git; --log changes it), one
JSON object per line. Review it by editing verdict (new, reject, park,
investigate), reason, outcome and the two minutes fields. Collecting only
appends lines, so edits are kept. Do not edit while a collection is running.

Sources: arXiv API (https://info.arxiv.org/help/api/user-manual.html; terms
https://info.arxiv.org/help/api/tou.html allow one request every 3 seconds on
one connection) and the official Hacker News API
(https://github.com/HackerNews/API). An "hn" input file is one item object or
a list of them. Everything read from a feed is untrusted data.
"""

import argparse
import datetime
import html
import http.client
import json
import os
import pathlib
import re
import sys
import tempfile
import unicodedata
import urllib.parse
import urllib.request
import xml.etree.ElementTree
import xml.parsers.expat

DEFAULT_LOG = pathlib.Path(__file__).resolve().parents[2] / "data/discovery/ideas.jsonl"
CAP = 20  # items per source per run
MAX_BYTES = 2_000_000
TIMEOUT = 30  # seconds per network operation
USER_AGENT = "idea-collector/1.0"
ARXIV_URL = "https://export.arxiv.org/api/query?" + urllib.parse.urlencode({
    "search_query": 'cat:q-fin.TR OR abs:"prediction market"',
    "sortBy": "submittedDate",
    "sortOrder": "descending",
    "max_results": CAP,
})
HN_URL = "https://hacker-news.firebaseio.com/v0/"
ATOM = "{http://www.w3.org/2005/Atom}"
ARXIV_ID = r"(\d{4}\.\d{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})(?:v\d+)?"


def _title(text):
    """One line of plain text. Feeds wrap long titles, so join those first."""
    if not isinstance(text, str):
        raise ValueError("missing title")
    text = re.sub(r"[ \t\r\n]+", " ", text).strip()
    if not text or len(text) > 500:
        raise ValueError("empty or very long title")
    # Control, surrogate, line-separator and text-direction characters.
    if any(unicodedata.category(c) in ("Cc", "Cs", "Zl", "Zp")
           or "\u202a" <= c <= "\u202e" or "\u2066" <= c <= "\u2069" for c in text):
        raise ValueError("control character in title")
    return text


def _link(url):
    """Accept only a plain web address. It is recorded, never opened."""
    if (not isinstance(url, str) or len(url) > 2000 or not url.isprintable()
            or any(c.isspace() for c in url)):
        raise ValueError("bad link")
    parts = urllib.parse.urlsplit(url)
    parts.port  # raises ValueError for a bad port
    if parts.scheme not in ("http", "https") or not parts.hostname or "@" in parts.netloc:
        raise ValueError("not a plain web link")
    return url


def _time(moment):
    return moment.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _refuse_doctype(*_):
    raise ValueError("XML with a DOCTYPE is refused")


def _arxiv(data):
    # A first pass with expat sees a DOCTYPE in any encoding, before the
    # entities it could declare are ever expanded.
    scanner = xml.parsers.expat.ParserCreate()
    scanner.StartDoctypeDeclHandler = _refuse_doctype
    scanner.Parse(data, True)
    feed = xml.etree.ElementTree.fromstring(data)
    if feed.tag != ATOM + "feed":
        raise ValueError("not an Atom feed")
    for entry in feed.findall(ATOM + "entry"):
        # An API error arrives as an entry whose id is not a paper.
        match = re.fullmatch("https?://arxiv.org/abs/" + ARXIV_ID,
                             entry.findtext(ATOM + "id", "").strip())
        if not match:
            raise ValueError("entry is not an arXiv paper")
        published = datetime.datetime.fromisoformat(
            entry.findtext(ATOM + "published", "").strip())
        if published.tzinfo is None:
            raise ValueError("publication time has no zone")
        yield {
            "source": "arxiv",
            "id": match[1],
            "link": "https://arxiv.org/abs/" + match[1],
            "title": _title(entry.findtext(ATOM + "title")),
            "published": _time(published),
        }


def _hn_page(number):
    return f"https://news.ycombinator.com/item?id={number}"


def _hn(data):
    items = json.loads(data.decode("utf-8"))
    for item in items if isinstance(items, list) else [items]:
        if item is None:  # the API answers null for an item that does not exist
            continue
        if not isinstance(item, dict) or type(item.get("id")) is not int:
            raise ValueError("not a Hacker News item")
        if item.get("deleted") or item.get("dead"):
            continue
        if not isinstance(item.get("type"), str):
            raise ValueError("Hacker News item has no type")
        if item["type"] != "story":
            continue
        if type(item.get("time")) is not int:
            raise ValueError("Hacker News story has no time")
        title = item.get("title")
        yield {
            "source": "hn",
            "id": str(item["id"]),
            # Ask HN and similar stories have no url of their own.
            "link": _link(item.get("url") or _hn_page(item["id"])),
            "title": _title(html.unescape(title) if isinstance(title, str) else title),
            "published": _time(datetime.datetime.fromtimestamp(
                item["time"], datetime.timezone.utc)),
        }


def parse(source, data):
    """Return at most CAP items in feed order. Any bad item refuses the input."""
    if len(data) > MAX_BYTES:
        raise ValueError("input is too large")
    reader = {"arxiv": _arxiv, "hn": _hn}[source]
    try:
        return list(reader(data))[:CAP]
    except (xml.parsers.expat.ExpatError, xml.etree.ElementTree.ParseError,
            LookupError, OverflowError, OSError, RecursionError) as error:
        raise ValueError(f"malformed {source} input: {error}") from error


def hand_item(link, title):
    """An item someone found. An arXiv address is filed as the feed files it."""
    link = _link(link)
    match = re.fullmatch(
        r"https?://(?:www\.|export\.)?arxiv\.org/(?:abs|pdf)/" + ARXIV_ID + r"(?:\.pdf)?", link)
    if match:
        link = "https://arxiv.org/abs/" + match[1]
    return {"source": "hand", "id": link, "link": link,
            "title": _title(title), "published": None}


def _keys(record):
    """Everything that marks two records as the same item."""
    keys = {(record["source"], record["id"]), re.sub("^https?://", "", record["link"])}
    if record["source"] == "hn":
        keys.add(re.sub("^https?://", "", _hn_page(record["id"])))
    return keys


def merge(log, items, now, finder="feed"):
    """Return the log bytes with unseen items appended; old bytes are unchanged."""
    seen = set()
    for number, line in enumerate(log.split(b"\n"), 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line.decode("utf-8"))
            if not all(isinstance(record[key], str) for key in ("source", "id", "link")):
                raise TypeError
        except (ValueError, KeyError, TypeError, RecursionError):
            raise ValueError(f"log line {number} is not a valid record") from None
        seen |= _keys(record)
    added = []
    for item in items:
        if seen.isdisjoint(_keys(item)):
            seen |= _keys(item)
            record = item | {
                "collected": now, "finder": finder, "agent_minutes": None,
                "user_minutes": None, "verdict": "new", "reason": "", "outcome": ""}
            added.append(json.dumps(record, ensure_ascii=False).encode("utf-8") + b"\n")
    if not added:
        return log
    if log and not log.endswith(b"\n"):
        log += b"\n"
    return log + b"".join(added)


def _write(path, data):
    """Replace the log in one step, so a failure leaves the old one whole."""
    path.parent.mkdir(parents=True, exist_ok=True)
    handle, temporary = tempfile.mkstemp(dir=path.parent, prefix=path.name, suffix=".tmp")
    try:
        with os.fdopen(handle, "wb") as file:
            file.write(data)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    finally:
        pathlib.Path(temporary).unlink(missing_ok=True)


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_):
        return None  # only the fixed address is ever contacted


def _get(url):
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    opener = urllib.request.build_opener(_NoRedirect)
    with opener.open(request, timeout=TIMEOUT) as response:
        data = response.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise ValueError("response is too large")
    return data


def fetch(source):
    """Read a source's official address, one request at a time."""
    if source == "arxiv":
        return _get(ARXIV_URL)  # one request, so the 3 second rule is met
    numbers = json.loads(_get(HN_URL + "topstories.json"))
    if not isinstance(numbers, list) or any(type(n) is not int for n in numbers):
        raise ValueError("unexpected story list")
    items = [json.loads(_get(f"{HN_URL}item/{n}.json")) for n in numbers[:CAP]]
    return json.dumps(items).encode("utf-8")


def main(argv=None):
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--log", type=pathlib.Path, default=DEFAULT_LOG)
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    for source in ("arxiv", "hn"):
        command = commands.add_parser(source, parents=[common])
        where = command.add_mutually_exclusive_group(required=True)
        where.add_argument("--from", dest="file", type=pathlib.Path)
        where.add_argument("--fetch", action="store_true")
    add = commands.add_parser("add", parents=[common])
    add.add_argument("link")
    add.add_argument("--title", required=True)
    add.add_argument("--finder", choices=("user", "agent"), default="user")
    args = parser.parse_args(argv)

    try:
        if args.command == "add":
            items, finder = [hand_item(args.link, args.title)], args.finder
        else:
            if args.fetch:
                data = fetch(args.command)
            else:
                with args.file.open("rb") as file:
                    data = file.read(MAX_BYTES + 1)
            items, finder = parse(args.command, data), "feed"
        old = args.log.read_bytes() if args.log.exists() else b""
        now = _time(datetime.datetime.now(datetime.timezone.utc))
        new = merge(old, items, now, finder)
        if new != old:
            _write(args.log, new)
    except (OSError, ValueError, http.client.HTTPException) as error:
        print(f"refused, log unchanged: {error}", file=sys.stderr)
        return 1
    added = len(new[len(old):].strip().splitlines())
    print(f"added {added} of {len(items)} items")
    return 0


if __name__ == "__main__":
    sys.exit(main())

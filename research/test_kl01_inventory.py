"""Offline tests for kl01_inventory on a tiny hand-written dataset.

The data files are fixed gzip bytes, and every expected size and digest below
was computed with `wc -c` and `sha256sum`, not by the code under test.
"""

import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

import kl01_inventory

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kl01_inventory.py")
INDEX = "index/20261124T08.csv.gz"
TRADE = "trades/KXBTC15M-26NOV240830-30.csv.gz"
SENTINEL = "SENTINEL-do-not-print"

# time_ms,value / 1795507200000,95000.00
INDEX_GZ = (b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x03+\xc9\xccM\x8d\xcf-\xd6)K\xcc)M\xe524\xb7455072\x00"
            b"\x01\x1dKS \xa9g`\xc0\x05\x00#F*\xb6%\x00\x00\x00")
# created_us,yes_price,count,taker_side,is_block / 1795508999000000,0.5000,1.00,yes,0
TRADE_GZ = (b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x03\x1d\x8c1\x0e\x80 \x0c\x00w\xde\xd2\x902\x10\xedk"
            b"\x1a,\x1d\x08F\x0c\x85\xc1\xdf\x8b\xdep\xb7\x9dtMC3O\x83G\x8d\xef^DA\xda\xbc\x06\x8cT\xb5"
            b"\xb3\x95\xacP\x8c\x8f\xb3Iua\xa3\x18q'\"\xfc\x01\xf4\xf1K\xf0Kk\x00\xe8^\xd6[\n\xc6R\x00\x00\x00")
INDEX_SHA = "69bcc9c4c9ec142abed099fdea30bab61252f02885e2e0620c9f878d07f34ad1"
TRADE_SHA = "d197dab3b06c1a16965617973ecc0bc6b298156e3e1d1e8616f59911bc82fd78"
MARKETS_JSON = b'[{"ticker": "KXBTC15M-26NOV240830-30", "close": 1795509000}]\n'
SAMPLE_JSON = b'[{"close": 1795509000, "day": "2026-11-24", "half": "train"}]\n'
MANIFEST_JSON = f"""{{
 "index_files": 1,
 "trade_files": 1,
 "files": {{
  "{INDEX}": {{"code": "synthetic", "rows": 1, "sha256": "{INDEX_SHA}", "retrieved": "2026-12-30T00:00:00Z"}},
  "{TRADE}": {{"code": "synthetic", "rows": 1, "sha256": "{TRADE_SHA}", "retrieved": "2026-12-30T00:00:00Z"}}
 }}
}}
""".encode()

FILES = {"manifest.json": MANIFEST_JSON, "markets.json": MARKETS_JSON, "sample.json": SAMPLE_JSON,
         INDEX: INDEX_GZ, TRADE: TRADE_GZ}
EXPECTED = [  # name, bytes, sha256
    (INDEX, 53, INDEX_SHA),
    ("manifest.json", 427, "091ff97174d938ee3bd8c7c23a28a72ea74e2f60ff7c469a1849bdc0965a2f15"),
    ("markets.json", 61, "d834ff579e3af6cc1e10927b700393f3557d383b475793c01194c1be32774675"),
    ("sample.json", 62, "6a6c97b6dcb9d7104e742bb24320c376b01eed6147d2c270730c6779fa01c702"),
    (TRADE, 92, TRADE_SHA),
]


def put(root, name, data):
    path = os.path.join(root, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)
    return path


def dataset(root, order=tuple(FILES)):
    for name in order:
        put(root, name, FILES[name])
    return root


def snapshot(top):
    """Bytes and link targets of everything under a directory."""
    out = {}
    for here, dirs, names in os.walk(top):
        for name in dirs + names:
            path = os.path.join(here, name)
            if os.path.islink(path):
                out[path] = os.readlink(path)
            elif os.path.isfile(path):
                with open(path, "rb") as f:
                    out[path] = f.read()
    return out


def run(*args):
    """The command line, in this process: starting Python per case is slow."""
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = kl01_inventory.main(list(args))
    return subprocess.CompletedProcess(args, code, out.getvalue(), err.getvalue())


def run_script(*args):
    """The real command. The timeout also catches a read that blocks."""
    return subprocess.run([sys.executable, "-B", SCRIPT, *args], capture_output=True, text=True, timeout=60)


class Case(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = tmp.name
        self.root = dataset(os.path.join(self.tmp, "original"))
        self.inventory = os.path.join(self.tmp, "inventory.json")
        made = run("inventory", self.root)
        self.assertEqual(made.returncode, 0, made.stderr)
        put(self.tmp, "inventory.json", made.stdout.encode())

    def path(self, name):
        return os.path.join(self.root, name)

    def write(self, name, data):
        return put(self.root, name, data)

    def manifest(self, change):
        value = json.loads(MANIFEST_JSON)
        change(value)
        self.write("manifest.json", json.dumps(value).encode())

    def refused(self, result, reason):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertIn(reason, result.stderr)
        self.assertEqual(len(result.stderr.splitlines()), 1, result.stderr)
        self.assertNotIn(SENTINEL, result.stderr)
        self.assertNotIn(self.tmp, result.stderr)

    def both_refuse(self, reason):
        self.refused(run("inventory", self.root), reason)
        self.refused(run("verify", self.root, self.inventory), reason)


class Inventory(Case):
    def test_five_entries_with_independent_digests_and_identical_bytes(self):
        other = dataset(os.path.join(self.tmp, "elsewhere", "deeper"), order=tuple(reversed(FILES)))
        first, second = run_script("inventory", self.root), run_script("inventory", other)
        self.assertEqual((first.returncode, second.returncode), (0, 0), first.stderr + second.stderr)
        self.assertEqual(first.stdout, second.stdout)
        self.assertEqual(json.loads(first.stdout), {
            "version": 1, "files": [{"name": n, "bytes": b, "sha256": s} for n, b, s in EXPECTED]})
        self.assertNotIn(self.tmp, first.stdout)

    def test_copy_verifies_without_the_original(self):
        copy = os.path.join(self.tmp, "restored")
        for age, name in enumerate(reversed(FILES)):
            with open(self.path(name), "rb") as f:
                os.utime(put(copy, name, f.read()), (1000 + age, 1000 + age))
        shutil.rmtree(self.root)
        result = run_script("verify", copy, self.inventory)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        with open(self.inventory, "rb") as f:
            self.assertEqual(report.pop("inventory_sha256"), kl01_inventory.hashlib.sha256(f.read()).hexdigest())
        self.assertEqual(report, {"verified": True, "files": 5, "index_files": 1, "trade_files": 1, "bytes": 695})

    def test_zero_trades_when_declared(self):
        def none(value):
            del value["files"][TRADE]
            value["trade_files"] = 0
        self.manifest(none)
        os.remove(self.path(TRADE))
        for _ in ("with an empty trades/", "without trades/"):
            made = run("inventory", self.root)
            self.assertEqual(made.returncode, 0, made.stderr)
            self.assertEqual(len(json.loads(made.stdout)["files"]), 4)
            if os.path.isdir(self.path("trades")):
                os.rmdir(self.path("trades"))

    def test_large_file_is_read_in_pieces(self):
        with mock.patch.object(kl01_inventory, "CHUNK", 7):
            entries = kl01_inventory.take_inventory(self.root)["files"]
        self.assertEqual([(e["name"], e["bytes"], e["sha256"]) for e in entries], EXPECTED)

    def test_excluded_files_are_neither_read_nor_reported(self):
        for name in ("requests.log", "meta/index/x.json", "markets/20261124T08.json", "hftlogs/get-1.log.gz",
                     "unrelated/notes.txt"):
            self.write(name, SENTINEL.encode())
        os.symlink("/nonexistent", self.path("markets/dangling"))
        made = run("inventory", self.root)
        with open(self.inventory) as f:
            self.assertEqual(made.stdout, f.read())
        result = run("verify", self.root, self.inventory)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(SENTINEL, made.stdout + made.stderr + result.stdout + result.stderr)


class AgainstTheRetainedInventory(Case):
    def differs(self, name):
        self.assertEqual(run("inventory", self.root).returncode, 0, "the altered copy is self-consistent")
        self.refused(run("verify", self.root, self.inventory), f"{name}: differs from the inventory")

    def test_sample_changed(self):
        self.write("sample.json", SAMPLE_JSON.replace(b"train", b"test"))
        self.differs("sample.json")

    def test_markets_changed(self):
        self.write("markets.json", MARKETS_JSON.replace(b"1795509000", b"1795509001"))
        self.differs("markets.json")

    def test_manifest_changed(self):
        self.write("manifest.json", MANIFEST_JSON.replace(b'"rows": 1', b'"rows": 2', 1))
        self.differs("manifest.json")

    def test_payload_and_its_embedded_hash_changed(self):
        self.write(INDEX, TRADE_GZ)
        self.manifest(lambda m: m["files"][INDEX].update(sha256=TRADE_SHA))
        self.differs(INDEX)

    def test_consistent_extra_and_missing_files(self):
        other = "trades/OTHER.csv.gz"

        def add(m):
            m["files"][other] = m["files"][TRADE]
            m["trade_files"] = 2
        self.manifest(add)
        self.write(other, TRADE_GZ)
        self.refused(run("verify", self.root, self.inventory), f"{other}: in this copy but not in the inventory")

        def remove(m):
            del m["files"][TRADE]
            m["trade_files"] = 0
        self.manifest(remove)
        os.remove(self.path(other))
        os.remove(self.path(TRADE))
        self.refused(run("verify", self.root, self.inventory), f"{TRADE}: in the inventory but not in this copy")


class InconsistentSources(Case):
    def test_missing_data_file(self):
        os.remove(self.path(TRADE))
        self.both_refuse(f"{TRADE}: missing")

    def test_missing_data_directory(self):
        shutil.rmtree(self.path("index"))
        self.both_refuse(f"{INDEX}: missing")

    def test_missing_metadata(self):
        for name in ("sample.json", "markets.json", "manifest.json"):
            with self.subTest(name):
                os.remove(self.path(name))
                self.both_refuse(f"{name}: missing")
                self.write(name, FILES[name])

    def test_unlisted_entries(self):
        for name in ("index/20261124T09.csv.gz", "trades/OTHER.csv.gz.tmp", "trades/.hidden", "index/sub/x"):
            with self.subTest(name):
                path = self.write(name, SENTINEL.encode())
                self.both_refuse("not listed in manifest.json")
                os.remove(path)
                if name == "index/sub/x":
                    os.rmdir(os.path.dirname(path))

    def test_truncated_and_wrong_bytes(self):
        for data in (INDEX_GZ[:-1], INDEX_GZ[:-1] + b"\x01", b""):
            with self.subTest(len(data)):
                self.write(INDEX, data)
                self.both_refuse(f"{INDEX}: SHA-256 differs from manifest.json")

    def test_wrong_counts(self):
        cases = [("index_files", 2), ("index_files", 1.0), ("index_files", "1"), ("index_files", True),
                 ("index_files", None), ("trade_files", 0), ("trade_files", 2)]
        for key, value in cases:
            with self.subTest(key=key, value=value):
                self.manifest(lambda m: m.update({key: value}))
                self.both_refuse(key)

    def test_empty_index_coverage(self):
        def none(m):
            del m["files"][INDEX]
            m["index_files"] = 0
        self.manifest(none)
        os.remove(self.path(INDEX))
        self.both_refuse("no index files listed")

    def test_malformed_and_duplicate_json(self):
        for name in ("sample.json", "markets.json", "manifest.json"):
            for data, reason in ((f'["{SENTINEL}"'.encode(), "malformed JSON"), (b"\xff\xfe", "malformed JSON"),
                                 (b"[NaN]", "non-finite"), (b"[" * 100_000, "malformed JSON"),
                                 (f'{{"{SENTINEL}": 1, "{SENTINEL}": 2}}'.encode(), "duplicate JSON key")):
                with self.subTest(name=name, reason=reason):
                    self.write(name, data)
                    self.both_refuse(reason)
                    self.write(name, FILES[name])

    def test_duplicate_member(self):
        line = f'"{INDEX}": {{"sha256": "{INDEX_SHA}"}}, '.encode()
        self.write("manifest.json", MANIFEST_JSON.replace(b'"files": {', b'"files": {' + line))
        self.both_refuse("manifest.json: duplicate JSON key")

    def test_bad_manifest_shapes(self):
        for change, reason in ((lambda m: m.pop("files"), "no `files` object"),
                               (lambda m: m.update(files=[]), "no `files` object"),
                               (lambda m: m["files"].update({INDEX: SENTINEL}), "no valid sha256"),
                               (lambda m: m["files"][INDEX].pop("sha256"), "no valid sha256")):
            with self.subTest(reason):
                self.manifest(change)
                self.both_refuse(reason)

    @unittest.skipIf(os.geteuid() == 0, "root can read anything")
    def test_unreadable(self):
        for name in (INDEX, "sample.json", "trades"):
            with self.subTest(name):
                os.chmod(self.path(name), 0)
                try:
                    self.both_refuse("Permission denied")
                finally:
                    os.chmod(self.path(name), 0o700)


class UnsafePaths(Case):
    def test_unsafe_manifest_names_are_rejected_before_any_read(self):
        outside = put(self.tmp, "outside.csv.gz", SENTINEL.encode())
        names = [outside, "../outside.csv.gz", "index/../../outside.csv.gz", "trades/..", "trades/../x.csv.gz",
                 "trades/.csv.gz", "trades/a/b.csv.gz", "index//20261124T08.csv.gz", "requests.log", "meta/x.csv.gz",
                 "index/latest.csv.gz", INDEX + "\n", "index/2026112\u0664T08.csv.gz"]
        for name in names:
            with self.subTest(name):
                self.manifest(lambda m: m["files"].update({name: m["files"][INDEX]}))
                before = snapshot(self.tmp)
                read = []
                real = kl01_inventory.read_file
                with mock.patch.object(kl01_inventory, "read_file",
                                       lambda *a, **k: read.append(a[1]) or real(*a, **k)):
                    with self.assertRaisesRegex(kl01_inventory.InventoryError, "unsafe or malformed"):
                        kl01_inventory.take_inventory(self.root)
                self.assertEqual(sorted(read), ["manifest.json", "markets.json", "sample.json"])
                self.both_refuse("manifest.json: unsafe or malformed file name")
                self.assertEqual(snapshot(self.tmp), before)

    def test_symlinks_along_selected_paths(self):
        outside = os.path.join(self.tmp, "outside")
        dataset(outside)
        for name in ("sample.json", "manifest.json", INDEX, "index", "trades"):
            with self.subTest(name):
                saved = os.path.join(self.tmp, "saved")
                os.rename(self.path(name), saved)
                # The target holds identical bytes: only the link itself is wrong.
                os.symlink(os.path.join(outside, name), self.path(name))
                self.both_refuse("is a symlink")
                os.remove(self.path(name))
                os.rename(saved, self.path(name))

    def test_symlinked_root_and_inventory(self):
        link = os.path.join(self.tmp, "link")
        os.symlink(self.root, link)
        for root in (link, link + "/"):
            self.refused(run("inventory", root), "ROOT: is a symlink")
            self.refused(run("verify", root, self.inventory), "ROOT: is a symlink")
        os.symlink(self.inventory, link + ".json")
        self.refused(run("verify", self.root, link + ".json"), "inventory: is a symlink")

    def test_non_regular_files(self):
        os.remove(self.path(INDEX))
        os.mkfifo(self.path(INDEX))
        self.refused(run_script("inventory", self.root), f"{INDEX}: not a regular file")
        self.refused(run_script("verify", self.root, self.inventory), f"{INDEX}: not a regular file")
        os.remove(self.path(INDEX))
        os.mkdir(self.path(INDEX))
        self.both_refuse(f"{INDEX}: not a regular file")
        self.refused(run("inventory", self.inventory), "ROOT: not a directory")
        self.refused(run("inventory", self.path("nowhere")), "ROOT: missing")
        self.refused(run("inventory", ""), "ROOT: missing")  # an unset variable is not "/"

    def test_sentinel_link_in_a_data_directory_is_not_followed(self):
        outside = put(self.tmp, "outside.txt", SENTINEL.encode())
        os.symlink(outside, self.path("trades/extra.csv.gz"))
        self.both_refuse("not listed in manifest.json")


class BadInventory(Case):
    def check(self, data, reason):
        put(self.tmp, "inventory.json", data)
        # The root does not exist, so the reason can only come from the inventory.
        self.refused(run("verify", os.path.join(self.tmp, "nowhere"), self.inventory), reason)

    def test_rejected_before_the_root_is_touched(self):
        with open(self.inventory, "rb") as f:
            good = json.loads(f.read())

        def changed(change):
            value = json.loads(json.dumps(good))
            change(value)
            return json.dumps(value).encode()

        def entry(i, **kw):
            return changed(lambda v: v["files"][i].update(kw))

        cases = [
            (changed(lambda v: v.update(version=2)), "unsupported version"),
            (changed(lambda v: v.update(version=1.0)), "unsupported version"),
            (changed(lambda v: v.update(version=True)), "unsupported version"),
            (changed(lambda v: v.pop("version")), "expected exactly"),
            (changed(lambda v: v.update(extra=1)), "expected exactly"),
            (changed(lambda v: v.update(files={})), "not a list"),
            (changed(lambda v: v["files"][0].pop("bytes")), "expected exactly"),
            (entry(0, name="/etc/hostname"), "unsafe or malformed"),
            (entry(0, name="index/../../x.csv.gz"), "unsafe or malformed"),
            (entry(0, name=5), "unsafe or malformed"),
            (changed(lambda v: v["files"].insert(0, v["files"][0])), "duplicate or out-of-order"),
            (changed(lambda v: v["files"].reverse()), "duplicate or out-of-order"),
            (entry(0, bytes=-1), "invalid byte count"),
            (entry(0, bytes=53.0), "invalid byte count"),
            (entry(0, sha256=INDEX_SHA.upper()), "invalid byte count or sha256"),
            (changed(lambda v: v["files"].pop(1)), "are absent"),
            (changed(lambda v: v["files"].pop(0)), "are absent"),
            (b'{"version": 1, "version": 1, "files": []}', "duplicate JSON key"),
            (b'{"version": 1, "files": [', "malformed JSON"),
        ]
        for data, reason in cases:
            with self.subTest(reason=reason, data=data[:80]):
                self.check(data, reason)

    def test_wrong_byte_count_fails(self):
        with open(self.inventory) as f:
            text = f.read()
        put(self.tmp, "inventory.json", text.replace('"bytes": 53', '"bytes": 54').encode())
        self.refused(run("verify", self.root, self.inventory), f"{INDEX}: differs from the inventory")


class ChangingInput(Case):
    """Change the dataset at a chosen moment of the read."""

    def during(self, when, action, expected):
        real, done = kl01_inventory.read_chunks, []
        target = os.stat(self.path(when)).st_ino

        def chunks(fd):
            for chunk in real(fd):
                yield chunk
                if not done and os.fstat(fd).st_ino == target:
                    done.append(True)
                    action()

        with mock.patch.object(kl01_inventory, "read_chunks", chunks):
            with self.assertRaisesRegex(kl01_inventory.InventoryError, expected):
                kl01_inventory.take_inventory(self.root)
        self.assertTrue(done)

    def append(self, name):
        with open(self.path(name), "ab") as f:
            f.write(b" ")

    def replace(self, name):
        put(self.tmp, "new", FILES[name])
        os.replace(os.path.join(self.tmp, "new"), self.path(name))

    def test_file_grows_while_read(self):
        self.during(INDEX, lambda: self.append(INDEX), f"{INDEX}: changed while being read")

    def test_file_replaced_with_identical_bytes_while_read(self):
        self.during(INDEX, lambda: self.replace(INDEX), f"{INDEX}: changed while being read")

    def test_earlier_file_changes_while_a_later_one_is_read(self):
        self.during(TRADE, lambda: self.append("sample.json"), "sample.json: changed while being read")

    def test_earlier_file_replaced_while_a_later_one_is_read(self):
        self.during(TRADE, lambda: self.replace(INDEX), f"{INDEX}: changed while being read")

    def test_file_appears_while_read(self):
        self.during(TRADE, lambda: self.write("index/late.csv.gz", b""), "files changed while being read")

    def test_data_directory_replaced_while_read(self):
        def swap():
            os.rename(self.path("index"), os.path.join(self.tmp, "old-index"))
            self.write(INDEX, INDEX_GZ)
        self.during(TRADE, swap, f"{INDEX}: changed while being read")


if __name__ == "__main__":
    unittest.main()

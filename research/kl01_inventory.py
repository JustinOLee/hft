"""Inventory a KL-01 dataset and verify a restored copy of it (ticket P-06b).

    python3 -B research/kl01_inventory.py inventory ROOT > inventory.json
    python3 -B research/kl01_inventory.py verify RESTORED_ROOT inventory.json

Covers sample.json, markets.json, manifest.json and every file the manifest
lists under index/ and trades/. Nothing else is read, and nothing is written
except the report on stdout. See docs/KL01_RETENTION.md. Standard library only.
"""

import argparse
import hashlib
import json
import os
import re
import stat
import sys

VERSION = 1
METADATA = ("manifest.json", "markets.json", "sample.json")
DATA_DIRS = ("index", "trades")
CHUNK = 1 << 20
DATA_NAME = re.compile(r"index/[0-9]{8}T[0-9]{2}\.csv\.gz|trades/[A-Za-z0-9][A-Za-z0-9._-]*\.csv\.gz")
SHA256 = re.compile(r"[0-9a-f]{64}")


class InventoryError(Exception):
    """A reason safe to print: relative names only, never file contents."""


# --- JSON ------------------------------------------------------------------

def parse_json(data, label):
    def unique(pairs):
        value = dict(pairs)
        if len(value) != len(pairs):
            raise InventoryError(f"{label}: duplicate JSON key")
        return value

    def constant(_):
        raise InventoryError(f"{label}: malformed JSON (non-finite number)")

    try:
        return json.loads(data.decode("utf-8"), object_pairs_hook=unique, parse_constant=constant)
    except (ValueError, RecursionError):
        # The decoder's own message can quote bytes of the file.
        raise InventoryError(f"{label}: malformed JSON") from None


def is_count(value):
    return type(value) is int and value >= 0  # bool is not a count


def is_digest(value):
    return type(value) is str and SHA256.fullmatch(value) is not None


# --- reading ---------------------------------------------------------------

def signature(st):
    """What must stay the same for a file to count as unchanged."""
    return st.st_dev, st.st_ino, st.st_mode, st.st_size, st.st_mtime_ns, st.st_ctime_ns


def os_failure(label, error):
    return InventoryError(f"{label}: {error.strerror or 'cannot be read'}")


def open_checked(name, label, directory, dir_fd=None):
    """Open one path component, refusing symlinks and unexpected file types."""
    wanted, what = (stat.S_ISDIR, "directory") if directory else (stat.S_ISREG, "regular file")
    try:
        mode = os.stat(name, dir_fd=dir_fd, follow_symlinks=False).st_mode
        if stat.S_ISLNK(mode):
            raise InventoryError(f"{label}: is a symlink")
        if not wanted(mode):
            raise InventoryError(f"{label}: not a {what}")
        # The flags cover a swap after the check: no following, no blocking on a FIFO.
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=dir_fd)
    except FileNotFoundError:
        raise InventoryError(f"{label}: missing") from None
    except OSError as e:
        raise os_failure(label, e) from None
    if not wanted(os.fstat(fd).st_mode):
        os.close(fd)
        raise InventoryError(f"{label}: changed while being read")
    return fd


def read_chunks(fd):
    while chunk := os.read(fd, CHUNK):
        yield chunk


def read_file(name, label, dir_fd=None, keep=False):
    """Hash one file. Returns (bytes read, sha256, content if kept, signature)."""
    fd = open_checked(name, label, False, dir_fd)
    try:
        before = signature(os.fstat(fd))
        digest, size, kept = hashlib.sha256(), 0, []
        for chunk in read_chunks(fd):
            digest.update(chunk)
            size += len(chunk)
            if keep:
                kept.append(chunk)
        after = signature(os.fstat(fd))
        now = signature(os.stat(name, dir_fd=dir_fd, follow_symlinks=False))
    except OSError as e:
        raise os_failure(label, e) from None
    finally:
        os.close(fd)
    if not (before == after == now and size == before[3]):
        raise InventoryError(f"{label}: changed while being read")
    return size, digest.hexdigest(), b"".join(kept), before


class Root:
    """The dataset directory, held open so every path is resolved inside it."""

    def __init__(self, path):
        # A trailing slash would make the kernel follow a symlinked root.
        self.fd = open_checked(path.rstrip("/") or path[:1], "ROOT", True)
        self.dirs = {}

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for fd in [*self.dirs.values(), self.fd]:
            os.close(fd)

    def locate(self, name):
        """(directory fd, leaf name) for a name that has already been validated."""
        parent, _, leaf = name.rpartition("/")
        if not parent:
            return self.fd, leaf
        if parent not in self.dirs:
            self.dirs[parent] = open_checked(parent, parent + "/", True, self.fd)
        return self.dirs[parent], leaf

    def read(self, name, keep=False):
        fd, leaf = self.locate(name)
        return read_file(leaf, name, fd, keep)

    def listing(self):
        """Every entry in the two data directories. Nothing else is listed."""
        names = set()
        for parent in DATA_DIRS:
            try:
                os.stat(parent, dir_fd=self.fd, follow_symlinks=False)
            except FileNotFoundError:
                continue  # fine only if the manifest lists nothing in it
            except OSError as e:
                raise os_failure(parent + "/", e) from None
            fd = open_checked(parent, parent + "/", True, self.fd)
            try:
                names.update(f"{parent}/{leaf}" for leaf in os.listdir(fd))
            except OSError as e:
                raise os_failure(parent + "/", e) from None
            finally:
                os.close(fd)
        return names

    def check_unchanged(self, listed, seen):
        """A file can change after its turn, while later files are being read."""
        if self.listing() != listed:
            raise InventoryError("index/ or trades/: files changed while being read")
        for fd in self.dirs.values():
            os.close(fd)
        self.dirs = {}  # reopen, so a replaced directory is noticed
        for name, before in seen.items():
            fd, leaf = self.locate(name)
            try:
                now = signature(os.stat(leaf, dir_fd=fd, follow_symlinks=False))
            except OSError:
                now = None
            if now != before:
                raise InventoryError(f"{name}: changed while being read")


# --- inventory -------------------------------------------------------------

def manifest_files(manifest):
    """The manifest's file table, checked before any of its names is used."""
    if type(manifest) is not dict or type(manifest.get("files")) is not dict:
        raise InventoryError("manifest.json: no `files` object")
    files = manifest["files"]
    for position, (name, info) in enumerate(files.items(), 1):
        if not DATA_NAME.fullmatch(name):
            # Not echoed: it could be a private absolute path.
            raise InventoryError(f"manifest.json: unsafe or malformed file name (entry {position})")
        if type(info) is not dict or not is_digest(info.get("sha256")):
            raise InventoryError(f"{name}: manifest.json has no valid sha256")
    for parent, key in (("index", "index_files"), ("trades", "trade_files")):
        listed = sum(name.startswith(parent + "/") for name in files)
        if not is_count(manifest.get(key)):
            raise InventoryError(f"manifest.json: `{key}` is not an integer count")
        if manifest[key] != listed:
            raise InventoryError(f"manifest.json: `{key}` is {manifest[key]}, but {listed} are listed")
    if not manifest["index_files"]:
        raise InventoryError("manifest.json: no index files listed")
    return files


def take_inventory(path):
    """Read a closed dataset directory and check it against its own manifest."""
    with Root(path) as root:
        entries, seen, parsed = {}, {}, {}
        for name in METADATA:
            size, digest, data, seen[name] = root.read(name, keep=True)
            entries[name] = size, digest
            parsed[name] = parse_json(data, name)
        files = manifest_files(parsed["manifest.json"])
        listed = root.listing()
        for name in sorted(listed - set(files)):
            # repr: a stray name may hold control characters.
            raise InventoryError(f"{ascii(name)}: not listed in manifest.json")
        for name in sorted(set(files) - listed):
            raise InventoryError(f"{name}: missing")
        for name in sorted(files):
            size, digest, _, seen[name] = root.read(name)
            if digest != files[name]["sha256"]:
                raise InventoryError(f"{name}: SHA-256 differs from manifest.json")
            entries[name] = size, digest
        root.check_unchanged(listed, seen)
    return {"version": VERSION,
            "files": [{"name": n, "bytes": entries[n][0], "sha256": entries[n][1]} for n in sorted(entries)]}


def render(value):
    return json.dumps(value, indent=1, sort_keys=True) + "\n"


# --- verification ----------------------------------------------------------

def load_inventory(path):
    """Read and fully validate an inventory. Returns (entries by name, its sha256)."""
    _, digest, data, _ = read_file(path, "inventory", keep=True)
    value = parse_json(data, "inventory")
    if type(value) is not dict or set(value) != {"version", "files"}:
        raise InventoryError("inventory: expected exactly `version` and `files`")
    if type(value["version"]) is not int or value["version"] != VERSION:
        raise InventoryError("inventory: unsupported version")
    if type(value["files"]) is not list:
        raise InventoryError("inventory: `files` is not a list")
    entries, last = {}, ""
    for position, entry in enumerate(value["files"], 1):
        where = f"inventory: entry {position}"
        if type(entry) is not dict or set(entry) != {"name", "bytes", "sha256"}:
            raise InventoryError(f"{where}: expected exactly `name`, `bytes` and `sha256`")
        name = entry["name"]
        if type(name) is not str or not (name in METADATA or DATA_NAME.fullmatch(name)):
            raise InventoryError(f"{where}: unsafe or malformed file name")
        if name <= last:
            raise InventoryError(f"{where}: duplicate or out-of-order file name")
        if not is_count(entry["bytes"]) or not is_digest(entry["sha256"]):
            raise InventoryError(f"{where}: invalid byte count or sha256")
        entries[name] = entry["bytes"], entry["sha256"]
        last = name
    if not set(METADATA) <= set(entries) or not any(n.startswith("index/") for n in entries):
        raise InventoryError("inventory: metadata or index files are absent")
    return entries, digest


def verify(path, inventory_path):
    expected, inventory_sha256 = load_inventory(inventory_path)
    actual = {e["name"]: (e["bytes"], e["sha256"]) for e in take_inventory(path)["files"]}
    problems = [f"{name}: {why}" for names, why in (
        (expected.keys() - actual.keys(), "in the inventory but not in this copy"),
        (actual.keys() - expected.keys(), "in this copy but not in the inventory"),
        ({n for n in expected.keys() & actual.keys() if expected[n] != actual[n]}, "differs from the inventory"),
    ) for name in sorted(names)]
    if problems:
        more = f" (and {len(problems) - 1} more)" if len(problems) > 1 else ""
        raise InventoryError(problems[0] + more)
    return {"verified": True, "inventory_sha256": inventory_sha256, "files": len(actual),
            "index_files": sum(n.startswith("index/") for n in actual),
            "trade_files": sum(n.startswith("trades/") for n in actual),
            "bytes": sum(size for size, _ in actual.values())}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = ap.add_subparsers(dest="command", required=True)
    commands.add_parser("inventory", help="print the inventory of ROOT").add_argument("root")
    check = commands.add_parser("verify", help="compare ROOT with a retained inventory")
    check.add_argument("root")
    check.add_argument("inventory")
    a = ap.parse_args(argv)
    try:
        result = take_inventory(a.root) if a.command == "inventory" else verify(a.root, a.inventory)
        # Nothing reaches stdout until every check has passed.
        sys.stdout.write(render(result))
        sys.stdout.flush()
    except InventoryError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    except OSError as e:
        print(f"error: {e.strerror or 'input or output failed'}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

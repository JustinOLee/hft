# Keeping and restoring the KL-01 dataset

`research/kl01_inventory.py` records what a KL-01 dataset contains, so that a
restored copy can be checked after the original is gone
([P-06b](tickets/P-06b-retention.md)). It reads local files only. It does not
copy, upload, delete or fetch anything.

So far it has only been run on synthetic fixtures. No inventory of the real
dataset exists yet and no real copy has been restored. That is
[P-06c](tickets/P-06c-restore-drill.md). Who holds a second copy, for how long
and at what cost are still the user's decisions.

## What is covered

Covered, byte for byte: `sample.json`, `markets.json`, `manifest.json`, and
every file that `manifest.files` lists under `index/` and `trades/`.

These are the **normalized study inputs only**. Not covered, and never read:

- `meta/` (per-file fetch notes) and `markets/` (per-hour response cache)
- `requests.log` and `hftlogs/`, so the raw index responses are not preserved
- any other file or directory beside those above

Keep the dataset, its inventory and every copy private and outside Git.

## Make the inventory

Do this while the original still exists, with the dataset closed: no fetch,
copy or sync running. `ROOT` is the dataset directory. `OUT` is a new private
path **outside** `ROOT`.

```sh
umask 077
set -C   # the shell refuses to overwrite an existing file
python3 -B research/kl01_inventory.py inventory "$ROOT" > "$OUT"
sha256sum "$OUT"
```

Keep `OUT` only if the command exits 0. A failure leaves it empty or partial.
The shell opens the redirect before the script runs, so redirecting onto a
dataset file would destroy it; that is why `OUT` must be new and elsewhere.

Inventory creation refuses a source that disagrees with its own manifest, and
any entry in `index/` or `trades/` that the manifest does not list, including a
leftover `.tmp` or hidden file. Investigate a refusal. Do not edit the
original to make it pass.

## Keep the inventory separately

An inventory stored only beside the data proves little: whatever damages or
replaces the data can replace the inventory too.

- Keep it under different custody from the restored copy, for example a
  different machine and account.
- Record the output of `sha256sum` somewhere else again, such as the ticket
  record. A digest contains no market data.

## Check it against Quant's pins

Quant pinned the three metadata files independently, in the Inputs table of
[QR-001b](../quant/tickets/QR-001b.md). Print the same three from the
inventory and compare all of each digest:

```sh
python3 -c 'import json, sys
for e in json.load(open(sys.argv[1]))["files"]:
    if "/" not in e["name"]: print(e["sha256"], e["name"])' "$OUT"
```

The tool does not make this comparison. If a digest differs, stop: the
inventory does not describe the data Quant analysed. Report it to Quant, and
do not replace the pins or the data.

## Verify a restored copy

Restore into a new empty directory. Never restore over the original. First
check that the inventory is the one you recorded, then verify:

```sh
sha256sum "$OUT"
python3 -B research/kl01_inventory.py verify "$RESTORED" "$OUT"
```

Exit 0 means the covered files match the inventory exactly: same names, byte
counts and SHA-256 digests. Modification times, permissions and the order of
copying do not matter. Any other exit is a failed restore. One line on stderr
names the first problem and nothing is printed on stdout.

Symlinks are refused at `ROOT` itself, inside it and as the inventory file.
Directories above `ROOT` are not checked.

## Record the drill

The success report has these fields:

| Field | Meaning |
| --- | --- |
| `verified` | always `true`; a failure prints no report |
| `inventory_sha256` | digest of the inventory used; it must equal the recorded one |
| `files` | covered files matched, including the three metadata files |
| `index_files`, `trade_files` | data files matched in each directory |
| `bytes` | total size of the covered files |

Also record the date, code revision, exit status, where the copy came from (no
private paths) and the result of the comparison with Quant's pins.

## What a match cannot prove

- That the data were right when the inventory was made. A match says the copy
  equals what was inventoried, not that Kalshi published it or that the
  download was complete. Markets that were missing then are still missing.
- When the data were received, or whether the venue revised them. The export
  has no receipt or revision history, so it is no evidence about live
  execution.
- That the gzip files parse or hold the recorded row counts. Only stored bytes
  are hashed; neither contents nor `rows` are checked.
- That the inventory is authentic. Someone who can change both the copy and
  the inventory can make them agree. Separate custody is the protection.
- Anything about excluded files, or that the copy will still be readable later.

The script also checks each file and both directory listings again after
reading, to catch a dataset that changes underneath it. That check relies on
file size, identity and timestamps. It is not a snapshot: a same-size rewrite
within the file system's timestamp resolution could escape it. Keep the
directory closed while it runs.

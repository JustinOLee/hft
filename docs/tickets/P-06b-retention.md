# P-06b — Verify a retained KL-01 dataset without downloading it again

**Claude handoff approval — PENDING APPROVAL**

The user has requested planning only. The user decides whether to hand
the synthetic inventory verifier to Claude. First wave, independent of storage access and PR #9.
Unassigned. No permission to start or merge. Platform records those decisions separately.

P0 · READY · Python data integrity specialist, Sonnet · Proposed
`claude/p06b-retention`. Platform Engineering owns [assignment](../TICKETS.md)
and review. Quant checks coverage. Target main at code baseline `9d0052c`.
KL-01a and P-06 are integrated. No dependency on PR #9, a storage provider
or private data. Follow the [handoff](../PLATFORM_SPRINT.md#worker-handoff).

## Problem and reading

The original settlement pilot was deleted. KL-01 has per-file digests but
a replacement of its market metadata or schedule could escape a check of
compressed files alone. We need an independent inventory that can verify a
separately restored copy after the original becomes unavailable.

Read AGENTS.md, decision 004, [KL-01a](KL-01a-fetch.md) Output,
`research/kl01_fetch.py` functions `save_data` and `build_manifest` as
read-only format references, [QR-001b](../../quant/tickets/QR-001b.md) Inputs,
and [P-06](P-06-integrity.md). Never run the fetcher. Use hand-written synthetic
fixtures and temporary directories. No actual data access, copying archives,
storage creation, retention policy, upload, deletion, credentials, network
or research scoring.

## Deliverable

Own only new `research/kl01_inventory.py`, `research/test_kl01_inventory.py`
and `docs/KL01_RETENTION.md`. Python 3.12 standard library. Two commands:

```sh
python3 -B research/kl01_inventory.py inventory ROOT > inventory.json
python3 -B research/kl01_inventory.py verify RESTORED_ROOT inventory.json
```

- Read a closed directory. Cover exact bytes of `sample.json`, `markets.json`,
  `manifest.json` and every `manifest.files` entry under `index/` or
  `trades/`. Hash gzip bytes as stored. Check recorded SHA-256, integer file
  counts and membership against the manifest. Require every data file in
  those two directories to be listed. Reject empty index coverage. Permit
  zero trades if explicitly declared. Exclude caches, request logs and
  unrelated directories. Document that this covers normalized study inputs
  only. Private files stay outside Git.
- Emit deterministic version 1 JSON with ordered relative names, byte counts
  and lowercase SHA-256 per file. Stream large files. No absolute paths, raw
  rows, clock or login details. Reject duplicate JSON keys, traversal,
  malformed names, symlinks along the selected paths and non-regular files.
  Detect files changing during the read. Never overwrite source files.
- Verification compares the complete set against the independently supplied
  inventory, including all three metadata hashes. Validate the inventory
  before accessing any paths it names. Exit 0 only on an exact match, emit
  counts on success and a concise relative-file diagnostic to stderr on error.
  Never emit a partial success inventory or dump private contents.

## Acceptance checks

| ID | Case | Required result |
| --- | --- | --- |
| 1 | Tiny synthetic directory with one gzip index, one trade and three metadata files | Two runs in different directories yield byte-identical inventories with five entries. Independently check bytes and digests using fixed fixture bytes or sha256sum. |
| 2 | Copy the synthetic set, remove access to the original and verify the copy | Pass using the retained inventory alone. Vary file order and modification times. |
| 3 | Change only sample, markets or manifest, then alter a payload and update its embedded hash | Each case fails against the original inventory, even when the altered manifest is internally consistent. |
| 4 | Missing, extra, truncated or wrong-hash gzip, wrong declared counts, invalid inventory version, malformed JSON, unreadable or changing input | Nonzero with useful reason. Inventory creation refuses inconsistent sources. No success document on failure. |
| 5 | Absolute or parent path, duplicate member, nested symlink to sentinel, unrelated log with sentinel | Unsafe names rejected before reading outside the root. Log excluded. No sentinel contents in output. Original test files remain unchanged. |
| 6 | Restore runbook | Describe separate custody of inventory, comparison to Quant's independently pinned top-level digests, hash of inventory, report fields and what a byte match cannot prove. |

Run `python3 -B -m unittest discover -s research -p 'test_kl01_inventory.py'`
and the shared checks. Return a synthetic inventory, command results, failure
matrix and excluded file classes. Platform and Quant review before P-06c.
A passing synthetic drill provides no evidence of a real backup.

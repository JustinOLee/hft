# P-07d — CI finds and runs every Quant test by itself

**Approved** in the [sprint plan](../SPRINT_VISION.md). The PM reviews and merges.

P1 · CI, Sonnet · Branch `claude/p07d-quant-ci`.
Owns `.github/workflows/tests.yml`, new `scripts/test_python.sh` and the README's test commands.

**Prior art:** `unittest discover` finds nothing under `quant/`, which has no `__init__.py` files. pytest would find them but adds a
dependency. BUILD: a short script.

This replaces the earlier version, which kept a list of modules by hand.

## Contract

`scripts/test_python.sh` runs from the repository root, locally and in CI:

1. List tracked `test_*.py` files outside `research/`, which keeps its own command.
2. Fail if none are under `quant/`.
3. Fail if a tracked Python file outside that list and `research/` defines a `TestCase`.
4. Run `python3 -B -m unittest FILE` for each file separately. Python 3.12 exits 5 for a file with no tests, so an empty file fails.
5. Run them all, then report every failing file and exit nonzero.

Keep the existing `python` job name, Python version check and research command.

## Acceptance checks

1. All 86 Quant tests run.
2. In a scratch copy: no Quant files, an empty test file, a misnamed test file and a failing test each make it fail.
3. A new correctly named test runs without editing any list.
4. A file name with a space works.

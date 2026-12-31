#!/usr/bin/env bash
# Run every tracked test_*.py outside research/, one file at a time. research/
# has its own command (see README.md). Only files known to Git are seen, so
# `git add` a new test before running this.
set -euo pipefail
cd "$(dirname "$0")/.."

tests=()
misnamed=()
quant=0
# NUL-separated names keep spaces and other unusual characters intact.
while IFS= read -r -d '' file; do
    [[ $file == research/* ]] && continue
    if [[ ${file##*/} == test_*.py ]]; then
        tests+=("$file")
        [[ $file == quant/* ]] && quant=$((quant + 1))
    # A text match: it sees `class Name(...TestCase...` written on one line.
    elif grep -qE '^[[:space:]]*class[[:space:]].*\(.*TestCase' -- "$file"; then
        misnamed+=("$file")
    fi
done < <(git ls-files -z -- '*.py')

if ((quant == 0)); then
    echo "error: no tracked test_*.py files under quant/" >&2
    exit 1
fi
if ((${#misnamed[@]})); then
    echo "error: these files define a TestCase but are not named test_*.py:" >&2
    printf '  %s\n' "${misnamed[@]}" >&2
    exit 1
fi

# A separate process per file: run together, an empty file would go unnoticed.
# Python 3.12 exits 5 when a file has no tests.
failed=()
for file in "${tests[@]}"; do
    echo "== $file"
    python3 -B -m unittest "$file" || failed+=("$file")
done

if ((${#failed[@]})); then
    echo "error: these test files failed:" >&2
    printf '  %s\n' "${failed[@]}" >&2
    exit 1
fi
echo "${#tests[@]} test files passed"

#!/bin/sh
# Structural checks only. Semantic review is documented in evaluation.md.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cmp "$root/../idea.txt" "$root/fixtures/learning-path/source.txt"
for fixture in learning-path profit-boast failure-story; do
    dir="$root/fixtures/$fixture"
    for file in source.txt provenance.md brief.md; do
        test -s "$dir/$file" || { echo "Missing or empty: $dir/$file" >&2; exit 1; }
    done
    grep '^## [1-8]\. ' "$root/idea-brief-template.md" |
    while IFS= read -r heading; do
        grep -F -x -q "$heading" "$dir/brief.md" || {
            echo "Missing section in $fixture: $heading" >&2; exit 1;
        }
    done
    test "$(grep -c '^## ' "$dir/brief.md")" -eq 8
    test "$(grep -c '^Proposed next action: ' "$dir/brief.md")" -eq 1
    grep -E -x -q 'Proposed next action: (investigate|discuss|implement)' "$dir/brief.md"
done
for fixture in profit-boast failure-story; do
    grep -q '^SYNTHETIC EVALUATION FIXTURE' "$root/fixtures/$fixture/source.txt"
done
printf 'PASS: source preservation, fixture files, brief headings, actions, synthetic labels.\n'
printf 'Semantic quality and action authorization require human review; see evaluation.md.\n'

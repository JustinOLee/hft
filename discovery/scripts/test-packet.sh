#!/bin/sh
# D02a offline acceptance checks. Never touch real captures or packets.
set -eu
export LC_ALL=C
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/packet-test.XXXXXXXX")
tmp=$(CDPATH= cd -- "$tmp" && pwd)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$tmp/test project/discovery/scripts"
cd "$tmp/test project"
cp "$root/scripts/prepare-packet.sh" discovery/scripts/
cp "$root/idea-brief-template.md" "$root/evaluation.md" discovery/
prepare() { sh discovery/scripts/prepare-packet.sh "$@"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
reject() {
    if prepare "$@" >out 2>err; then fail "accepted invalid input: $1"; fi
    test -s err || fail 'missing error diagnostic'
}

mkdir 'thread notes'
git init -q
printf '%s' '$(touch EXECUTED) `touch EXECUTED`' >'thread notes/z post.txt'
printf 'First author\n' >'thread notes/z.md'
printf 'Reply\r\n' >a.txt
printf 'Second author\n' >a.md
printf 'Extra context\n' >'project info.md'
printf 'UNSELECTED_ANSWER\n' >'thread notes/brief.md'
cp -R 'thread notes' original

packet=$(prepare demo 'Explore failure modes' --source 'thread notes/z post.txt' 'thread notes/z.md' \
    --source a.txt a.md --context 'project info.md')
case "$packet" in /*/discovery/local/packets/demo/*) ;; *) fail 'unexpected packet path' ;; esac
test -f "$packet/READY"
cmp 'thread notes/z post.txt' "$packet/source-1.txt"
cmp 'thread notes/z.md' "$packet/provenance-1.md"
cmp a.txt "$packet/source-2.txt"
cmp a.md "$packet/provenance-2.md"
cmp 'project info.md' "$packet/context-1.txt"
cmp discovery/idea-brief-template.md "$packet/template.md"
test "$(cat "$packet/purpose.txt")" = 'Explore failure modes'
grep -q '^prepared_at=.*Z$' "$packet/metadata.txt"
grep -q '^revision=unknown$' "$packet/metadata.txt"
grep -q '^## Review procedure' "$packet/evaluation.md"
if grep -qE 'UNSELECTED_ANSWER|^## Fixture expectations' "$packet"/*; then
    fail 'packet includes example or unselected answers'
fi

# Recompute hashes from the packet bytes, independently of assembly.
if command -v sha256sum >/dev/null; then hash() { sha256sum; }
else hash() { shasum -a 256; }; fi
tab=$(printf '\t')
{
    read -r header
    test "$header" = "role${tab}file${tab}sha256${tab}origin"
    while IFS="$tab" read -r role file digest origin; do
        case "$origin" in ''|*/*) fail 'invalid origin' ;; esac
        if test "$file" = source-1.txt; then test "$origin" = 'z post.txt'; fi
        test -s "$packet/$file" || fail "missing $file"
        actual=$(hash <"$packet/$file")
        test "${actual%% *}" = "$digest" || fail "wrong hash for $file"
        printf '%s %s\n' "$role" "$file"
    done
} <"$packet/manifest.tsv" >rows
awk '$1 == "source" { print $2 }' rows >source-order
diff - source-order <<'EXPECTED'
source-1.txt
source-2.txt
EXPECTED
sort rows >sorted
diff - sorted <<'EXPECTED'
context context-1.txt
evaluation evaluation.md
instructions instructions.md
provenance provenance-1.md
provenance provenance-2.md
purpose purpose.txt
source source-1.txt
source source-2.txt
template template.md
EXPECTED

printf 'Existing work\n' >"$packet/draft.md"
cp -R "$packet" snapshot
second=$(prepare demo 'Another run' --source a.txt a.md)
test "$packet" != "$second"
test -f "$second/READY"
test ! -e "$second/context-1.txt"
reject ../escape purpose --source a.txt a.md
reject bad purpose --source a.txt missing
reject bad purpose --source a.txt a.md --context missing
reject bad purpose --context a.txt
reject bad purpose --source a.txt
test "$(find discovery/local -name READY -print | wc -l)" -eq 2
diff -r snapshot "$packet"
diff -r original 'thread notes'
test -z "$(find . -name EXECUTED -print)"
echo 'PASS: packet integrity, selection, versioning, rejected inputs and inert source text.'

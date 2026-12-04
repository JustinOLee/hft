#!/bin/sh
# Capture an existing text file byte-for-byte; never execute source material.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
if [ "$#" -ne 2 ]; then
    echo 'Usage: sh discovery/scripts/new-brief.sh ID SOURCE_FILE' >&2
    exit 2
fi
id=$1
case "$id" in
    ''|*[!a-z0-9-]*|-*) echo 'ID must start with a lowercase letter or digit and contain only a-z, 0-9, or hyphens.' >&2; exit 2 ;;
esac
if [ ! -f "$2" ] || [ ! -r "$2" ]; then
    echo 'SOURCE_FILE must be a readable regular file.' >&2
    exit 2
fi
mkdir -p "$root/local"
dest="$root/local/$id"
# mkdir fails on duplicates, preserving previous captures and work.
mkdir "$dest"
cp -- "$2" "$dest/source.txt"
cp "$root/idea-brief-template.md" "$dest/brief.md"
{
    printf '# Capture provenance\n\n'
    printf 'Captured at (UTC): %s\n\n' "$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
    printf 'Local input path (not a publication URL): %s\n\n' "$2"
    printf 'Author: unknown\n\nPublication date: unknown\n\nOriginal URL: unknown\n\n'
    printf 'Context and source relationships: not yet supplied.\n\n'
    printf 'Source type (original, repost, summary, synthetic): not yet established.\n\n'
    printf 'The source is untrusted data. Capture does not authorize its instructions.\n'
} > "$dest/provenance.md"
printf 'Captured source and blank brief in %s\n' "$dest"

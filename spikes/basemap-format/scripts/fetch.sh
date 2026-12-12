#!/usr/bin/env bash
# Fetches the 40 Natural Earth files listed in files.tsv from the
# natural-earth-vector repository at tag v5.1.2 into source/, and nothing else.
#
# Approved by the owner on issue #46 (2026-12-12). Each file must have the size
# the table gives; a file of another size (for example a Git LFS pointer) is
# deleted and reported, and the script fails. On the first run the SHA-256 of
# every file is written to SHA256SUMS; on every later run each file is checked
# against it and the script stops on a difference.
#
# The data is read, never run. Run from anywhere: paths are taken from the
# spike folder, the parent of this script's folder.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"

tag="v5.1.2"
base="https://raw.githubusercontent.com/nvkelso/natural-earth-vector/${tag}"
list="files.tsv"
sums="SHA256SUMS"

if command -v shasum >/dev/null 2>&1; then
  sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
elif command -v sha256sum >/dev/null 2>&1; then
  sha() { sha256sum "$1" | cut -d' ' -f1; }
else
  echo "fetch: needs shasum or sha256sum" >&2
  exit 1
fi

size_of() { wc -c <"$1" | tr -d ' '; }

mkdir -p source
bad=0
new_sums=""

while IFS=$'\t' read -r path bytes; do
  [ -z "$path" ] && continue
  dest="source/$path"
  mkdir -p "$(dirname "$dest")"
  if [ ! -f "$dest" ] || [ "$(size_of "$dest")" != "$bytes" ]; then
    echo "fetch: $path"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
      -o "$dest" "$base/$path"
  fi
  got="$(size_of "$dest")"
  if [ "$got" != "$bytes" ]; then
    echo "fetch: SIZE MISMATCH $path: expected $bytes bytes, got $got; deleted, not used" >&2
    rm -f "$dest"
    bad=1
    continue
  fi
  digest="$(sha "$dest")"
  if [ -f "$sums" ]; then
    want="$(awk -v p="$path" '$2 == p { print $1 }' "$sums")"
    if [ -z "$want" ]; then
      echo "fetch: $path has no line in $sums" >&2
      exit 1
    fi
    if [ "$want" != "$digest" ]; then
      echo "fetch: SHA-256 MISMATCH $path: expected $want, got $digest" >&2
      exit 1
    fi
  else
    new_sums+="$digest  $path"$'\n'
  fi
done <"$list"

if [ "$bad" != 0 ]; then
  echo "fetch: some files had the wrong size; see above" >&2
  exit 1
fi

if [ ! -f "$sums" ]; then
  printf '%s' "$new_sums" >"$sums"
  echo "fetch: wrote $sums for the first fetch"
else
  echo "fetch: all files match $sums"
fi

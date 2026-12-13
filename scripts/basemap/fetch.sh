#!/usr/bin/env bash
# The Natural Earth sources of the basemap tiers (issue #47, ADR-0021, ADR-0055).
#
#   scripts/basemap/fetch.sh            download what is missing, then check every file
#   scripts/basemap/fetch.sh --verify   download nothing; check the files present
#   scripts/basemap/fetch.sh --verify --dir DIR   check the files in DIR instead
#
# The files are the 40 that the owner approved on issue #46, listed in
# files.tsv (path and size) with their SHA-256 in SHA256SUMS. They come from
# the natural-earth-vector repository at tag v5.1.2, over HTTPS only, into
# assets/basemap/source/ (git-ignored). A path that is not in files.tsv, or
# does not look like a Natural Earth 1:10m file, is refused. Each file is
# checked for its size, then its SHA-256. A download that fails either check
# is deleted and the script fails; with --verify a file that fails is
# reported and left alone, and the script fails.
#
# The data is untrusted: it is read, never run. Paths are taken from this
# script's folder, so it runs from anywhere.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"

tag="v5.1.2"
base="https://raw.githubusercontent.com/nvkelso/natural-earth-vector/${tag}"
list="$here/files.tsv"
sums="$here/SHA256SUMS"
dir="$root/assets/basemap/source"
verify=0

while [ $# -gt 0 ]; do
  case "$1" in
    --verify) verify=1 ;;
    --dir)
      [ $# -ge 2 ] || { echo "fetch: --dir needs a folder" >&2; exit 2; }
      dir="$2"
      shift
      ;;
    *)
      echo "usage: fetch.sh [--verify] [--dir DIR]" >&2
      exit 2
      ;;
  esac
  shift
done

if command -v shasum >/dev/null 2>&1; then
  sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
elif command -v sha256sum >/dev/null 2>&1; then
  sha() { sha256sum "$1" | cut -d' ' -f1; }
else
  echo "fetch: needs shasum or sha256sum" >&2
  exit 1
fi

size_of() { wc -c <"$1" | tr -d ' '; }

# Only Natural Earth 1:10m shapefile parts, with no way out of the folder.
valid_path() {
  [[ "$1" =~ ^10m_(cultural|physical)/ne_10m_[a-z0-9_]+\.(shp|shx|dbf|prj|cpg)$ ]]
}

want_sum() { awk -v p="$1" '$2 == p { print $1 }' "$sums"; }

bad=0
checked=0
while IFS=$'\t' read -r path bytes; do
  path="${path%$'\r'}"
  bytes="${bytes%$'\r'}"
  [ -z "$path" ] && continue
  if ! valid_path "$path"; then
    echo "fetch: REFUSED $path: not a Natural Earth 1:10m file path" >&2
    exit 1
  fi
  want="$(want_sum "$path")"
  if [ -z "$want" ]; then
    echo "fetch: REFUSED $path: no line in SHA256SUMS" >&2
    exit 1
  fi
  dest="$dir/$path"
  if [ ! -f "$dest" ]; then
    if [ "$verify" = 1 ]; then
      echo "fetch: MISSING $path" >&2
      bad=1
      continue
    fi
    mkdir -p "$(dirname "$dest")"
    echo "fetch: $path"
    curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
      --tlsv1.2 -o "$dest.part" "$base/$path"
    mv "$dest.part" "$dest"
  fi
  got="$(size_of "$dest")"
  if [ "$got" != "$bytes" ]; then
    echo "fetch: SIZE MISMATCH $path: expected $bytes bytes, got $got" >&2
    [ "$verify" = 1 ] || { rm -f "$dest"; echo "fetch: deleted $path" >&2; }
    bad=1
    continue
  fi
  digest="$(sha "$dest")"
  if [ "$digest" != "$want" ]; then
    echo "fetch: SHA-256 MISMATCH $path: expected $want, got $digest" >&2
    [ "$verify" = 1 ] || { rm -f "$dest"; echo "fetch: deleted $path" >&2; }
    bad=1
    continue
  fi
  checked=$((checked + 1))
done <"$list"

if [ "$bad" != 0 ]; then
  echo "fetch: FAILED: some files are missing or do not match; see above" >&2
  exit 1
fi
echo "fetch: all $checked files match files.tsv and SHA256SUMS"

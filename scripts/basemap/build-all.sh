#!/usr/bin/env bash
# Builds the basemap tiers and their manifest from the Natural Earth sources
# (issue #47, ADR-0055). Downloads nothing: run fetch.sh first if the sources
# are missing from assets/basemap/source/.
#
#   scripts/basemap/build-all.sh [OUT_DIR]     OUT_DIR defaults to assets/basemap
#
# 1. fetch.sh --verify: every source file must match files.tsv and SHA256SUMS
# 2. build.mjs: mapshaper writes each tier's TopoJSON to scripts/basemap/out/
# 3. convert.mjs (topo2rbt.mjs): each tier's RBT1 file, tier-a.rbt, tier-b.rbt, tier-c.rbt
# 4. manifest.mjs: manifest.json, read back from the tier files
# 5. aliases.mjs: alternate Natural Earth names by tier C feature
#
# Needs Node (CI uses 22) and `npm ci --ignore-scripts` in scripts/basemap.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
dest="${1:-$root/assets/basemap}"
mkdir -p "$dest"
dest="$(cd "$dest" && pwd)"

if [ ! -d "$here/node_modules/mapshaper" ]; then
  echo "build-all: run 'npm ci --ignore-scripts' in scripts/basemap first" >&2
  exit 1
fi

"$here/fetch.sh" --verify
node "$here/build.mjs"

node "$here/convert.mjs" "$dest"
node "$here/manifest.mjs" "$dest"
node "$here/aliases.mjs" "$dest" "$root/assets/basemap/source"
echo "build-all: done; tiers, aliases.tsv and manifest.json in $dest"

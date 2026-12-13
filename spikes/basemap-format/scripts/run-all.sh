#!/usr/bin/env bash
# Runs the whole spike: checks the sources, builds every candidate, converts
# the custom format, measures sizes, slivers and timings, and draws the
# evidence captures. Results go to out/ (git-ignored); captures to evidence/
# (PNGs are git-ignored). Run from anywhere; needs node, npm and cargo.
#
#   scripts/run-all.sh [runs]     runs: timing repetitions, default 9
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"
runs="${1:-9}"

scripts/fetch.sh
[ -d node_modules ] || npm ci --ignore-scripts

node scripts/build.mjs
node scripts/build.mjs --per-feature

export CARGO_PROFILE_DEV_DEBUG=0
(cd reader && cargo build --release --locked)
bin="reader/target/release/basemap-format-spike"

ne="countries,admin1,admin1_lines,admin2,lakes,rivers,roads,places"
mkdir -p out/rbt evidence
# The coordinate grid of each tier, in degrees (as in scripts/build.mjs).
grid_of() {
  case "$1" in
    A) echo 0.001 ;;
    B) echo 0.0001 ;;
    C) echo 0.0001 ;;
  esac
}

{
  for t in A B C; do
    grid="$(grid_of "$t")"
    "$bin" convert "out/topo-raw/$t.json" "out/rbt/$t.rbt" "$grid" "$ne"
    gzip -9 -k -f "out/rbt/$t.rbt"
  done
} >out/convert.txt

{
  for t in A B C; do
    grid="$(grid_of "$t")"
    "$bin" layer-sizes "out/topo-raw/$t.json" "$grid" "$ne,admin1_inner"
    echo
  done
  echo "Tier C at a finer grid (0.00001 degrees):"
  "$bin" layer-sizes out/topo-raw/C.json 0.00001 "$ne,admin1_inner"
  echo
  # The admin-1 choice for tier C, whole-tier sizes of the custom format.
  echo "Tier C admin-1 variants at 0.0001 degrees:"
  "$bin" convert out/topo-raw/C.json out/c-lines-only.rbt 0.0001 countries,admin1_lines,admin2,lakes,rivers,roads,places | sed -n 1p
  "$bin" convert out/topo-raw/C.json out/c-polygons-and-lines.rbt 0.0001 "$ne" | sed -n 1p
  "$bin" convert out/topo-raw/C.json out/c-polygons-derived-lines.rbt 0.0001 countries,admin1,admin1_inner,admin2,lakes,rivers,roads,places | sed -n 1p
} >out/layer-sizes.txt

node scripts/sizes.mjs >out/sizes.md
node scripts/gaps.mjs >out/gaps.txt

"$bin" bench out "$runs" "$ne" >out/bench.md

"$bin" render-gaps out/per-feature/geojson/A/countries.json out/geojson/A/countries.json \
  evidence/tier-a-slivers-alps.png 10.5 46.5 7
"$bin" render-gaps out/per-feature/geojson/A/countries.json out/geojson/A/countries.json \
  evidence/tier-a-slivers-europe.png 15 48 5
"$bin" render out/rbt/A.rbt evidence/world-tier-a.png 0 20 2.5
"$bin" render out/rbt/C.rbt evidence/new-york-z8-tier-c.png -74 40.7 8

echo "done: see out/convert.txt, out/sizes.md, out/layer-sizes.txt, out/gaps.txt, out/bench.md and evidence/"

#!/usr/bin/env bash
# Prints mapshaper's summary of every source layer: geometry type, record
# count, bounds and fields. For choosing which attributes the tiers keep.
set -euo pipefail
cd "$(dirname "$0")/.."
for shp in ./source/10m_cultural/*.shp ./source/10m_physical/*.shp; do
  npx mapshaper "$shp" -info 2>&1
done

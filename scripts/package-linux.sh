#!/usr/bin/env bash
# Build a self-contained application directory. GTK, WebKitGTK and the
# graphics stack come from the system (docs/linux.md).
set -euo pipefail

if [[ $(uname -s) != Linux || $# -gt 1 || ( $# -eq 1 && $1 != --debug ) ]]; then
    echo "Usage on Linux: scripts/package-linux.sh [--debug]" >&2
    exit 2
fi
cd "$(dirname "$0")/.."

if [[ $# == 0 ]]; then
    (cd crates/relatitor/web && npm ci && npm run build) >&2
    cargo build --locked --release -p relatitor >&2
    profile=release
else
    # CI exercises the same layout with the debug binary it already built.
    profile=debug
fi
binary="${CARGO_TARGET_DIR:-target}/$profile/relatitor"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/Relatitor"
install -m 755 "$binary" "$stage/Relatitor/relatitor"
install -m 644 LICENSE assets/fonts/*-OFL.txt "$stage/Relatitor/"
install -m 644 docs/linux.md "$stage/Relatitor/README.md"
install -m 644 assets/brand/README.md "$stage/Relatitor/BRAND.md"
for package in base interaction-handlers; do
    install -m 644 "crates/relatitor/web/node_modules/@neo4j-nvl/$package/LICENSE.txt" \
        "$stage/Relatitor/NVL-$package-LICENSE.txt"
done

mkdir -p dist
archive="dist/Relatitor-linux-$(uname -m)-$profile.tar.gz"
tar -czf "$archive" -C "$stage" Relatitor
printf '%s\n' "$archive"

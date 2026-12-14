#!/usr/bin/env bash
# Run from the repository root. Only the workflow's presence flags are used.
set -euo pipefail

export HAS_MACOS_SIGNING_IDENTITY=true HAS_APPLE_ID=true HAS_APPLE_TEAM_ID=true HAS_APPLE_APP_SPECIFIC_PASSWORD=true
scripts/package-macos.sh --check-notarisation

for name in MACOS_SIGNING_IDENTITY APPLE_ID APPLE_TEAM_ID APPLE_APP_SPECIFIC_PASSWORD; do
    if output="$(env "HAS_$name=false" scripts/package-macos.sh --check-notarisation 2>&1)"; then
        echo "Expected a missing $name to fail" >&2
        exit 1
    fi
    if [[ "$output" != *"Missing repository secret $name."* ]]; then
        echo "Expected an error naming $name, got '$output'" >&2
        exit 1
    fi
done

#!/usr/bin/env bash
# Verify the bundle before notarisation and again before upload (#200).
# Only the release workflow's second check opens a window.
set -euo pipefail

if [[ $# -ne 1 && ( $# -ne 2 || "$2" != --launch ) ]]; then
    echo "usage: $0 APP [--launch]" >&2
    exit 2
fi
app="$1"
binary="$app/Contents/MacOS/relatitor"

codesign --verify --strict --verbose=2 "$app"

# The bundle must run on a Mac with no Rust, Node or Homebrew.
foreign="$(otool -L "$binary" | awk 'NR > 1 && $1 !~ /^\/(System\/Library|usr\/lib)\//')"
if [[ -n "$foreign" ]]; then
    echo "The binary links libraries outside the system:" >&2
    echo "$foreign" >&2
    exit 1
fi

# Check the generated Finder association, including the literal dotted tag key.
plutil -convert json -o - "$app/Contents/Info.plist" | node -e '
const assert = require("node:assert/strict");
const info = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
const uti = "io.github.johnymontana.relatitor.relate-database";
assert.deepEqual(info.UTImportedTypeDeclarations, [{
    UTTypeIdentifier: uti,
    UTTypeDescription: "Relate Database",
    UTTypeConformsTo: ["public.data", "public.database"],
    UTTypeTagSpecification: {"public.filename-extension": ["rl"]},
}]);
assert.deepEqual(info.CFBundleDocumentTypes, [{
    CFBundleTypeName: "Relate Database",
    CFBundleTypeRole: "Editor",
    LSHandlerRank: "Default",
    LSItemContentTypes: [uti],
}]);
'

if [[ $# -eq 1 ]]; then
    exit 0
fi

settings="$(mktemp -d)"
pid=
cleanup() {
    if [[ -n "$pid" ]]; then
        kill -KILL "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    rm -rf "$settings"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Run the executable directly so we can check and stop this exact process.
"$binary" --settings-dir "$settings" &
pid=$!
sleep 5
if ! kill -0 "$pid" 2>/dev/null; then
    status=0
    wait "$pid" || status=$?
    pid=
    echo "Relatitor exited during startup (status $status)." >&2
    exit 1
fi

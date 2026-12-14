#!/usr/bin/env bash
# Run from the repository root. Exercise the release gate without building the app or opening a window.
set -euo pipefail

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export PATH="$tmp:$PATH"
export report="$tmp/launch"
app="$tmp/Relatitor.app"
mkdir -p "$app/Contents/MacOS"

cat > "$tmp/codesign" <<'STUB'
#!/usr/bin/env bash
[[ "$1" == --verify && "${signature:-valid}" == valid ]]
STUB
cat > "$tmp/otool" <<'STUB'
#!/usr/bin/env bash
[[ "$1" == -L && "$2" == */Contents/MacOS/relatitor ]] || exit 1
echo "$2:"
echo "    /System/Library/Frameworks/AppKit.framework/AppKit"
echo "    ${library:-/usr/lib/libSystem.B.dylib}"
STUB
cat > "$app/Contents/MacOS/relatitor" <<'STUB'
#!/usr/bin/env bash
[[ "$1" == --settings-dir && -d "$2" ]] || exit 2
echo "$$ $2" > "$report"
if [[ "${early:-}" == yes ]]; then
    exit 0
fi
exec sleep 60
STUB
chmod +x "$tmp/codesign" "$tmp/otool" "$app/Contents/MacOS/relatitor"

check=(bash packaging/macos/check-bundle.sh "$app" --launch)
if signature=invalid "${check[@]}"; then
    echo "Expected an invalid signature to fail before launch" >&2
    exit 1
fi
[[ ! -e "$report" ]]

if output="$(library=/opt/homebrew/lib/foreign.dylib "${check[@]}" 2>&1)"; then
    echo "Expected a non-system library to fail before launch" >&2
    exit 1
fi
[[ "$output" == */opt/homebrew/lib/foreign.dylib* && ! -e "$report" ]]

if output="$(early=yes "${check[@]}" 2>&1)"; then
    echo "Expected even an exit with status 0 to fail during startup" >&2
    exit 1
fi
[[ "$output" == *"exited during startup (status 0)"* ]]
read -r pid settings < "$report"
[[ ! -e "$settings" ]]

: > "$report"
SECONDS=0
"${check[@]}"
[[ $SECONDS -ge 5 ]]
read -r pid settings < "$report"
if kill -0 "$pid" 2>/dev/null || [[ -e "$settings" ]]; then
    echo "The smoke test left the app or its settings behind" >&2
    exit 1
fi

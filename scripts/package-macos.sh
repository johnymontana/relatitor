#!/usr/bin/env bash
# Builds the macOS app bundle and its zip (issue #38). See docs/release.md.
#
#   scripts/package-macos.sh
#   scripts/package-macos.sh --check-notarisation   (release workflow, flags only)
#
# Writes dist/Relatitor.app and dist/Relatitor-<version>-macos-<arch>.zip. Needs
# macOS, the Rust toolchain from rust-toolchain.toml, and Node and npm (for the
# graph surface web bundle only).
#
# Steps: build the web bundle, build the release binary, render the app icon from
# assets/brand/relate-app-icon.svg (only scaled, ADR-0044), assemble the bundle,
# sign it, notarise it if it can, and zip it.
#
# Signing reads environment variables, which the release workflow sets from
# repository secrets. None is ever printed.
#
#   MACOS_SIGNING_IDENTITY       a Developer ID Application identity in a keychain
#                                this script can use. Unset: ad-hoc signed.
#   APPLE_ID, APPLE_TEAM_ID,     with a signing identity, the bundle is notarised
#   APPLE_APP_SPECIFIC_PASSWORD  and the ticket stapled. Any unset: not notarised.
#
# Exit codes: 0 done, 1 a step failed, 2 not on macOS or a bad argument.

set -euo pipefail

# On a signed version tag, check before the workflow imports the certificate
# or builds anything. This step receives only presence flags, never secrets.
if [[ $# -eq 1 && "$1" == --check-notarisation ]]; then
    for name in MACOS_SIGNING_IDENTITY APPLE_ID APPLE_TEAM_ID APPLE_APP_SPECIFIC_PASSWORD; do
        flag="HAS_$name"
        if [[ "${!flag:-}" != true ]]; then
            echo "package-macos.sh: signed release tags require notarisation. Missing repository secret $name." >&2
            exit 1
        fi
    done
    exit 0
fi

# The bundle identifier, chosen by the owner on 2026-12-12 (issue #156, #272). It
# must not change after the first signed release: macOS keys saved window state,
# preferences, Gatekeeper records and keychain access to it.
BUNDLE_ID="io.github.johnymontana.relatitor"

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "package-macos.sh: this builds the macOS app bundle and runs only on macOS." >&2
    exit 2
fi
if [[ $# -ne 0 ]]; then
    echo "usage: scripts/package-macos.sh [--check-notarisation]   (see docs/release.md)" >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

DIST="dist"
APP="$DIST/Relatitor.app"
ICONSET="$DIST/AppIcon.iconset"
BINARY="target/release/relatitor"

step() { printf '\n==> %s\n' "$*"; }

# The workspace version, from [workspace.package] in Cargo.toml.
VERSION="$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)"
if [[ -z "$VERSION" ]]; then
    echo "package-macos.sh: no version found under [workspace.package] in Cargo.toml" >&2
    exit 1
fi

step "Building the graph surface web bundle"
(cd crates/relatitor/web && npm ci && npm run build)

step "Building the release binary"
cargo build --release -p relatitor --locked

ARCH="$(lipo -archs "$BINARY")"
ARCH="${ARCH// /-}"
MIN_MACOS="$(otool -l "$BINARY" | awk '/LC_BUILD_VERSION/ { found = 1 } found && $1 == "minos" && !done { print $2; done = 1 }')"
if [[ -z "$MIN_MACOS" ]]; then
    echo "package-macos.sh: cannot read the minimum macOS version from $BINARY" >&2
    exit 1
fi

# The bundle must run on a Mac with no Rust, Node or Homebrew: only system libraries.
FOREIGN="$(otool -L "$BINARY" | tail -n +2 | awk '{ print $1 }' | grep -v -E '^(/System/Library/|/usr/lib/)' || true)"
if [[ -n "$FOREIGN" ]]; then
    echo "package-macos.sh: the binary links libraries outside the system:" >&2
    echo "$FOREIGN" >&2
    exit 1
fi

step "Rendering the app icon"
rm -rf "$ICONSET"
cargo run -p relatitor --example app_icon --locked -- assets/brand/relate-app-icon.svg "$ICONSET"

step "Assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BINARY" "$APP/Contents/MacOS/relatitor"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"
sed -e "s/@VERSION@/$VERSION/g" \
    -e "s/@BUNDLE_ID@/$BUNDLE_ID/g" \
    -e "s/@MIN_MACOS@/$MIN_MACOS/g" \
    packaging/macos/Info.plist.in > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"
if grep -q '@[A-Z_]*@' "$APP/Contents/Info.plist"; then
    echo "package-macos.sh: Info.plist still has a placeholder" >&2
    exit 1
fi
# Read the identifier back from the built bundle, so a broken template fails here.
GOT_ID="$(plutil -extract CFBundleIdentifier raw -o - "$APP/Contents/Info.plist")"
if [[ "$GOT_ID" != "$BUNDLE_ID" ]]; then
    echo "package-macos.sh: the bundle's CFBundleIdentifier is '$GOT_ID', expected '$BUNDLE_ID'" >&2
    exit 1
fi

step "Signing"
SIGNED="ad-hoc (unsigned)"
if [[ -n "${MACOS_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp \
        --entitlements packaging/macos/entitlements.plist \
        -s "$MACOS_SIGNING_IDENTITY" "$APP"
    SIGNED="Developer ID, hardened runtime"
else
    echo "MACOS_SIGNING_IDENTITY is not set: signing ad-hoc. macOS asks before opening such a build."
    codesign --force -s - "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"

NOTARISED="no"
if [[ -n "${MACOS_SIGNING_IDENTITY:-}" && -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ]]; then
    step "Notarising"
    SUBMISSION="$DIST/Relatitor-notarise.zip"
    RESULT="$DIST/notarytool-result.json"
    rm -f "$SUBMISSION" "$RESULT"
    ditto -c -k --keepParent "$APP" "$SUBMISSION"
    xcrun notarytool submit "$SUBMISSION" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_SPECIFIC_PASSWORD" \
        --wait --output-format json > "$RESULT"
    STATUS="$(plutil -extract status raw -o - "$RESULT" 2>/dev/null || echo unknown)"
    rm -f "$SUBMISSION"
    if [[ "$STATUS" != "Accepted" ]]; then
        echo "package-macos.sh: notarisation ended with status '$STATUS'. Read the log with" >&2
        echo "  xcrun notarytool log <submission id> (the id is in $RESULT)" >&2
        exit 1
    fi
    rm -f "$RESULT"
    xcrun stapler staple "$APP"
    xcrun stapler validate "$APP"
    NOTARISED="yes, ticket stapled"
elif [[ -n "${MACOS_SIGNING_IDENTITY:-}" ]]; then
    echo "APPLE_ID, APPLE_TEAM_ID or APPLE_APP_SPECIFIC_PASSWORD is not set: not notarising."
fi

step "Zipping"
ZIP="$DIST/Relatitor-$VERSION-macos-$ARCH.zip"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"

cat <<EOF

Relatitor $VERSION for macOS ($ARCH), macOS $MIN_MACOS or later
  bundle:     $APP ($BUNDLE_ID)
  zip:        $ZIP
  signed:     $SIGNED
  notarised:  $NOTARISED
EOF

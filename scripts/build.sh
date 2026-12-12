#!/usr/bin/env bash
# Builds Islet.app into ./build
#
#   ./scripts/build.sh                 # release build, ad-hoc signed
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" ./scripts/build.sh
#
# Requires the Xcode Command Line Tools (Swift 6+). Full Xcode is not needed.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
APP_NAME="Islet"
CONFIG="${CONFIG:-release}"
# Default: the local certificate from scripts/setup-signing.sh if present (keeps macOS
# permissions across rebuilds), otherwise ad hoc.
if [ -z "${SIGN_IDENTITY:-}" ]; then
    if security find-identity -p codesigning 2>/dev/null | grep -q "Islet Local Signing"; then
        SIGN_IDENTITY="Islet Local Signing"
    else
        SIGN_IDENTITY="-"
    fi
fi
APP="$ROOT/build/$APP_NAME.app"

echo "▸ Compiling ($CONFIG)…"
swift build -c "$CONFIG" --product "$APP_NAME"
BIN_DIR="$(swift build -c "$CONFIG" --show-bin-path)"

if [ ! -f "$ROOT/Resources/AppIcon.icns" ]; then
    echo "▸ Generating icon…"
    ICONSET="$(mktemp -d)/AppIcon.iconset"
    swift "$ROOT/scripts/make-icon.swift" "$ICONSET"
    iconutil -c icns "$ICONSET" -o "$ROOT/Resources/AppIcon.icns"
fi

echo "▸ Assembling bundle…"
# Assembled and signed outside the project: when it sits in a synced folder (iCloud
# Drive "Documents"), File Provider tags new folders with FinderInfo, which codesign
# rejects as "detritus" and which can't be removed there.
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
STAGED="$STAGE/$APP_NAME.app"
mkdir -p "$STAGED/Contents/MacOS" "$STAGED/Contents/Resources"
cp "$BIN_DIR/$APP_NAME" "$STAGED/Contents/MacOS/$APP_NAME"
cp "$ROOT/Resources/Info.plist" "$STAGED/Contents/Info.plist"
cp "$ROOT/Resources/AppIcon.icns" "$STAGED/Contents/Resources/AppIcon.icns"
printf 'APPL????' > "$STAGED/Contents/PkgInfo"

echo "▸ Compiling media bridge…"
# Loaded into /usr/bin/perl to read the system's Now Playing (see NowPlayingBridge.swift).
clang -fobjc-arc -O2 -Wall -Wextra -framework Foundation -dynamiclib \
    -arch arm64 -arch x86_64 -mmacosx-version-min=14.0 \
    -o "$STAGED/Contents/Resources/MediaBridge.dylib" "$ROOT/Sources/MediaBridge/MediaBridge.m"
xattr -cr "$STAGED"

echo "▸ Signing (hardened runtime, identity: $SIGN_IDENTITY)…"
SIGN_FLAGS=(--force --options runtime --entitlements "$ROOT/Resources/Islet.entitlements" --sign "$SIGN_IDENTITY")
if [ "$SIGN_IDENTITY" != "-" ] && [ "$SIGN_IDENTITY" != "Islet Local Signing" ]; then SIGN_FLAGS+=(--timestamp); fi
BRIDGE_FLAGS=(--force --options runtime --sign "$SIGN_IDENTITY")
if [ "$SIGN_IDENTITY" != "-" ] && [ "$SIGN_IDENTITY" != "Islet Local Signing" ]; then BRIDGE_FLAGS+=(--timestamp); fi
codesign "${BRIDGE_FLAGS[@]}" "$STAGED/Contents/Resources/MediaBridge.dylib"
codesign "${SIGN_FLAGS[@]}" "$STAGED"
codesign --verify --strict --verbose=1 "$STAGED"

mkdir -p "$ROOT/build"
rm -rf "$APP"
ditto --norsrc --noextattr "$STAGED" "$APP"
# The copy is checked without --strict: a synced folder may tag it with FinderInfo
# again, which doesn't touch the signed contents (packaging strips it, see package.sh).
codesign --verify "$APP"

echo "✓ $APP"

#!/usr/bin/env bash
# Builds dist/Parket-<version>-arm64.dmg on macOS (Apple Silicon).
# The app is signed ad hoc only: no Developer ID, no notarisation yet.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
say() { printf '\033[1m==> %s\033[0m\n' "$*"; }

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="dist/Parket-${VERSION}-arm64.dmg"
WORK=target/macos
APP="$WORK/Parket.app"

say "cargo build --profile dist"
cargo build --locked --profile dist -p parket-app

say "Assemble $APP"
rm -rf "$WORK"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
install -m 755 target/dist/parket "$APP/Contents/MacOS/parket"
sed "s/@VERSION@/$VERSION/g" tools/package/macos/Info.plist > "$APP/Contents/Info.plist"

# parket.icns from the PNGs (the 1024 px size is scaled up from 512).
ICONSET="$WORK/parket.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    cp "assets/icons/parket-$size.png" "$ICONSET/icon_${size}x${size}.png"
done
cp assets/icons/parket-32.png "$ICONSET/icon_16x16@2x.png"
cp assets/icons/parket-64.png "$ICONSET/icon_32x32@2x.png"
cp assets/icons/parket-256.png "$ICONSET/icon_128x128@2x.png"
cp assets/icons/parket-512.png "$ICONSET/icon_256x256@2x.png"
sips -z 1024 1024 assets/icons/parket-512.png --out "$ICONSET/icon_512x512@2x.png" >/dev/null
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/parket.icns"

codesign --force --deep --sign - "$APP"

say "hdiutil → $OUT"
STAGE="$WORK/dmg"
mkdir -p "$STAGE" dist
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$OUT"
hdiutil create -volname "Parket $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$OUT"
say "Done: $OUT ($(du -h "$OUT" | cut -f1))"

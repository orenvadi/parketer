#!/usr/bin/env bash
# Builds dist/parketer-<version>-linux-x86_64.AppImage.
#
#   tools/package/appimage.sh            # build in Ubuntu 22.04 (docker): glibc <= 2.35
#   tools/package/appimage.sh --native   # build on this machine: needs this glibc
#   ... --appdir-only                    # stop after target/appimage/Parketer.AppDir
#
# The binary comes from the `dist` profile (fat LTO). appimagetool and the
# AppImage runtime are downloaded once into ~/.cache/parketer-tools and
# checked against the SHA-256 sums below; the squashfs is zstd-compressed.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

MODE=docker
APPDIR_ONLY=0
for arg in "$@"; do
    case "$arg" in
        --native) MODE=native ;;
        --appdir-only) APPDIR_ONLY=1 ;;
        *) die "unknown option: $arg" ;;
    esac
done
MAX_GLIBC=2.35

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="dist/parketer-${VERSION}-linux-x86_64.AppImage"
TOOLS="${PARKETER_TOOLS_DIR:-$HOME/.cache/parketer-tools}"

APPIMAGETOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
APPIMAGETOOL_SHA=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d


# Downloads $1 to $2 unless it is already there with the sum $3.
fetch() {
    local url=$1 file=$2 sum=$3
    if [ -f "$file" ] && echo "$sum  $file" | sha256sum -c --status; then
        return
    fi
    say "Downloading $(basename "$file")"
    mkdir -p "$(dirname "$file")"
    curl -fL --retry 3 -o "$file.part" "$url"
    echo "$sum  $file.part" | sha256sum -c --status \
        || { rm -f "$file.part"; die "checksum mismatch for $url"; }
    mv "$file.part" "$file"
    chmod +x "$file"
}

# ---- 1. the binary ------------------------------------------------------
if [ "$MODE" = docker ]; then
    command -v docker >/dev/null || die "docker is not installed (or use --native)"
    docker info >/dev/null 2>&1 \
        || die "the docker daemon is not running: sudo systemctl start docker (or use --native)"
    say "Build image parketer-build:22.04"
    docker build -q -t parketer-build:22.04 tools/package >/dev/null
    say "cargo build --profile dist (Ubuntu 22.04)"
    mkdir -p "$HOME/.cargo/registry"
    docker run --rm -u "$(id -u):$(id -g)" \
        -v "$ROOT:/src" -v "$HOME/.cargo/registry:/opt/cargo/registry" \
        -e CARGO_TARGET_DIR=/src/target/ubuntu-22.04 -e HOME=/tmp \
        parketer-build:22.04 cargo build --locked --profile dist -p parketer-app
    BIN=target/ubuntu-22.04/dist/parketer
else
    say "cargo build --profile dist (this machine)"
    cargo build --locked --profile dist -p parketer-app
    BIN=target/dist/parketer
fi

GLIBC="$(objdump -T "$BIN" | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' \
    | sed 's/GLIBC_//' | sort -V | tail -1)"
say "Highest glibc symbol: $GLIBC"
if [ "$(printf '%s\n%s\n' "$GLIBC" "$MAX_GLIBC" | sort -V | tail -1)" != "$MAX_GLIBC" ]; then
    if [ "$MODE" = docker ]; then
        die "the binary needs glibc $GLIBC, more than $MAX_GLIBC"
    fi
    echo "warning: this AppImage needs glibc $GLIBC and will not start on Ubuntu 22.04" >&2
fi

# ---- 2. AppDir ----------------------------------------------------------
APPDIR=target/appimage/Parketer.AppDir
say "Assemble $APPDIR"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/mime/packages" "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m 755 "$BIN" "$APPDIR/usr/bin/parketer"
install -m 644 assets/parketer.desktop "$APPDIR/usr/share/applications/parketer.desktop"
install -m 644 assets/parketer-mime.xml "$APPDIR/usr/share/mime/packages/parketer.xml"
for size in 16 32 48 64 128 256 512; do
    dir="$APPDIR/usr/share/icons/hicolor/${size}x${size}/apps"
    mkdir -p "$dir"
    install -m 644 "assets/icons/parketer-$size.png" "$dir/parketer.png"
done
install -m 644 assets/icons/parketer.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/parketer.svg"
# The AppImage spec: desktop file, icon and AppRun at the top.
cp assets/parketer.desktop "$APPDIR/parketer.desktop"
cp assets/icons/parketer-256.png "$APPDIR/parketer.png"
ln -s parketer.png "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/parketer" "$@"
APPRUN
chmod 755 "$APPDIR/AppRun"

if [ "$APPDIR_ONLY" = 1 ]; then
    say "AppDir ready: $APPDIR (run $APPDIR/AppRun to try it)"
    exit 0
fi

# ---- 3. AppImage --------------------------------------------------------
fetch "$APPIMAGETOOL_URL" "$TOOLS/appimagetool-1.9.1-x86_64.AppImage" "$APPIMAGETOOL_SHA"
fetch "$RUNTIME_URL" "$TOOLS/runtime-20251108-x86_64" "$RUNTIME_SHA"
mkdir -p dist
rm -f "$OUT"
say "appimagetool → $OUT"
# Extract-and-run: no FUSE needed to run appimagetool itself.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 VERSION="$VERSION" \
    "$TOOLS/appimagetool-1.9.1-x86_64.AppImage" --no-appstream --comp zstd \
    --runtime-file "$TOOLS/runtime-20251108-x86_64" "$APPDIR" "$OUT"
say "Done: $OUT ($(du -h "$OUT" | cut -f1), glibc >= $GLIBC)"

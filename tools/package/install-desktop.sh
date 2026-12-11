#!/usr/bin/env bash
# Installs the AppImage for the current user (nothing system-wide):
#   ~/Applications/Parket.AppImage
#   ~/.local/share/applications/parket.desktop   ("Open with" for .parquet)
#   ~/.local/share/icons/hicolor/*/apps/parket.*
#   ~/.local/share/mime/packages/parket.xml      (the Parquet file type)
# Parket is offered for .parquet files but not made the default app.
#
#   tools/package/install-desktop.sh [path/to/Parket-*.AppImage]
#   tools/package/install-desktop.sh --uninstall
#
# XDG_DATA_HOME and PARKET_APPS_DIR change where things go (for testing).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS="${PARKET_APPS_DIR:-$HOME/Applications}"
TARGET="$APPS/Parket.AppImage"
SIZES="16 32 48 64 128 256 512"

refresh() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$DATA/applications" || true
    command -v update-mime-database >/dev/null && update-mime-database "$DATA/mime" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -f -t "$DATA/icons/hicolor" || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$TARGET" "$DATA/applications/parket.desktop" "$DATA/mime/packages/parket.xml" \
        "$DATA/icons/hicolor/scalable/apps/parket.svg"
    for size in $SIZES; do
        rm -f "$DATA/icons/hicolor/${size}x${size}/apps/parket.png"
    done
    refresh
    echo "Parket removed (settings in ~/.config/parket are kept)."
    exit 0
fi

APPIMAGE="${1:-$(ls -t "$ROOT"/dist/Parket-*-x86_64.AppImage 2>/dev/null | head -1)}"
[ -n "$APPIMAGE" ] && [ -f "$APPIMAGE" ] || {
    echo "error: no AppImage found; run 'just appimage' first or pass its path" >&2
    exit 1
}

mkdir -p "$APPS" "$DATA/applications" "$DATA/mime/packages" "$DATA/icons/hicolor/scalable/apps"
install -m 755 "$APPIMAGE" "$TARGET"
sed -e "s|^Exec=.*|Exec=\"$TARGET\" %F|" -e "/^Exec=/a TryExec=$TARGET" \
    "$ROOT/assets/parket.desktop" > "$DATA/applications/parket.desktop"
install -m 644 "$ROOT/assets/parket-mime.xml" "$DATA/mime/packages/parket.xml"
for size in $SIZES; do
    mkdir -p "$DATA/icons/hicolor/${size}x${size}/apps"
    install -m 644 "$ROOT/assets/icons/parket-$size.png" "$DATA/icons/hicolor/${size}x${size}/apps/parket.png"
done
install -m 644 "$ROOT/assets/icons/parket.svg" "$DATA/icons/hicolor/scalable/apps/parket.svg"
refresh
echo "Parket installed: $TARGET"
echo "It appears in the application menu and under \"Open with\" for .parquet files."

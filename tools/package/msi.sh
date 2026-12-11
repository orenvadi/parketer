#!/usr/bin/env bash
# Builds dist/Parket-<version>-x86_64.msi on Windows (Git Bash).
# Needs the WiX tool: dotnet tool install --global wix --version 6.0.2
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
say() { printf '\033[1m==> %s\033[0m\n' "$*"; }

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="dist/Parket-${VERSION}-x86_64.msi"

say "cargo build --profile dist"
cargo build --locked --profile dist -p parket-app

mkdir -p dist
say "wix build → $OUT"
wix build -arch x64 \
    -d Version="$VERSION" \
    -d ExePath=target/dist/parket.exe \
    -d IconPath=assets/icons/parket.ico \
    -o "$OUT" tools/package/windows/parket.wxs
say "Done: $OUT ($(du -h "$OUT" | cut -f1))"

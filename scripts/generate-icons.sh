#!/usr/bin/env bash
# Regenerate apps/desktop/assets icons from the master image.
#
# Usage: scripts/generate-icons.sh [source.png]
# Default source: ./Nexthrum.png (square PNG, 8-bit RGB/RGBA, ideally >= 1024px).
# The master is normalized for each platform (Windows 92%, tray 94%, macOS 80.5%).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PYTHON="${PYTHON:-python3}"
SOURCE="${1:-$ROOT/Nexthrum.png}"
OUT="$ROOT/apps/desktop/assets"
if [[ ! -f "$SOURCE" ]]; then
  echo "Icon source not found: $SOURCE" >&2
  exit 1
fi

read -r WIDTH HEIGHT <<<"$(sips -g pixelWidth -g pixelHeight "$SOURCE" | awk '/pixel/ {print $2}' | paste -sd' ' -)"
if [[ "$WIDTH" != "$HEIGHT" || "$WIDTH" -lt 1024 ]]; then
  echo "Icon source must be square and at least 1024px, got ${WIDTH}x${HEIGHT}" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"

normalize() { # canvas content output
  "$PYTHON" "$ROOT/scripts/icon_normalize.py" "$SOURCE" "$3" --canvas "$1" --content "$2"
}

echo "==> Windows icons ($OUT)"
normalize 1024 0.92 "$WORK/windows-master.png"
for size in 16 32 48 64 128 256; do
  sips -z "$size" "$size" "$WORK/windows-master.png" --out "$WORK/ico-${size}.png" >/dev/null
done
"$PYTHON" "$ROOT/scripts/make_ico.py" "$OUT/icon.ico" "$WORK"/ico-*.png
sips -z 32 32 "$WORK/windows-master.png" --out "$OUT/32x32.png" >/dev/null
sips -z 128 128 "$WORK/windows-master.png" --out "$OUT/128x128.png" >/dev/null
sips -z 256 256 "$WORK/windows-master.png" --out "$OUT/128x128@2x.png" >/dev/null
cp "$OUT/128x128@2x.png" "$OUT/icon.png"
normalize 32 0.94 "$OUT/tray-icon.png"

echo "==> macOS icon ($OUT/AppIcon.icns)"
normalize 1024 0.805 "$WORK/macos-master.png"
ICONSET="$WORK/AppIcon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$WORK/macos-master.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$WORK/macos-master.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$OUT/AppIcon.icns"
cp "$OUT/AppIcon.icns" "$OUT/icon.icns"
ls -la "$OUT"

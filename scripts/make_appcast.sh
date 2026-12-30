#!/usr/bin/env bash
# Generate and sign the Sparkle appcast.xml for a packaged zip.
# Requires the Sparkle release tools (generate_appcast) and the EdDSA private
# key in SPARKLE_EDDSA_PRIVATE_KEY (not imported into the keychain).
#
# Usage:
#   SPARKLE_BIN=/path/to/bin SPARKLE_EDDSA_PRIVATE_KEY="..." \
#     scripts/make_appcast.sh --dist-dir dist \
#       --download-url-prefix https://github.com/OWNER/REPO/releases/download/vX.Y.Z/
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
PYTHON="${PYTHON:-python3}"

DIST_DIR="$ROOT/dist"
URL_PREFIX=""
SPARKLE_TOOLS="${SPARKLE_BIN:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dist-dir) DIST_DIR="$2"; shift 2 ;;
    --download-url-prefix) URL_PREFIX="$2"; shift 2 ;;
    --sparkle-bin) SPARKLE_TOOLS="$2"; shift 2 ;;
    -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$DIST_DIR" in /*) ;; *) DIST_DIR="$ROOT/$DIST_DIR" ;; esac
if [[ -z "$URL_PREFIX" ]]; then
  echo "error: --download-url-prefix is required" >&2
  exit 2
fi
if [[ -z "$SPARKLE_TOOLS" ]]; then
  if command -v generate_appcast >/dev/null 2>&1; then
    SPARKLE_TOOLS="$(dirname "$(command -v generate_appcast)")"
  else
    echo "error: generate_appcast not found; set SPARKLE_BIN to the Sparkle bin directory" >&2
    exit 1
  fi
fi
GENERATE_APPCAST="$SPARKLE_TOOLS/generate_appcast"
if [[ ! -x "$GENERATE_APPCAST" ]]; then
  echo "error: generate_appcast is not executable: $GENERATE_APPCAST" >&2
  exit 1
fi

VERSION="$("$PYTHON" scripts/check_version.py --version)"
BUILD_NUMBER="$("$PYTHON" scripts/check_version.py --build-number)"
ZIP_PATH="$DIST_DIR/Nexthrum-${VERSION}.zip"
if [[ ! -f "$ZIP_PATH" ]]; then
  echo "error: Sparkle archive missing: $ZIP_PATH (run scripts/package-macos.sh first)" >&2
  exit 1
fi
# generate_appcast rejects a directory with two archives of the same bundle version.
if compgen -G "$DIST_DIR/*.dmg" >/dev/null; then
  echo "error: $DIST_DIR contains a .dmg; keep DMGs in a separate directory for generate_appcast" >&2
  exit 1
fi

KEY_FILE="$(mktemp "${TMPDIR:-/tmp}/nexthrum-sparkle-key.XXXXXX")"
chmod 600 "$KEY_FILE"
trap 'rm -f "$KEY_FILE"' EXIT

if [[ -n "${SPARKLE_EDDSA_PRIVATE_KEY:-}" ]]; then
  printf '%s\n' "$SPARKLE_EDDSA_PRIVATE_KEY" > "$KEY_FILE"
elif [[ -n "${SPARKLE_ED_KEY_FILE:-}" ]]; then
  cp "$SPARKLE_ED_KEY_FILE" "$KEY_FILE"
  chmod 600 "$KEY_FILE"
else
  echo "error: SPARKLE_EDDSA_PRIVATE_KEY is not set" >&2
  exit 1
fi

rm -f "$DIST_DIR/appcast.xml"
echo "==> Generating and signing appcast for Nexthrum ${VERSION} (build ${BUILD_NUMBER})"
"$GENERATE_APPCAST" "$DIST_DIR" \
  --ed-key-file "$KEY_FILE" \
  --download-url-prefix "$URL_PREFIX"
rm -f "$KEY_FILE"
trap - EXIT

"$PYTHON" scripts/verify_release.py appcast \
  --file "$DIST_DIR/appcast.xml" \
  --version "$VERSION" \
  --build-number "$BUILD_NUMBER" \
  --url-prefix "$URL_PREFIX"
echo "==> appcast: $DIST_DIR/appcast.xml"

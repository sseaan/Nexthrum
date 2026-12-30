#!/usr/bin/env bash
# Build the macOS .app bundle, Sparkle update zip and human DMG for the Rust
# GPUI client. The executable is copied verbatim to Contents/MacOS/Nexthrum;
# Sparkle.framework is copied to Contents/Frameworks and loaded at runtime with
# dlopen (no link-time Sparkle dependency or private rpath in the binary).
#
# Usage:
#   scripts/package-macos.sh [--binary PATH] [--app-path DIR] [--dist-dir DIR]
#                            [--dmg-dir DIR] [--version V] [--no-dmg]
#
# Signing is opt-in:
#   CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY="Nexthrum Local Signing" \
#     scripts/package-macos.sh
# Without CODE_SIGNING_ALLOWED=YES the bundle is left unsigned (local/CI smoke).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PYTHON="${PYTHON:-python3}"
BINARY=""
APP_PATH="$ROOT/target/macos/Nexthrum.app"
DIST_DIR="$ROOT/dist"
DMG_DIR="$ROOT/out"
VERSION=""
NO_DMG=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --binary) BINARY="$2"; shift 2 ;;
    --app-path) APP_PATH="$2"; shift 2 ;;
    --dist-dir) DIST_DIR="$2"; shift 2 ;;
    --dmg-dir) DMG_DIR="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --no-dmg) NO_DMG=1; shift ;;
    -h|--help) sed -n '2,18p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; exit 2 ;;
  esac
done

abs_path() {
  case "$1" in
    /*) printf '%s\n' "$1" ;;
    *) printf '%s\n' "$ROOT/$1" ;;
  esac
}

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: macOS packaging must run on macOS" >&2
  exit 1
fi

APP_PATH="$(abs_path "$APP_PATH")"
DIST_DIR="$(abs_path "$DIST_DIR")"
DMG_DIR="$(abs_path "$DMG_DIR")"
if [[ -z "$VERSION" ]]; then
  VERSION="$("$PYTHON" scripts/check_version.py --version)"
fi
BUILD_NUMBER="$("$PYTHON" scripts/check_version.py --build-number)"

INFO_PLIST="$ROOT/apps/macos/Info.plist"
EXPECTED_BUNDLE_ID="com.nexthrum.app"
SPARKLE_SRC="$ROOT/apps/macos/Vendor/Sparkle.framework"
ICON_SRC="$ROOT/apps/desktop/assets/AppIcon.icns"
for required in "$INFO_PLIST" "$SPARKLE_SRC/Versions/B/Sparkle" "$ICON_SRC"; do
  if [[ ! -e "$required" ]]; then
    echo "error: required input missing: $required" >&2
    exit 1
  fi
done

# The linked SDK determines macOS appearance (see docs/release.md 4.0).
SDK_VERSION="$(xcrun --sdk macosx --show-sdk-version)"
SDK_MAJOR="${SDK_VERSION%%.*}"
if (( SDK_MAJOR < 26 )); then
  echo "error: macOS SDK ${SDK_VERSION} is too old; build with the current SDK (macOS 26+)" >&2
  exit 1
fi
echo "==> Packaging Nexthrum ${VERSION} (build ${BUILD_NUMBER}) with macOS SDK ${SDK_VERSION}"

if [[ -z "$BINARY" ]]; then
  CARGO_BIN="${CARGO_BIN:-$(command -v cargo || true)}"
  if [[ -z "$CARGO_BIN" || ! -x "$CARGO_BIN" ]]; then
    echo "error: cargo not found; install Rust or pass --binary" >&2
    exit 1
  fi
  echo "==> Building release binary (cargo build --release -p nexthrum)"
  MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}" \
    "$CARGO_BIN" build --release -p nexthrum
  BINARY="$ROOT/target/release/nexthrum"
else
  BINARY="$(abs_path "$BINARY")"
fi
if [[ ! -f "$BINARY" ]]; then
  echo "error: release binary missing: $BINARY" >&2
  exit 1
fi

echo "==> Assembling app bundle: $APP_PATH"
if [[ "$APP_PATH" != *.app ]]; then
  echo "error: --app-path must end with .app: $APP_PATH" >&2
  exit 1
fi
if [[ -e "$APP_PATH" || -L "$APP_PATH" ]]; then
  if [[ ! -d "$APP_PATH" || ! -f "$APP_PATH/Contents/Info.plist" ]]; then
    echo "error: refusing to replace path that is not an app bundle: $APP_PATH" >&2
    exit 1
  fi
  EXISTING_BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP_PATH/Contents/Info.plist" 2>/dev/null || true)"
  if [[ "$EXISTING_BUNDLE_ID" != "$EXPECTED_BUNDLE_ID" ]]; then
    echo "error: refusing to replace bundle at $APP_PATH (CFBundleIdentifier=${EXISTING_BUNDLE_ID:-<missing>}, expected ${EXPECTED_BUNDLE_ID})" >&2
    exit 1
  fi
fi
APP_NAME="$(basename "$APP_PATH")"
rm -rf "$APP_PATH"
mkdir -p "$APP_PATH/Contents/MacOS" "$APP_PATH/Contents/Resources" "$APP_PATH/Contents/Frameworks"
cp "$BINARY" "$APP_PATH/Contents/MacOS/Nexthrum"
chmod 755 "$APP_PATH/Contents/MacOS/Nexthrum"
cp "$INFO_PLIST" "$APP_PATH/Contents/Info.plist"

# Patch only the bundle copy: keep apps/macos/Info.plist stable in git.
PLIST="$APP_PATH/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Delete :DTSDKName" "$PLIST" >/dev/null 2>&1 || true
/usr/libexec/PlistBuddy -c "Add :DTSDKName string macosx${SDK_VERSION}" "$PLIST"
/usr/libexec/PlistBuddy -c "Delete :DTPlatformName" "$PLIST" >/dev/null 2>&1 || true
/usr/libexec/PlistBuddy -c "Add :DTPlatformName string macosx" "$PLIST"
/usr/libexec/PlistBuddy -c "Add :DTPlatformVersion string ${SDK_VERSION}" "$PLIST" 2>/dev/null || true
cp "$ICON_SRC" "$APP_PATH/Contents/Resources/AppIcon.icns"
ditto "$SPARKLE_SRC" "$APP_PATH/Contents/Frameworks/Sparkle.framework"
printf 'APPL????' > "$APP_PATH/Contents/PkgInfo"

echo "==> Validating Info.plist, executable, Sparkle framework and SDK"
plutil -lint "$PLIST" >/dev/null
"$PYTHON" scripts/check_version.py --verify-bundle-plist "$PLIST" --min-sdk-major 26

EXECUTABLE="$APP_PATH/Contents/MacOS/Nexthrum"
FRAMEWORK="$APP_PATH/Contents/Frameworks/Sparkle.framework"
FW_BINARY="$FRAMEWORK/Versions/B/Sparkle"
FW_INFO_PLIST="$FRAMEWORK/Versions/B/Resources/Info.plist"
EXPECTED_SPARKLE_VERSION="${EXPECTED_SPARKLE_VERSION:-2.10.0}"

if [[ "$(lipo -archs "$EXECUTABLE")" != "arm64" ]]; then
  echo "error: expected an arm64-only executable, got: $(lipo -archs "$EXECUTABLE")" >&2
  exit 1
fi
if [[ ! -L "$FRAMEWORK/Sparkle" || ! -f "$FW_BINARY" ]]; then
  echo "error: Sparkle.framework was not copied completely into Contents/Frameworks" >&2
  exit 1
fi
LINKED_LIBS="$(otool -L "$EXECUTABLE" | tail -n +2)"
if grep -Fq 'Sparkle.framework' <<<"$LINKED_LIBS"; then
  echo "error: executable links Sparkle at build time; macOS loads it with dlopen from Contents/Frameworks" >&2
  exit 1
fi
if grep -Fq "$ROOT" <<<"$LINKED_LIBS"; then
  echo "error: executable links against private build path $ROOT" >&2
  exit 1
fi

LOAD_COMMANDS="$(otool -l "$EXECUTABLE" | tail -n +2)"
if grep -Fq "$ROOT" <<<"$LOAD_COMMANDS"; then
  echo "error: executable embeds private build path $ROOT" >&2
  exit 1
fi
RPATHS="$(awk '/cmd LC_RPATH/{capture=1; next} capture && /path /{print $2; capture=0}' <<<"$LOAD_COMMANDS")"
while IFS= read -r rpath; do
  [[ -z "$rpath" ]] && continue
  case "$rpath" in
    @executable_path/*|@loader_path/*|@rpath/*|/usr/lib/*|/System/Library/*) ;;
    *)
      echo "error: executable contains unexpected private rpath: $rpath" >&2
      exit 1
      ;;
  esac
done <<<"$RPATHS"

FW_ARCHS="$(lipo -archs "$FW_BINARY")"
case " $FW_ARCHS " in
  *" arm64 "*) ;;
  *) echo "error: bundled Sparkle.framework has no arm64 slice (archs: $FW_ARCHS)" >&2; exit 1 ;;
esac
if [[ ! -f "$FW_INFO_PLIST" ]]; then
  echo "error: bundled Sparkle.framework is missing Info.plist" >&2
  exit 1
fi
plutil -lint "$FW_INFO_PLIST" >/dev/null
FW_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$FW_INFO_PLIST")"
FW_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$FW_INFO_PLIST")"
if [[ "$FW_ID" != "org.sparkle-project.Sparkle" || "$FW_VERSION" != "$EXPECTED_SPARKLE_VERSION" ]]; then
  echo "error: unexpected Sparkle.framework Info.plist (id=$FW_ID version=$FW_VERSION, expected org.sparkle-project.Sparkle/$EXPECTED_SPARKLE_VERSION)" >&2
  exit 1
fi

BUILD_INFO="$(vtool -show-build "$EXECUTABLE")"
if ! grep -Fq "sdk ${SDK_VERSION}" <<<"$BUILD_INFO"; then
  echo "error: executable LC_BUILD_VERSION does not use current SDK ${SDK_VERSION}" >&2
  echo "$BUILD_INFO" >&2
  exit 1
fi
if ! grep -Eq '^[[:space:]]*minos 14\.0$' <<<"$BUILD_INFO"; then
  echo "error: executable minimum macOS target is not 14.0; build with MACOSX_DEPLOYMENT_TARGET=14.0" >&2
  echo "$BUILD_INFO" >&2
  exit 1
fi
echo "    executable: arm64, minos: 14.0, sdk ${SDK_VERSION} (Sparkle loaded via dlopen)"
echo "    framework:  $FRAMEWORK (Sparkle $FW_VERSION, archs: $FW_ARCHS, $(du -sh "$FRAMEWORK" | cut -f1))"

if [[ "${CODE_SIGNING_ALLOWED:-NO}" == "YES" ]]; then
  IDENTITY="${CODE_SIGN_IDENTITY:-${SIGN_IDENTITY:-}}"
  if [[ -z "$IDENTITY" || "$IDENTITY" == "-" ]]; then
    echo "error: CODE_SIGNING_ALLOWED=YES requires a stable CODE_SIGN_IDENTITY (not ad-hoc)" >&2
    echo "       run scripts/create-local-signing-identity.sh for a stable local identity." >&2
    exit 1
  fi
  echo "==> Signing bundle with: $IDENTITY"
  sign() { codesign --force --sign "$IDENTITY" --timestamp=none "$@"; }
  for xpc in "$FRAMEWORK/Versions/B/XPCServices"/*.xpc; do
    [[ -d "$xpc" ]] && sign "$xpc"
  done
  sign "$FRAMEWORK/Versions/B/Updater.app"
  sign "$FRAMEWORK/Versions/B/Autoupdate"
  sign "$FRAMEWORK"
  sign "$EXECUTABLE"
  sign "$APP_PATH"

  echo "==> Verifying code signatures"
  codesign --verify --deep --strict --verbose=2 "$APP_PATH"
  CODESIGN_INFO="$(codesign -dv --verbose=2 "$APP_PATH" 2>&1 || true)"
  if ! grep -Fq "Authority=${IDENTITY}" <<<"$CODESIGN_INFO"; then
    echo "error: app signature does not carry Authority=${IDENTITY}" >&2
    printf '%s\n' "$CODESIGN_INFO" >&2
    exit 1
  fi
  echo "    signatures valid"
else
  echo "==> Code signing disabled (CODE_SIGNING_ALLOWED=${CODE_SIGNING_ALLOWED:-NO})"
fi

mkdir -p "$DIST_DIR" "$DMG_DIR"
ZIP_PATH="$DIST_DIR/Nexthrum-${VERSION}.zip"
rm -f "$ZIP_PATH"
echo "==> Creating Sparkle zip: $ZIP_PATH"
ditto -c -k --sequesterRsrc --keepParent "$APP_PATH" "$ZIP_PATH"
ZIP_LIST="$(unzip -Z1 "$ZIP_PATH")"
for entry in \
  "$APP_NAME/Contents/MacOS/Nexthrum" \
  "$APP_NAME/Contents/Info.plist" \
  "$APP_NAME/Contents/Resources/AppIcon.icns" \
  "$APP_NAME/Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle"; do
  if ! grep -Fxq "$entry" <<<"$ZIP_LIST"; then
    echo "error: zip is missing $entry" >&2
    exit 1
  fi
done

if [[ "$NO_DMG" == "0" ]]; then
  DMG_PATH="$DMG_DIR/Nexthrum-${VERSION}-arm64.dmg"
  STAGE="$(mktemp -d)"
  trap 'rm -rf "$STAGE"' EXIT
  ditto "$APP_PATH" "$STAGE/$APP_NAME"
  ln -s /Applications "$STAGE/Applications"
  echo "==> Creating DMG: $DMG_PATH"
  rm -f "$DMG_PATH"
  hdiutil create -volname "Nexthrum" -srcfolder "$STAGE" -ov -format UDZO "$DMG_PATH" >/dev/null
  rm -rf "$STAGE"
  trap - EXIT
  echo "    dmg: $DMG_PATH ($(du -h "$DMG_PATH" | cut -f1))"
fi

echo "==> Done"
echo "    app: $APP_PATH"
echo "    zip: $ZIP_PATH"
if [[ "$NO_DMG" == "0" ]]; then echo "    dmg: $DMG_DIR/Nexthrum-${VERSION}-arm64.dmg"; fi

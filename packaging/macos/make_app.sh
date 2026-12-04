#!/usr/bin/env bash
# Assemble and ad-hoc sign dist/HSSK Tools.app from release Rust binaries.
# Usage: bash packaging/macos/make_app.sh [version] [cargo_target]
# Run from the repo root after `cargo build --release --workspace [--target <triple>]`.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

extract_workspace_version() {
  awk '
    /^\[workspace\.package\]/ { in_ws=1; next }
    /^\[/ { in_ws=0 }
    in_ws && /^version[[:space:]]*=/ {
      split($0, parts, "\"")
      print parts[2]
      exit
    }
  ' "$REPO_ROOT/Cargo.toml"
}

VERSION="${1:-}"
if [[ -z "$VERSION" ]]; then
  VERSION="$(extract_workspace_version)"
fi
if [[ -z "$VERSION" ]]; then
  echo "ERROR: could not resolve version from Cargo.toml." >&2
  exit 1
fi
BUNDLE_VERSION="${VERSION%%-*}"

CARGO_TARGET="${2:-}"
if [[ -n "$CARGO_TARGET" ]]; then
  BIN_DIR="$REPO_ROOT/target/${CARGO_TARGET}/release"
else
  BIN_DIR="$REPO_ROOT/target/release"
fi

GUI_BIN="$BIN_DIR/hssk-gui"
CLI_BIN="$BIN_DIR/hssk"
if [[ ! -f "$GUI_BIN" || ! -f "$CLI_BIN" ]]; then
  echo "ERROR: release binaries missing in '$BIN_DIR' (expected hssk-gui and hssk)." >&2
  exit 1
fi

APP_NAME="HSSK Tools"
APP_PATH="$REPO_ROOT/dist/${APP_NAME}.app"
CONTENTS_DIR="$APP_PATH/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RES_DIR="$CONTENTS_DIR/Resources"

rm -rf "$APP_PATH"
mkdir -p "$MACOS_DIR" "$RES_DIR/config/health-checkup" "$RES_DIR/assets/sponsor"

cp "$GUI_BIN" "$MACOS_DIR/hssk-gui"
cp "$CLI_BIN" "$MACOS_DIR/hssk"
chmod +x "$MACOS_DIR/hssk-gui" "$MACOS_DIR/hssk"

cp "$REPO_ROOT/packaging/assets/icon.icns" "$RES_DIR/icon.icns"
cp "$REPO_ROOT/config/health-checkup/mapping.example.yaml" "$RES_DIR/config/health-checkup/mapping.example.yaml"
cp "$REPO_ROOT/config/health-checkup/mapping.update.example.yaml" "$RES_DIR/config/health-checkup/mapping.update.example.yaml"
cp "$REPO_ROOT/assets/sponsor/momo.png" "$RES_DIR/assets/sponsor/momo.png"

sed \
  -e "s|__VERSION__|${VERSION}|g" \
  -e "s|__BUNDLE_VERSION__|${BUNDLE_VERSION}|g" \
  "$SCRIPT_DIR/Info.plist.in" > "$CONTENTS_DIR/Info.plist"

plutil -lint "$CONTENTS_DIR/Info.plist"

GUI_ARCHS="$(lipo -archs "$MACOS_DIR/hssk-gui")"
CLI_ARCHS="$(lipo -archs "$MACOS_DIR/hssk")"
case "$CARGO_TARGET" in
  aarch64-apple-darwin)
    [[ "$GUI_ARCHS" == *"arm64"* && "$CLI_ARCHS" == *"arm64"* ]] || {
      echo "ERROR: expected arm64 binaries for $CARGO_TARGET, got gui='$GUI_ARCHS' cli='$CLI_ARCHS'." >&2
      exit 1
    }
    ;;
  x86_64-apple-darwin)
    [[ "$GUI_ARCHS" == *"x86_64"* && "$CLI_ARCHS" == *"x86_64"* ]] || {
      echo "ERROR: expected x86_64 binaries for $CARGO_TARGET, got gui='$GUI_ARCHS' cli='$CLI_ARCHS'." >&2
      exit 1
    }
    ;;
  "")
    [[ -n "$GUI_ARCHS" && -n "$CLI_ARCHS" ]] || {
      echo "ERROR: could not inspect binary architectures via lipo." >&2
      exit 1
    }
    ;;
esac
echo "Verified architectures — hssk-gui: $GUI_ARCHS, hssk: $CLI_ARCHS"

codesign --force --deep --sign - "$APP_PATH"
echo "App bundle ready: $APP_PATH"

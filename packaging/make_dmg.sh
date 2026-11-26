#!/usr/bin/env bash
# Build a drag-to-Applications DMG for HSSK Tools (macOS).
# Requires: brew install create-dmg
# Usage: bash packaging/make_dmg.sh [version] [arch]
# Run from the repo root after `bash packaging/macos/make_app.sh`.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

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

APP_NAME="HSSK Tools"
APP_PATH="$REPO_ROOT/dist/${APP_NAME}.app"
OUT_DIR="$REPO_ROOT/out"

if [[ ! -d "$APP_PATH" ]]; then
  echo "ERROR: '$APP_PATH' not found — run bash packaging/macos/make_app.sh first." >&2
  exit 1
fi

# Arch suffix so the Intel and Apple Silicon DMGs don't collide. Detect it from the
# *built binary* (not `uname`): the Intel DMG is cross-built on an arm64 runner under
# Rosetta, so the host arch would mislabel it. Override with $2 if needed.
ARCH="${2:-}"
if [[ -z "$ARCH" ]]; then
  case "$(lipo -archs "$APP_PATH/Contents/MacOS/hssk-gui" 2>/dev/null)" in
    *arm64*)  ARCH="apple-silicon" ;;
    *x86_64*) ARCH="intel" ;;
    *)        ARCH="$(uname -m)" ;;
  esac
fi

DMG_PATH="$OUT_DIR/HSSK-Tools-${VERSION}-${ARCH}.dmg"

mkdir -p "$OUT_DIR"
rm -f "$DMG_PATH"

# create-dmg exits non-zero when it can't set ancillary metadata (e.g. in a
# sandbox / headless CI environment). Treat the DMG file existing as success.
create-dmg \
  --volname "$APP_NAME" \
  --volicon "$SCRIPT_DIR/assets/icon.icns" \
  --window-size 540 380 \
  --icon-size 128 \
  --icon "${APP_NAME}.app" 140 190 \
  --app-drop-link 400 190 \
  "$DMG_PATH" \
  "$APP_PATH" \
  || true

if [[ ! -f "$DMG_PATH" ]]; then
  echo "ERROR: create-dmg failed to produce '$DMG_PATH'." >&2
  exit 1
fi

echo "DMG ready: $DMG_PATH"

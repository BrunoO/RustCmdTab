#!/usr/bin/env bash
# Package the Rust AltTab clone into a proper macOS .app bundle.
#
# Usage:
#   ./scripts/package.sh [debug|release]
#
# Produces: dist/AltTab Rust.app

set -euo pipefail

PROFILE="${1:-release}"
BIN_NAME="hotkey"
APP_NAME="AltTab Rust"
BUNDLE_ID="com.offline-fitness.alt-tab-rust"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${ROOT_DIR}/target/${PROFILE}"
BINARY_PATH="${TARGET_DIR}/${BIN_NAME}"

APP_BUNDLE="${ROOT_DIR}/dist/${APP_NAME}.app"
CONTENTS="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS}/MacOS"
RESOURCES_DIR="${CONTENTS}/Resources"

echo "=== Packaging ${APP_NAME} (.app bundle) ==="
echo "Profile: ${PROFILE}"
echo "Binary:  ${BINARY_PATH}"

# 1. Build the binary every time so packaging never ships a stale binary.
if [[ "${PROFILE}" == "release" ]]; then
    echo "Building with cargo (release)..."
    cargo build --bin "${BIN_NAME}" --release
elif [[ "${PROFILE}" == "debug" ]]; then
    echo "Building with cargo (debug)..."
    cargo build --bin "${BIN_NAME}"
else
    echo "ERROR: unknown profile '${PROFILE}' (expected debug or release)"
    exit 1
fi

# 2. Create bundle directory structure
rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}"
mkdir -p "${RESOURCES_DIR}"

# 3. Copy the executable into MacOS/
cp "${BINARY_PATH}" "${MACOS_DIR}/${BIN_NAME}"
chmod +x "${MACOS_DIR}/${BIN_NAME}"

# 4. Copy Info.plist into Contents/
cp "${ROOT_DIR}/macos/Info.plist" "${CONTENTS}/Info.plist"

# 5. Copy app icon if it exists
ICON_SRC="${ROOT_DIR}/macos/AppIcon.icns"
if [[ -f "${ICON_SRC}" ]]; then
    cp "${ICON_SRC}" "${RESOURCES_DIR}/AppIcon.icns"
    echo "Icon copied: ${ICON_SRC}"
else
    echo "No icon found at ${ICON_SRC} — using default generic icon."
fi

# 6. Sign the bundle with a persistent local self-signed certificate (or fall back
# to ad-hoc if none is available). Ad-hoc signing (`-`) binds TCC permissions to
# the binary's CDHash, which changes on every rebuild and breaks Accessibility /
# Input Monitoring grants.
CODESIGN_IDENTITY="${CODESIGN_IDENTITY:-AltTab Rust Dev}"
KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"

echo ""
if security find-identity -v -p codesigning "${KEYCHAIN}" 2>/dev/null | grep -Fq "\"${CODESIGN_IDENTITY}\""; then
    echo "=== Signing bundle (identity: ${CODESIGN_IDENTITY}) ==="
    codesign --force --deep --sign "${CODESIGN_IDENTITY}" --identifier "${BUNDLE_ID}" "${APP_BUNDLE}"
else
    echo "=== Signing bundle (ad-hoc fallback; run scripts/create-dev-cert.sh for stable TCC) ==="
    codesign --force --deep --sign - --identifier "${BUNDLE_ID}" "${APP_BUNDLE}"
fi
codesign --verify --deep --strict --verbose=2 "${APP_BUNDLE}"

# 7. Verify the bundle structure
echo ""
echo "=== Bundle structure ==="
find "${APP_BUNDLE}" -maxdepth 3 -type f | sort

echo ""
echo "=== Done ==="
echo "App bundle: ${APP_BUNDLE}"
echo ""
echo "To run: open '${APP_BUNDLE}'"
echo ""
echo "NOTE: On first run, grant BOTH permissions to this app:"
echo "  System Settings → Privacy & Security → Accessibility"
echo "  System Settings → Privacy & Security → Input Monitoring"

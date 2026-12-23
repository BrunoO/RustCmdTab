#!/usr/bin/env bash
# ==============================================================================
# install.sh — Build, package, and install the RustCmdTab window switcher
#
# This script:
#   1. Generates the app icon (AppIcon.icns)
#   2. Builds the Rust binary in release mode
#   3. Packages it into a proper macOS .app bundle
#   4. Installs the bundle to /Applications
#   5. Bypasses Gatekeeper quarantine (unsigned app)
#   6. Opens System Settings → Accessibility so you can grant permissions
#
# Usage:
#   ./scripts/install.sh
#
# After running, grant BOTH Accessibility and Input Monitoring to the installed
# app, then quit and relaunch it. Press Cmd+Tab in any app.
# ==============================================================================
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="RustCmdTab"
BUNDLE_ID="com.brunoorsier.rustcmdtab"
BINARY_NAME="RustCmdTab"
APP_BUNDLE_NAME="${APP_NAME}.app"

echo "============================================================"
echo "  RustCmdTab — Build & Install Script"
echo "============================================================"
echo ""

# ------------------------------------------------------------------------------
# Step 0: Prerequisites
# ------------------------------------------------------------------------------
echo "[1/7] Checking prerequisites…"

if ! command -v cargo &> /dev/null; then
    echo "ERROR: cargo not found. Install Rust first: https://rustup.rs/"
    exit 1
fi

if ! command -v iconutil &> /dev/null; then
    echo "ERROR: iconutil not found (macOS only)."
    exit 1
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "ERROR: This script only runs on macOS."
    exit 1
fi

echo "  ✓ cargo, iconutil, macOS found"

# ------------------------------------------------------------------------------
# Step 1: Generate app icon
# ------------------------------------------------------------------------------
echo ""
echo "[2/7] Generating app icon…"
cd "${ROOT_DIR}"
bash scripts/generate-icon.sh 2>&1 | tail -3
echo "  ✓ AppIcon.icns created"

# ------------------------------------------------------------------------------
# Step 2: Build Rust binary (release)
# ------------------------------------------------------------------------------
echo ""
echo "[3/7] Building Rust binary (release)…"
cargo build --bin "${BINARY_NAME}" --release 2>&1 | tail -3

RELEASE_BIN="${ROOT_DIR}/target/release/${BINARY_NAME}"
if [[ ! -x "${RELEASE_BIN}" ]]; then
    echo "ERROR: Release binary not found at ${RELEASE_BIN}"
    exit 1
fi
echo "  ✓ Binary built: ${RELEASE_BIN}"

# ------------------------------------------------------------------------------
# Step 2.5: Ensure local self-signed code-signing identity exists
# ------------------------------------------------------------------------------
echo ""
echo "[3b/7] Checking local code-signing identity…"
bash scripts/create-dev-cert.sh "${CODESIGN_IDENTITY:-AltTab Rust Dev}" || \
    echo "  ⚠ Could not create local signing cert; packaging will fall back to ad-hoc signing."

# ------------------------------------------------------------------------------
# Step 3: Package .app bundle
# ------------------------------------------------------------------------------
echo ""
echo "[4/7] Packaging .app bundle…"
bash scripts/package.sh release 2>&1 | tail -8

APP_BUNDLE="${ROOT_DIR}/dist/${APP_BUNDLE_NAME}"
if [[ ! -d "${APP_BUNDLE}" ]]; then
    echo "ERROR: App bundle not found at ${APP_BUNDLE}"
    exit 1
fi
echo "  ✓ Bundle created: ${APP_BUNDLE}"

# ------------------------------------------------------------------------------
# Step 4: Install to /Applications
# ------------------------------------------------------------------------------
echo ""
echo "[5/7] Installing to /Applications…"

INSTALL_PATH="/Applications/${APP_BUNDLE_NAME}"

# Restore Dock's Cmd+Tab symbolic hotkeys before killing the old instance.
# The old process may not run its exit handler when killed.
"${RELEASE_BIN}" --restore-native-hotkeys || true

# Stop any running instance first — replacing a running app's binary
# leaves the old (possibly hung) process holding a deleted executable.
pkill -f "${INSTALL_PATH}/Contents/MacOS/${BINARY_NAME}" 2>/dev/null || true
pkill -f "${ROOT_DIR}/dist/${APP_BUNDLE_NAME}/Contents/MacOS/${BINARY_NAME}" 2>/dev/null || true
# Stop any pre-rename AltTab Rust instance as well.
pkill -f "/Applications/AltTab Rust.app/Contents/MacOS/hotkey" 2>/dev/null || true
sleep 1

# Remove existing installation if present
if [[ -d "${INSTALL_PATH}" ]]; then
    echo "  Removing existing installation…"
    rm -rf "${INSTALL_PATH}"
fi

cp -R "${APP_BUNDLE}" "${INSTALL_PATH}"
echo "  ✓ Installed to ${INSTALL_PATH}"

# Make sure LaunchServices knows the installed bundle, not an old dev/dist copy.
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "${LSREGISTER}" ]]; then
    "${LSREGISTER}" -f "${INSTALL_PATH}" || true
fi

# ------------------------------------------------------------------------------
# Step 5: Bypass Gatekeeper quarantine
# ------------------------------------------------------------------------------
echo ""
echo "[6/7] Bypassing Gatekeeper quarantine…"

if xattr -d com.apple.quarantine "${INSTALL_PATH}" 2>/dev/null; then
    echo "  ✓ Quarantine attribute removed"
else
    echo "  ℹ No quarantine attribute (already cleared)"
fi

# ------------------------------------------------------------------------------
# Step 6: Open System Settings → Accessibility
# ------------------------------------------------------------------------------
echo ""
echo "[7/7] Opening System Settings → Accessibility…"

open "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility" 2>/dev/null || \
    open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility" 2>/dev/null || true

echo ""
echo "============================================================"
echo "  INSTALLATION COMPLETE"
echo "============================================================"
echo ""
echo "  App installed at:   ${INSTALL_PATH}"
echo "  Bundle ID:          ${BUNDLE_ID}"
echo ""
echo "NEXT STEPS (required before the app works):"
echo ""
echo "  1. System Settings should have opened to Privacy & Security →"
echo "     Accessibility. If it didn't, open it manually."
echo ""
echo "  2. Click the lock (🔒) at the bottom-left to unlock changes."
echo ""
echo "  3. Click the "+" button and add:  ${INSTALL_PATH}"
echo ""
echo "  4. Toggle the switch ON for "RustCmdTab"."
echo ""
echo "  5. Repeat the same grant in Privacy & Security → Input Monitoring."
echo "     (Keyboard event taps require BOTH permissions.)"
echo ""
echo "  6. Quit the app (if running) and relaunch:"
echo "         open -a \"${APP_NAME}\""
echo ""
echo "  7. In any other app, press Cmd+Tab — the window"
echo "     switcher should appear showing every window individually."
echo ""
echo "============================================================"

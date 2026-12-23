#!/usr/bin/env bash
# Generate an AppIcon.icns for the RustCmdTab app bundle.
#
# Requires: python3 and iconutil (built-in on macOS).
#
# Produces: macos/AppIcon.icns

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ICON_DIR="${ROOT_DIR}/macos/AppIcon.iconset"
PNG_SRC="${ROOT_DIR}/macos/AppIcon.png"

echo "=== Generating AppIcon.icns ==="

# Clean previous iconset
rm -rf "${ICON_DIR}"
mkdir -p "${ICON_DIR}"

# Check if source PNG exists; if not, create a simple one
if [[ ! -f "${PNG_SRC}" ]]; then
    echo "No source PNG at ${PNG_SRC} — generating a simple icon..."
    python3 "${ROOT_DIR}/scripts/make-icon-png.py"
fi

# Generate iconset at all required sizes
sizes=(16 32 64 128 256 512 1024)
for size in "${sizes[@]}"; do
    sips -z "${size}" "${size}" "${PNG_SRC}" --out "${ICON_DIR}/icon_${size}x${size}.png" >/dev/null 2>&1
    # @2x variants
    if [[ "${size}" -lt 1024 ]]; then
        double=$((size * 2))
        sips -z "${double}" "${double}" "${PNG_SRC}" --out "${ICON_DIR}/icon_${size}x${size}@2x.png" >/dev/null 2>&1
    fi
done

# Convert iconset to ICNS
iconutil -c icns "${ICON_DIR}" -o "${ROOT_DIR}/macos/AppIcon.icns"

echo "Icon created: ${ROOT_DIR}/macos/AppIcon.icns"

# Clean up iconset (optional — keep for debugging)
# rm -rf "${ICON_DIR}"

echo "Done."

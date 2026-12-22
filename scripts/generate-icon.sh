#!/usr/bin/env bash
# Generate an AppIcon.icns for the AltTab Rust app bundle.
#
# Requires: python3 (for PIL/Pillow) and iconutil (built-in on macOS).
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
    python3 -c "
from PIL import Image, ImageDraw
import os

size = 1024
img = Image.new('RGBA', (size, size), (25, 25, 30, 255))
draw = ImageDraw.Draw(img)

# Draw a rounded square background
radius = 180
draw.rounded_rectangle([60, 60, size-60, size-60], radius=radius, fill=(40, 40, 50, 255))

# Draw an Alt-Tab style window icon
window_color = (60, 120, 220, 255)
draw.rounded_rectangle([180, 280, 844, 744], radius=40, fill=window_color)
# Tab bar
draw.rectangle([180, 280, 844, 340], fill=(50, 100, 190, 255))
# Window content area
draw.rectangle([180, 340, 844, 744], fill=(70, 140, 230, 255))
# Three window buttons
draw.ellipse([230, 300, 258, 328], fill=(255, 80, 80, 255))
draw.ellipse([270, 300, 298, 328], fill=(255, 180, 40, 255))
draw.ellipse([310, 300, 338, 328], fill=(80, 220, 80, 255))
# 'A' letter for AltTab
draw.text((420, 450), 'A', fill=(255, 255, 255, 255), anchor='mm', font_size=120)

img.save('${PNG_SRC}')
print(f'Created ${PNG_SRC}')
"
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

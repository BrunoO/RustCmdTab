#!/usr/bin/env python3
"""Create a simple app icon PNG using only Python standard library.

Produces a 1024x1024 PNG with a rounded square and window-like design.
"""

import struct
import zlib
import os

def write_png(path, width, height, pixels):
    """Write a PNG file. pixels is a list of rows, each row is a list of (R,G,B,A) tuples."""
    # PNG signature
    png = b'\x89PNG\r\n\x1a\n'

    def chunk(chunk_type, data):
        crc = zlib.crc32(chunk_type + data) & 0xffffffff
        return struct.pack('>I', len(data)) + chunk_type + data + struct.pack('>I', crc)

    # IHDR
    ihdr = struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0)  # bitdepth=8, colortype=6 (RGBA)
    png += chunk(b'IHDR', ihdr)

    # IDAT
    raw = b''
    for row in pixels:
        raw += b'\x00'  # filter type none
        for r, g, b, a in row:
            raw += bytes([r, g, b, a])
    compressed = zlib.compress(raw, 6)
    png += chunk(b'IDAT', compressed)

    # IEND
    png += chunk(b'IEND', b'')

    with open(path, 'wb') as f:
        f.write(png)

def main():
    size = 1024
    # Dark rounded square background
    bg = (25, 25, 30, 255)
    card_bg = (40, 40, 50, 255)
    window_fill = (60, 120, 220, 255)
    window_content = (70, 140, 230, 255)

    pixels = []
    center = size // 2
    radius = 420

    for y in range(size):
        row = []
        for x in range(size):
            dx = x - center
            dy = y - center
            dist2 = dx * dx + dy * dy

            # Rounded square mask
            if dist2 <= radius * radius:
                # Window card area
                if y > 280 and y < 760 and x > 180 and x < 844:
                    if y < 340:
                        row.append(window_fill)
                    else:
                        row.append(window_content)
                else:
                    row.append(card_bg)
            else:
                row.append(bg)
        pixels.append(row)

    out_path = os.path.join(os.path.dirname(__file__), '..', 'macos', 'AppIcon.png')
    write_png(out_path, size, size, pixels)
    print(f'Created {out_path}')

if __name__ == '__main__':
    main()

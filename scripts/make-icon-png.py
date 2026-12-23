#!/usr/bin/env python3
"""Create a simple app icon PNG using only Python standard library.

Produces a 1024x1024 PNG with a rounded square and window-like design.
"""

import struct
import zlib
import os

BG = (25, 25, 30, 255)
CARD_BG = (40, 40, 50, 255)
WINDOW_FILL = (60, 120, 220, 255)
WINDOW_CONTENT = (70, 140, 230, 255)
SIZE = 1024
RADIUS = 420


def write_png(path, width, height, pixels):
    """Write a PNG file. pixels is a list of rows, each row is a list of (R,G,B,A) tuples."""
    png = b'\x89PNG\r\n\x1a\n'

    def chunk(chunk_type, data):
        crc = zlib.crc32(chunk_type + data) & 0xffffffff
        return struct.pack('>I', len(data)) + chunk_type + data + struct.pack('>I', crc)

    ihdr = struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0)
    png += chunk(b'IHDR', ihdr)

    raw = b''
    for row in pixels:
        raw += b'\x00'
        for r, g, b, a in row:
            raw += bytes([r, g, b, a])
    compressed = zlib.compress(raw, 6)
    png += chunk(b'IDAT', compressed)
    png += chunk(b'IEND', b'')

    with open(path, 'wb') as f:
        f.write(png)


def pixel_color(x, y, center):
    """Return the RGBA color for one pixel."""
    dx = x - center
    dy = y - center
    if dx * dx + dy * dy > RADIUS * RADIUS:
        return BG
    in_window = 180 < x < 844 and 280 < y < 760
    if not in_window:
        return CARD_BG
    return WINDOW_FILL if y < 340 else WINDOW_CONTENT


def build_pixels(size):
    center = size // 2
    return [[pixel_color(x, y, center) for x in range(size)] for y in range(size)]


def main():
    pixels = build_pixels(SIZE)
    out_path = os.path.join(os.path.dirname(__file__), '..', 'macos', 'AppIcon.png')
    write_png(out_path, SIZE, SIZE, pixels)
    print(f'Created {out_path}')


if __name__ == '__main__':
    main()

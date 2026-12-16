"""Decode a PrintWindow PNG and report the diagram's pixel evidence.

Pure stdlib (the Windows host has no PIL): parse the PNG, undo the row
filters, then count pixels near the expected palette colors and their
bounding boxes. Usable for any Kern capture.

Usage: python3 analyze_diagram_png.py <capture.png> [--bg rrggbb]
"""

import collections
import struct
import sys
import zlib

TARGETS = {
    # name: (r, g, b) - the High Contrast diagram roles, plus common fallbacks.
    "diagram_node_border_cyan": (0, 255, 255),
    "diagram_edge_yellow": (255, 255, 0),
    "diagram_node_fill": (16, 16, 16),
    "text_white": (255, 255, 255),
    "code_green": (0, 255, 0),
    "math_magenta": (255, 159, 255),
}


def decode(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos = 8
    idat = b""
    width = height = 0
    bitdepth = colortype = None
    while pos < len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        ctype = data[pos + 4:pos + 8]
        chunk = data[pos + 8:pos + 8 + length]
        if ctype == b"IHDR":
            width, height, bitdepth, colortype = struct.unpack(">IIBB", chunk[:10])
        elif ctype == b"IDAT":
            idat += chunk
        elif ctype == b"IEND":
            break
        pos += 12 + length
    assert bitdepth == 8 and colortype in (2, 6), (bitdepth, colortype)
    bpp = {6: 4, 2: 3}[colortype]
    raw = zlib.decompress(idat)
    stride = width * bpp
    prev = bytearray(stride)
    rows = []
    i = 0
    for _ in range(height):
        f = raw[i]
        i += 1
        line = bytearray(raw[i:i + stride])
        i += stride
        if f == 1:
            for x in range(bpp, stride):
                line[x] = (line[x] + line[x - bpp]) & 255
        elif f == 2:
            for x in range(stride):
                line[x] = (line[x] + prev[x]) & 255
        elif f == 3:
            for x in range(stride):
                left = line[x - bpp] if x >= bpp else 0
                line[x] = (line[x] + ((left + prev[x]) >> 1)) & 255
        elif f == 4:
            for x in range(stride):
                a = line[x - bpp] if x >= bpp else 0
                b = prev[x]
                c = prev[x - bpp] if x >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 255
        rows.append(bytes(line))
        prev = line
    return width, height, bpp, rows


def main():
    path = sys.argv[1]
    tolerance = 40
    width, height, bpp, rows = decode(path)
    colors = collections.Counter()
    for row in rows:
        for x in range(width):
            colors[row[x * bpp:x * bpp + 3]] += 1
    background = colors.most_common(1)[0][0]
    print(f"IHDR {width}x{height} distinct={len(colors)} "
          f"background=#{background[0]:02x}{background[1]:02x}{background[2]:02x}")
    for name, (r, g, b) in TARGETS.items():
        count = 0
        min_x = min_y = 10 ** 9
        max_x = max_y = -1
        for y, row in enumerate(rows):
            for x in range(width):
                pr, pg, pb = row[x * bpp:x * bpp + 3]
                if abs(pr - r) <= tolerance and abs(pg - g) <= tolerance and abs(pb - b) <= tolerance:
                    count += 1
                    min_x, max_x = min(min_x, x), max(max_x, x)
                    min_y, max_y = min(min_y, y), max(max_y, y)
        box = f"{min_x},{min_y}..{max_x},{max_y}" if count else "-"
        print(f"{name}: {count} px bbox={box}")


if __name__ == "__main__":
    main()

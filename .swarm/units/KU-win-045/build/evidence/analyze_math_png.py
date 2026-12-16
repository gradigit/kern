"""Count math-colored pixels in the PrintWindow captures.

The light palette paints math runs #7b2d8e (123,45,142) and ordinary text
#1e1e1e. Antialiasing blends both toward the white background, so a pixel is
"math" when its red and blue channels dominate green (the hue of the math
color) and it is dark enough to be ink, not background. The control capture
has the same document with the dollars escaped: every formula byte is ordinary
text, so its math count must be ~0.
"""

import struct
import sys
import zlib


def decode(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos = 8
    idat = b""
    w = h = bitdepth = colortype = None
    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        if ctype == b"IHDR":
            w, h, bitdepth, colortype = struct.unpack(">IIBB", chunk[:10])
        elif ctype == b"IDAT":
            idat += chunk
        elif ctype == b"IEND":
            break
        pos += 12 + length
    bpp = {6: 4, 2: 3}[colortype]
    raw = zlib.decompress(idat)
    stride = w * bpp
    prev = bytearray(stride)
    rows = []
    i = 0
    for _ in range(h):
        f = raw[i]
        i += 1
        line = bytearray(raw[i : i + stride])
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
                left = line[x - bpp] if x >= bpp else 0
                up = prev[x]
                up_left = prev[x - bpp] if x >= bpp else 0
                p = left + up - up_left
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - up_left)
                pred = left if pa <= pb and pa <= pc else (up if pb <= pc else up_left)
                line[x] = (line[x] + pred) & 255
        rows.append(line)
        prev = line
    return w, h, bpp, rows


def classify(path):
    w, h, bpp, rows = decode(path)
    math = ink = background = 0
    math_rows = []
    for y, row in enumerate(rows):
        row_math = 0
        for x in range(w):
            r, g, b = row[x * bpp], row[x * bpp + 1], row[x * bpp + 2]
            if r > 235 and g > 235 and b > 235:
                background += 1
                continue
            ink += 1
            # Hue of #7b2d8e: red and blue both well above green.
            if b > g + 25 and r > g + 25 and b > 60:
                math += 1
                row_math += 1
        if row_math:
            math_rows.append((y, row_math))
    return {
        "path": path,
        "size": (w, h),
        "ink": ink,
        "math": math,
        "background": background,
        "math_rows": math_rows,
    }


for path in sys.argv[1:]:
    result = classify(path)
    rows = result.pop("math_rows")
    print(result)
    if rows:
        ys = [y for y, _ in rows]
        print(f"  math pixels on rows {min(ys)}..{max(ys)} ({len(rows)} rows)")

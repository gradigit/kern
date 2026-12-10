#!/usr/bin/env python3
"""Generate windows/assets/kern.ico from the macOS app icon PNGs.

Standard library only. An ICO is a tiny container of images. Small entries
(<= PNG_MAX_SIZE) are classic 32-bit DIBs because the GDI icon APIs
(`LoadIcon`/`LoadImage`/`ExtractIconEx`) do not decode PNG-compressed entries;
only the 256x256 entry is PNG, the one size Windows has always accepted as
PNG. Sources come from
`KernApp/Resources/Assets.xcassets/AppIcon.appiconset`: the appiconset has no
48x48 image (the Windows shell wants one), so it is produced by decoding the
nearest larger source PNG (zlib + the five PNG row filters) and
nearest-neighbour scaling it.

Usage:
    python3 windows/scripts/gen-icon.py
    python3 windows/scripts/gen-icon.py --check   # fail if kern.ico is stale
"""

import argparse
import struct
import sys
import zlib
from pathlib import Path

# Sizes a Windows icon should carry. 16/32 are the shell and title bar, 48 is
# the classic Explorer size, 64/128 are large thumbnails, 256 is extra large.
SIZES = (16, 32, 48, 64, 128, 256)

# Entries up to this size are 32-bit DIBs; larger ones are PNG. Classic GDI
# icon APIs only understand DIB (PNG entries are a Vista+ 256x256 feature).
PNG_MAX_SIZE = 128

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


def read_png(path):
    """Decode an 8-bit, non-interlaced PNG into (width, height, rows of RGBA)."""
    data = path.read_bytes()
    if not data.startswith(PNG_SIGNATURE):
        raise SystemExit(f"{path}: not a PNG")
    pos = len(PNG_SIGNATURE)
    width = height = None
    idat = bytearray()
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or color not in (2, 6) or interlace != 0:
                raise SystemExit(
                    f"{path}: unsupported PNG (depth {depth}, color {color}, interlace {interlace})"
                )
            channels = 3 if color == 2 else 4
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    if width is None:
        raise SystemExit(f"{path}: missing IHDR")
    raw = zlib.decompress(bytes(idat))
    stride = width * channels
    bpp = channels
    rows = []
    prev = bytearray(stride)
    offset = 0
    for _ in range(height):
        filter_type = raw[offset]
        line = bytearray(raw[offset + 1 : offset + 1 + stride])
        offset += 1 + stride
        for i in range(stride):
            left = line[i - bpp] if i >= bpp else 0
            up = prev[i]
            up_left = prev[i - bpp] if i >= bpp else 0
            if filter_type == 0:
                pass
            elif filter_type == 1:
                line[i] = (line[i] + left) & 0xFF
            elif filter_type == 2:
                line[i] = (line[i] + up) & 0xFF
            elif filter_type == 3:
                line[i] = (line[i] + ((left + up) >> 1)) & 0xFF
            elif filter_type == 4:
                p = left + up - up_left
                pa, pb, pc = abs(p - left), abs(p - up), abs(p - up_left)
                predictor = left if pa <= pb and pa <= pc else (up if pb <= pc else up_left)
                line[i] = (line[i] + predictor) & 0xFF
            else:
                raise SystemExit(f"{path}: unknown filter {filter_type}")
        if channels == 3:  # expand RGB to RGBA so every entry is uniform
            rgba = bytearray()
            for i in range(0, stride, 3):
                rgba += line[i : i + 3] + b"\xff"
            rows.append(rgba)
        else:
            rows.append(line)
        # `prev` stays in the raw (pre-expansion) layout the filters index.
        prev = line
    return width, height, rows


def resize_nearest(source, dst_w, dst_h):
    """Nearest-neighbour scale, sampling pixel centers."""
    src_w, src_h, rows = source
    out = []
    for y in range(dst_h):
        src_y = min(src_h - 1, (y * src_h * 2 + src_h) // (dst_h * 2))
        row = rows[src_y]
        scaled = bytearray()
        for x in range(dst_w):
            src_x = min(src_w - 1, (x * src_w * 2 + src_w) // (dst_w * 2))
            scaled += row[src_x * 4 : src_x * 4 + 4]
        out.append(scaled)
    return dst_w, dst_h, out


def encode_png(image):
    """Encode an RGBA image as a PNG with filter 0 rows (deterministic)."""
    width, height, rows = image
    raw = b"".join(b"\x00" + bytes(row) for row in rows)

    def chunk(kind, body):
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def encode_dib(image):
    """Encode an RGBA image as a 32-bit icon DIB (BITMAPINFOHEADER + XOR + AND).

    The header height is doubled, as the ICO format requires: the XOR bitmap
    (BGRA, bottom-up) is followed by the 1-bit AND mask (rows padded to 4
    bytes), where a set bit means fully transparent for pre-alpha renderers.
    """
    width, height, rows = image
    xor = bytearray()
    for y in range(height - 1, -1, -1):
        row = rows[y]
        for x in range(width):
            r, g, b, a = row[4 * x : 4 * x + 4]
            xor += bytes((b, g, r, a))
    mask_stride = ((width + 31) // 32) * 4
    and_mask = bytearray()
    for y in range(height - 1, -1, -1):
        row = rows[y]
        bits = bytearray(mask_stride)
        for x in range(width):
            if row[4 * x + 3] == 0:
                bits[x // 8] |= 0x80 >> (x % 8)
        and_mask += bits
    header = struct.pack(
        "<IiiHHIIiiII",
        40,  # biSize
        width,  # biWidth
        height * 2,  # biHeight: XOR bitmap + AND mask
        1,  # biPlanes
        32,  # biBitCount
        0,  # biCompression: BI_RGB
        len(xor) + len(and_mask),  # biSizeImage
        0,  # biXPelsPerMeter
        0,  # biYPelsPerMeter
        0,  # biClrUsed
        0,  # biClrImportant
    )
    return header + bytes(xor) + bytes(and_mask)


def png_size(data):
    """(width, height) from a PNG's IHDR, without decoding the pixels."""
    if not data.startswith(PNG_SIGNATURE) or data[12:16] != b"IHDR":
        raise SystemExit("not a PNG")
    return struct.unpack(">II", data[16:24])


def collect_images(source_dir):
    """Return [(size, payload)]: 32-bit DIBs up to PNG_MAX_SIZE, PNG above."""
    available = {}
    for size in SIZES:
        path = source_dir / f"icon_{size}.png"
        if path.exists():
            data = path.read_bytes()
            if png_size(data) != (size, size):
                raise SystemExit(f"{path}: IHDR is {png_size(data)}, expected {size}x{size}")
            available[size] = data
    images = []
    for size in SIZES:
        if size > PNG_MAX_SIZE and size in available:
            # The large icon is the one PNG entry Windows has always accepted:
            # embed the designed asset verbatim instead of re-encoding it.
            images.append((size, available[size]))
            print(f"  {size:>3}x{size:<3}  png verbatim ({len(available[size])} bytes)")
            continue
        if size in available:
            image = read_png(source_dir / f"icon_{size}.png")
            origin = f"icon_{size}.png"
        else:
            # Scale from the smallest source that is larger, else the largest.
            larger = [s for s in available if s > size]
            source_size = min(larger) if larger else max(available)
            image = resize_nearest(
                read_png(source_dir / f"icon_{source_size}.png"), size, size
            )
            origin = f"icon_{source_size}.png (scaled)"
        if size > PNG_MAX_SIZE:
            payload, kind = encode_png(image), "png"
        else:
            payload, kind = encode_dib(image), "dib"
        print(f"  {size:>3}x{size:<3}  {kind} from {origin} ({len(payload)} bytes)")
        images.append((size, payload))
    return images


def build_ico(images):
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    blobs = bytearray()
    for size, data in images:
        # A zero width/height byte means 256 in the ICONDIR entry.
        byte = 0 if size == 256 else size
        entries += struct.pack("<BBBBHHII", byte, byte, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    return header + bytes(entries) + bytes(blobs)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--check",
        action="store_true",
        help="exit 1 if the checked-in kern.ico differs from a fresh generation",
    )
    args = parser.parse_args()

    script_dir = Path(__file__).resolve().parent
    windows_dir = script_dir.parent
    repo_dir = windows_dir.parent
    source_dir = repo_dir / "KernApp" / "Resources" / "Assets.xcassets" / "AppIcon.appiconset"
    output = windows_dir / "assets" / "kern.ico"

    print(f"sources: {source_dir}")
    images = collect_images(source_dir)
    ico = build_ico(images)

    if args.check:
        if not output.exists() or output.read_bytes() != ico:
            print(f"{output}: stale, run windows/scripts/gen-icon.py", file=sys.stderr)
            return 1
        print(f"{output}: up to date ({len(ico)} bytes)")
        return 0

    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(ico)
    print(f"wrote {output} ({len(ico)} bytes, {len(images)} entries)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

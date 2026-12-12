"""Round-2 picture inputs (stdlib only). Usage: python -I make_inputs2.py <outdir>

Writes: r2_png.png (RGB 32x16), r2_bmp24.bmp (24-bit 24x12), r2_bmp8.bmp (8-bit palette 24x12),
r2_gif.gif (8-bit LZW 20x10), r2_tif.tif (uncompressed RGB 16x16), r2_wmf.wmf (placeable WMF,
one filled rectangle), and dist_00.png..dist_29.png (30 distinct 8x8 PNGs for the big document).
JPEG and EMF inputs come from make_inputs2.ps1 (System.Drawing).
"""
import os
import struct
import sys
import zlib

out = sys.argv[1]
os.makedirs(out, exist_ok=True)


def png(path, w, h, pixel):
    raw = b"".join(b"\0" + b"".join(bytes(pixel(x, y)) for x in range(w)) for y in range(h))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    data = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
    open(path, "wb").write(data)


png(os.path.join(out, "r2_png.png"), 32, 16, lambda x, y: (x * 8, y * 16, 128))
for i in range(30):
    png(os.path.join(out, f"dist_{i:02d}.png"), 8, 8, lambda x, y, i=i: (i * 8, x * 32, y * 32))


def bmp24(path, w, h):
    pad = b"\0" * ((4 - (3 * w) % 4) % 4)
    pix = b"".join(b"".join(bytes(((x * 10) & 255, (y * 20) & 255, 200)) for x in range(w)) + pad
                   for y in range(h))
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h, 1, 24, 0, len(pix), 2835, 2835, 0, 0)
    open(path, "wb").write(b"BM" + struct.pack("<IHHI", 54 + len(pix), 0, 0, 54) + hdr + pix)


def bmp8(path, w, h):
    pal = b"".join(bytes((i, 255 - i, (i * 3) & 255, 0)) for i in range(256))
    row = bytes((x * 10) & 255 for x in range(w))
    row += b"\0" * ((4 - len(row) % 4) % 4)
    pix = b"".join(row for _ in range(h))
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h, 1, 8, 0, len(pix), 2835, 2835, 256, 0)
    off = 14 + 40 + len(pal)
    open(path, "wb").write(b"BM" + struct.pack("<IHHI", off + len(pix), 0, 0, off) + hdr + pal + pix)


bmp24(os.path.join(out, "r2_bmp24.bmp"), 24, 12)
bmp8(os.path.join(out, "r2_bmp8.bmp"), 24, 12)


def gif(path, w, h):
    pal = b"".join(bytes((i, (i * 7) & 255, 255 - i)) for i in range(256))
    idx = bytes(((x * 12 + y * 5) & 255) for y in range(h) for x in range(w))
    # LZW with min code size 8; emit CLEAR every 200 codes so code width stays 9 bits.
    clear, eoi = 256, 257
    codes = []
    for i, b in enumerate(idx):
        if i % 200 == 0:
            codes.append(clear)
        codes.append(b)
    codes.append(eoi)
    bits = 0
    nb = 0
    data = bytearray()
    for c in codes:
        bits |= c << nb
        nb += 9
        while nb >= 8:
            data.append(bits & 255)
            bits >>= 8
            nb -= 8
    if nb:
        data.append(bits & 255)
    sub = b"".join(bytes((len(data[i:i + 255]),)) + bytes(data[i:i + 255]) for i in range(0, len(data), 255))
    g = (b"GIF89a" + struct.pack("<HHBBB", w, h, 0xF7, 0, 0) + pal
         + b"," + struct.pack("<HHHHB", 0, 0, w, h, 0) + b"\x08" + sub + b"\x00;")
    open(path, "wb").write(g)


gif(os.path.join(out, "r2_gif.gif"), 20, 10)


def tif(path, w, h):
    pix = b"".join(bytes(((x * 16) & 255, (y * 16) & 255, 64)) for y in range(h) for x in range(w))
    entries = [  # tag, type, count, value
        (256, 3, 1, w), (257, 3, 1, h), (258, 3, 3, None), (259, 3, 1, 1), (262, 3, 1, 2),
        (273, 4, 1, None), (277, 3, 1, 3), (278, 3, 1, h), (279, 4, 1, len(pix)),
        (282, 5, 1, None), (283, 5, 1, None), (296, 3, 1, 2)]
    ifd_off = 8
    ifd_size = 2 + 12 * len(entries) + 4
    extra_off = ifd_off + ifd_size
    bps_off = extra_off
    res_off = bps_off + 6
    pix_off = res_off + 16
    ifd = struct.pack("<H", len(entries))
    for tag, typ, cnt, val in entries:
        if tag == 258:
            val = bps_off
        elif tag == 273:
            val = pix_off
        elif tag in (282, 283):
            val = res_off if tag == 282 else res_off + 8
        if typ == 3 and cnt == 1:
            ifd += struct.pack("<HHIHH", tag, typ, cnt, val, 0)
        else:
            ifd += struct.pack("<HHII", tag, typ, cnt, val)
    ifd += struct.pack("<I", 0)
    data = (b"II*\0" + struct.pack("<I", ifd_off) + ifd + struct.pack("<HHH", 8, 8, 8)
            + struct.pack("<IIII", 72, 1, 72, 1) + pix)
    open(path, "wb").write(data)


tif(os.path.join(out, "r2_tif.tif"), 16, 16)


def wmf(path):
    def rec(func, *words):
        return struct.pack("<IH", 3 + len(words), func) + struct.pack("<%dh" % len(words), *words)
    recs = (rec(0x020B, 0, 0)            # META_SETWINDOWORG y, x
            + rec(0x020C, 1000, 2000)    # META_SETWINDOWEXT y, x
            + struct.pack("<IHHIh", 7, 0x02FC, 0, 0x0000FF, 0)  # CREATEBRUSHINDIRECT solid red
            + rec(0x012D, 0)             # SELECTOBJECT 0
            + rec(0x041B, 900, 1900, 100, 100)  # RECTANGLE bottom right top left
            + rec(0x0000))               # EOF
    size_words = (18 + len(recs)) // 2
    hdr = struct.pack("<HHHIHIH", 1, 9, 0x0300, size_words, 1, 7, 0)
    # placeable header: key, hmf, bbox(l,t,r,b), inch, reserved, checksum
    ph = struct.pack("<IHhhhhHI", 0x9AC6CDD7, 0, 0, 0, 2000, 1000, 1440, 0)
    cs = 0
    for (v,) in struct.iter_unpack("<H", ph):
        cs ^= v
    ph += struct.pack("<H", cs)
    open(path, "wb").write(ph + hdr + recs)


wmf(os.path.join(out, "r2_wmf.wmf"))
print("ok")

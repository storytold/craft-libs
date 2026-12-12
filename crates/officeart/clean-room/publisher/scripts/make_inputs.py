"""Write a small 24-bit BMP used as the picture input (stdlib only).
Usage: python -I make_inputs.py <out.bmp>"""
import struct
import sys

w, h = 16, 8
row = b"".join(bytes((0, 0, 255)) if x < 8 else bytes((255, 0, 0)) for x in range(w))
row += b"\0" * ((4 - len(row) % 4) % 4)
pix = row * h
hdr = struct.pack("<IiiHHIIiiII", 40, w, h, 1, 24, 0, len(pix), 2835, 2835, 0, 0)
data = b"BM" + struct.pack("<IHHI", 14 + len(hdr) + len(pix), 0, 0, 14 + len(hdr)) + hdr + pix
with open(sys.argv[1], "wb") as f:
    f.write(data)

# Second, different picture (8x8 solid green) written next to the first as <name>_b.bmp
w2, h2 = 8, 8
pix2 = bytes((0, 255, 0)) * w2 * h2
hdr2 = struct.pack("<IiiHHIIiiII", 40, w2, h2, 1, 24, 0, len(pix2), 2835, 2835, 0, 0)
data2 = b"BM" + struct.pack("<IHHI", 14 + 40 + len(pix2), 0, 0, 54) + hdr2 + pix2
with open(sys.argv[1].replace(".bmp", "_b.bmp"), "wb") as f:
    f.write(data2)

"""Make same-length patched copies of p16_rect.pub to test which table wins when a
boolean property set is split between OfficeArtFOPT and OfficeArtTertiaryFOPT.

Usage: python -I patch_bool.py <in.pub> <outdir>
Target: the shape whose ClientData 0x6801 is present (the user's rectangle).
Variants:
  _terLineOff : TertiaryFOPT 0x01FF |= 0x00080000 (fUsefLine=1, fLine=0) while FOPT keeps
                fUsefLine=1, fLine=1   -> the two tables conflict about the line
  _foptLineOff: FOPT 0x01FF fLine bit cleared (0x00080008 -> 0x00080000): control, no conflict
  _terFillOff : TertiaryFOPT 0x01BF |= 0x00100000 (fUsefFilled=1, fFilled=0) while FOPT says filled
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyse_r2 as a  # noqa: E402
import cfb  # noqa: E402

src, outdir = sys.argv[1], sys.argv[2]
segs = {}
stm = bytearray(cfb.read_cfb(src, segs)["Escher/EscherStm"])
seg = segs["Escher/EscherStm"]
nodes = []
a.parse(bytes(stm), 0, len(stm), 0, nodes, top=True)
target = None
for n, kids in a.shapes(bytes(stm), nodes):
    if any(k["typ"] == 0xF011 for k in kids):
        target = kids
entries = {}
for k in target:
    if k["typ"] in (0xF00B, 0xF122):
        for i in range(k["inst"]):
            off = k["off"] + 8 + 6 * i
            opid, val = struct.unpack_from("<HI", stm, off)
            entries[(k["typ"], opid & 0x3FFF)] = (off + 2, val)
print({f"{t:04X}/{p:04X}": hex(v) for (t, p), (o, v) in entries.items() if p in (0x1FF, 0x1BF)})


def write(tag, patches):
    s = bytearray(stm)
    for off, val in patches:
        s[off:off + 4] = struct.pack("<I", val)
    raw = bytearray(open(src, "rb").read())
    pos = 0
    for foff, n in seg:
        take = min(n, len(s) - pos)
        if take <= 0:
            break
        raw[foff:foff + take] = s[pos:pos + take]
        pos += take
    out = os.path.join(outdir, os.path.splitext(os.path.basename(src))[0] + "_" + tag + ".pub")
    open(out, "wb").write(bytes(raw))
    assert cfb.read_cfb(out)["Escher/EscherStm"] == bytes(s)
    print("wrote", out, [(hex(o), hex(v)) for o, v in patches])


o, v = entries[(0xF122, 0x1FF)]
write("terLineOff", [(o, v | 0x00080000)])
o, v = entries[(0xF00B, 0x1FF)]
write("foptLineOff", [(o, v & ~0x8)])
if (0xF122, 0x1BF) in entries:
    o, v = entries[(0xF122, 0x1BF)]
    write("terFillOff", [(o, v | 0x00100000)])
else:
    print("no TertiaryFOPT 0x01BF on this shape; terFillOff not written")

# reverse conflict: FOPT says no line, Tertiary says line (fUsefLine=1, fLine=1)
o1, v1 = entries[(0xF00B, 0x1FF)]
o2, v2 = entries[(0xF122, 0x1FF)]
write("foptOffTerOn", [(o1, v1 & ~0x8), (o2, v2 | 0x00080008)])

"""Rewrite EscherStm of a Publisher-saved .pub in place with its top-level drawing
containers reordered and/or pad values reassigned (same total stream length).

Usage: python -I reorder_drawings.py <in.pub> <outdir>

The stream is parsed as: DggContainer, then (pad u32, DgContainer) repeated.
Each DgContainer's FDG drawing id (recInstance of 0xF008) is read.
Variants written (all keep total length):
  _swapTagged : DgContainers in a new order, each preceded by (its drawingId - 1)
                i.e. the pad travels with the container it precedes
  _swapCount  : same new order, pads kept in the original positional order (2,1,0)
The new order moves the original first DgContainer to the middle:
  original [A,B,C] -> [B,A,C]  (C, the page drawing, stays last)
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402

src, outdir = sys.argv[1], sys.argv[2]
segs = {}
stm = cfb.read_cfb(src, segs)["Escher/EscherStm"]
seg = segs["Escher/EscherStm"]

off = 0
vi, typ, ln = struct.unpack_from("<HHI", stm, 0)
assert typ == 0xF000
dgg = stm[0:8 + ln]
off = 8 + ln
dgs = []  # (pad, bytes, drawingId)
while off < len(stm):
    pad = struct.unpack_from("<I", stm, off)[0]
    off += 4
    vi, typ, ln = struct.unpack_from("<HHI", stm, off)
    assert typ == 0xF002, hex(typ)
    body = stm[off:off + 8 + ln]
    fvi, ftyp = struct.unpack_from("<HH", body, 8)
    assert ftyp == 0xF008
    dgs.append((pad, body, fvi >> 4))
    off += 8 + ln
print("original:", [(p, d, len(b)) for p, b, d in dgs])
orig_pads = [p for p, _, _ in dgs]
order = [1, 0, 2]
variants = {
    "swapTagged": [(dgs[i][2] - 1, dgs[i][1]) for i in order],
    "swapCount": [(orig_pads[k], dgs[i][1]) for k, i in enumerate(order)],
}
raw = open(src, "rb").read()
for tag, items in variants.items():
    new = bytearray(dgg)
    for pad, body in items:
        new += struct.pack("<I", pad) + body
    assert len(new) == len(stm)
    b = bytearray(raw)
    pos = 0
    for foff, n in seg:
        take = min(n, len(new) - pos)
        if take <= 0:
            break
        b[foff:foff + take] = new[pos:pos + take]
        pos += take
    out = os.path.join(outdir, os.path.splitext(os.path.basename(src))[0] + f"_{tag}.pub")
    open(out, "wb").write(bytes(b))
    # verify by re-reading
    chk = cfb.read_cfb(out)["Escher/EscherStm"]
    assert chk == bytes(new)
    print("wrote", out, "pads/ids:", [(p, struct.unpack_from("<H", bd, 8)[0] >> 4) for p, bd in items])

# identity rewrite as a control for the patching method itself
b = bytearray(raw)
pos = 0
for foff, n in seg:
    take = min(n, len(stm) - pos)
    if take <= 0:
        break
    b[foff:foff + take] = stm[pos:pos + take]
    pos += take
assert bytes(b) == raw
print("identity rewrite reproduces the file byte-for-byte")

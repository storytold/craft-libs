"""Make patched copies of a Publisher-saved .pub whose EscherStm pad u32s are changed.

Usage: python -I patch_pads.py <in.pub> <outdir>
Writes:
  <stem>_padX11.pub   every inter-container pad u32 replaced by 0x11111111
  <stem>_padREV.pub   pad values reversed in order (2,1,0 -> 0,1,2)
  <stem>_padBIG.pub   every pad replaced by 0xFFFFFFFF
  <stem>_pad<i>inc.pub / _pad<i>x11.pub  only pad i changed (+1 / 0x11111111)
The patch is done in place (same length) by locating each pad through a unique
16-byte context window from the stream (the stream is read with cfb.py).
Pads are found by walking the top level: after each 0xF000/0xF002 whose counted end
is not the stream end, the next 4 bytes are the pad.
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402

src, outdir = sys.argv[1], sys.argv[2]
raw = open(src, "rb").read()
stm = cfb.read_cfb(src)["Escher/EscherStm"]
pads = []
off = 0
while off + 8 <= len(stm):
    vi, typ, ln = struct.unpack_from("<HHI", stm, off)
    end = off + 8 + ln
    if typ in (0xF000, 0xF002) and end < len(stm):
        pads.append(end)
        off = end + 4
    else:
        off = end
vals = [struct.unpack_from("<I", stm, p)[0] for p in pads]
print("pads at stream offsets", pads, "values", vals)

locs = []
for p in pads:
    ctx = stm[p - 6:p + 10]
    hits = []
    i = raw.find(ctx)
    while i >= 0:
        hits.append(i)
        i = raw.find(ctx, i + 1)
    if len(hits) != 1:
        sys.exit(f"context for pad at {p} found {len(hits)} times; aborting")
    locs.append(hits[0] + 6)
print("file offsets", locs)

stem = os.path.splitext(os.path.basename(src))[0]
variants = {
    "padX11": [0x11111111] * len(pads),
    "padREV": list(reversed(vals)),
    "padBIG": [0xFFFFFFFF] * len(pads),
}
for i in range(len(pads)):
    inc = list(vals)
    inc[i] = vals[i] + 1
    variants[f"pad{i}inc"] = inc
    x = list(vals)
    x[i] = 0x11111111
    variants[f"pad{i}x11"] = x
for tag, newvals in variants.items():
    b = bytearray(raw)
    for loc, v in zip(locs, newvals):
        b[loc:loc + 4] = struct.pack("<I", v)
    out = os.path.join(outdir, f"{stem}_{tag}.pub")
    open(out, "wb").write(bytes(b))
    print("wrote", out, [hex(v) for v in newvals])

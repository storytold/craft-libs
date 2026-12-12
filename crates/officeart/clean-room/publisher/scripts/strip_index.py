"""R6(a): remove drawing-index u32s from Escher/EscherStm and fix the CFB stream size.

Usage: python -I strip_index.py <in.pub> <outdir>
Writes three files next to each other:
  <stem>_rewrite.pub   control: stream rewritten through the same code path, unchanged bytes and size
  <stem>_noidx1.pub    first u32 removed (stream 4 bytes shorter)
  <stem>_noidxall.pub  every u32 removed (stream 4*N bytes shorter)
Requires the stream to stay in the same number of sectors (mini-sectors of 64 bytes, or
regular sectors), so only the directory entry's size field changes ([MS-CFB] 2.6.1, offset 120).
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyse_r2 as a  # noqa: E402
import cfb  # noqa: E402

src, outdir = sys.argv[1], sys.argv[2]
raw0 = open(src, "rb").read()
segs = {}
stm = cfb.read_cfb(src, segs)["Escher/EscherStm"]
seg = segs["Escher/EscherStm"]
nodes = []
a.parse(stm, 0, len(stm), 0, nodes, top=True)
idx = [n for n in nodes if n["kind"] == "u32"]
print("u32 at offsets", [(n["off"], n["val"]) for n in idx], "stream size", len(stm))

name = "EscherStm".encode("utf-16-le")
cands = [p for p in range(0, len(raw0) - 128, 128)
         if raw0[p:p + len(name)] == name and struct.unpack_from("<H", raw0, p + 64)[0] == 20
         and raw0[p + 66] == 2]
assert len(cands) == 1, cands
dirent = cands[0]
assert struct.unpack_from("<Q", raw0, dirent + 120)[0] & 0xFFFFFFFF == len(stm)
unit = seg[0][1]
print("directory entry at file offset", dirent, "sector unit", unit, "pieces", len(seg))


def emit(tag, new):
    assert -(-len(new) // unit) == -(-len(stm) // unit), "sector count would change"
    raw = bytearray(raw0)
    buf = new + b"\0" * (len(seg) * unit - len(new))
    pos = 0
    for foff, n in seg:
        raw[foff:foff + n] = buf[pos:pos + n]
        pos += n
    struct.pack_into("<I", raw, dirent + 120, len(new))
    out = os.path.join(outdir, os.path.splitext(os.path.basename(src))[0] + "_" + tag + ".pub")
    open(out, "wb").write(bytes(raw))
    back = cfb.read_cfb(out)["Escher/EscherStm"]
    assert back == new
    chk = []
    a.parse(back, 0, len(back), 0, chk, top=True)
    print("wrote", out, "size", len(new), "top-level:",
          " ".join(("u32" if n["kind"] == "u32" else "%04X" % n["typ"]) for n in chk))


emit("rewrite", stm)
o = idx[0]["off"]
emit("noidx1", stm[:o] + stm[o + 4:])
s = bytearray(stm)
for n in reversed(idx):
    del s[n["off"]:n["off"] + 4]
emit("noidxall", bytes(s))

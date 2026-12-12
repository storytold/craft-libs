"""Check, for every top-level u32 found between Escher records, whether it equals
(drawing id of the following DgContainer's FDG) - 1, and that no u32 follows the last.

Usage: python -I check_pad_vs_dgid.py <file.pub> [...]
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402

ok = bad = 0
for path in sys.argv[1:]:
    stm = cfb.read_cfb(path).get("Escher/EscherStm")
    if stm is None:
        continue
    off, rows, trailing = 0, [], None
    while off + 8 <= len(stm):
        vi, typ, ln = struct.unpack_from("<HHI", stm, off)
        if 0xF000 <= typ <= 0xFFFF:
            if typ == 0xF002:
                fvi = struct.unpack_from("<H", stm, off + 8)[0]
                rows.append(("Dg", fvi >> 4))
            else:
                rows.append((f"{typ:04X}", None))
            off += 8 + ln
        else:
            rows.append(("u32", struct.unpack_from("<I", stm, off)[0]))
            off += 4
    if off != len(stm):
        trailing = len(stm) - off
    for i, (k, v) in enumerate(rows):
        if k == "u32":
            nk, nv = rows[i + 1] if i + 1 < len(rows) else (None, None)
            if nk == "Dg" and v == nv - 1:
                ok += 1
            else:
                bad += 1
                print("MISMATCH", os.path.basename(path), i, v, nk, nv)
    print(os.path.basename(path), " ".join(f"{k}:{v}" if v is not None else k for k, v in rows),
          "last_is_Dg_without_u32" if rows and rows[-1][0] == "Dg" else "LAST_NOT_DG",
          "" if trailing is None else f"TRAILING_BYTES={trailing}")
print(f"TOTAL u32==next_dgid-1: {ok}  mismatches: {bad}")

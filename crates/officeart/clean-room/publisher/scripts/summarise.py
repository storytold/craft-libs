"""Aggregate facts across all Publisher-saved test files (stdlib only).

Usage: python -I summarise.py <file.pub> [...]
Prints:
  - per file: top-level layout (record types and inter-record u32s)
  - for 0xF010 / 0xF011 / 0xF00D: lead-u32 relation to recLen, pair counts,
    leftover bytes, ID sequences, header ver/inst, how many of each ID sequence
  - whether any non-top-level gap/invalid header was seen
"""
import collections
import io
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import escher_dump  # noqa: E402

lead_rel = collections.Counter()
seqs = collections.Counter()
leftovers = collections.Counter()
layouts = collections.Counter()
invalid = []
bydg = collections.Counter()
one2001 = collections.Counter()
for path in sys.argv[1:]:
    buf = io.StringIO()
    stats = escher_dump.dump_file(path, buf)
    name = os.path.basename(path)
    top = []
    for st in stats:
        if st[0] == "TOPEND":
            _, typ, start, ln, end, slen, nxt, u32, v0, v4 = st
            # show the following u32 only when it is NOT the header of a next record
            top.append(f"{typ:04X}" + ("" if (u32 is None or v0) else f"+[{u32}]"))
        elif st[0] == "PAIRS":
            _, typ, lead, ln, n, left, ids, dg, vh, vals = st
            bydg[(name[:3], f"dg{dg}", f"{typ:04X}", f"ver=0x{vh[0]:X} inst=0x{vh[1]:03X}",
                  " ".join(f"{i:04X}" for i in ids) or "(no pairs)")] += 1
            if ids and ids[0] == 0x2001 and len(ids) == 1:
                one2001[(name[:3], f"dg{dg}", f"{typ:04X}", vals[0])] += 1
            lead_rel[(f"{typ:04X}", "lead==recLen" if lead == ln else f"lead={lead} recLen={ln}")] += 1
            leftovers[(f"{typ:04X}", left)] += 1
            seqs[(f"{typ:04X}", tuple(f"{i:04X}" for i in ids))] += 1
        elif st[0] == "INVALID":
            invalid.append((name, st))
    # the Escher streams are dumped in order EscherStm, EscherDelayStm; split for display
    layouts[" ".join(top)] += 1
    print(f"{name}: {' '.join(top) if top else '(no Escher streams)'}")

print("\nTop-level layouts (count of files):")
for k, v in layouts.most_common():
    print(f"  {v:3d}  {k}")
print("\nLead u32 vs recLen:")
for k, v in sorted(lead_rel.items()):
    print(f"  {v:4d}  {k}")
print("\nLeftover bytes after whole 6-byte pairs:")
for k, v in sorted(leftovers.items()):
    print(f"  {v:4d}  {k}")
print("\nID sequences per record type:")
for k, v in sorted(seqs.items()):
    print(f"  {v:4d}  {k[0]}  {' '.join(k[1]) if k[1] else '(no pairs)'}")
print("\nBy saver prefix, drawing id, type, header ver/inst, ID sequence:")
for k, v in sorted(bydg.items()):
    print(f"  {v:4d}  {'  '.join(k)}")
print("\nRecords whose only pair is 0x2001: value distribution:")
for k, v in sorted(one2001.items()):
    print(f"  {v:4d}  {'  '.join(map(str, k))}")
print("\nInvalid/gap headers inside containers:", invalid if invalid else "none")

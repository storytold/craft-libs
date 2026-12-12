"""Minimal reader for the Contents chunk directory, written from pub-format ch.2 prose,
used only to test the claim that ClientData 0x6801 is a Contents sequence number.

Usage: python -I contents_dir.py <file.pub> [...]
For each file prints every directory entry (seq, chunk type, offset, parent) and, for
page chunks (type 0x43), the u32 values of type-0x70 blocks inside property 0x02;
for shape/table/group chunks, properties 0x09 (border art index) and 0x27 (story ID).
"""
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402

FIXED = {}
for t in (0x05, 0x08, 0x0A, 0x78):
    FIXED[t] = 0
for t in (0x07, 0x10, 0x12, 0x18, 0x1A):
    FIXED[t] = 2
for t in (0x20, 0x22, 0x58, 0x68, 0x70, 0xB8):
    FIXED[t] = 4
FIXED[0x28] = 8
FIXED[0x38] = 16
FIXED[0x48] = 24
VAR = {0x80, 0x82, 0x88, 0x8A, 0x90, 0x98, 0xA0, 0xC0}


def blocks(buf, off, end):
    """Yield (id, type, value_or_(start,end)) until end; stop on unknown type."""
    while off + 2 <= end:
        pid, typ = buf[off], buf[off + 1]
        off += 2
        if typ in FIXED:
            n = FIXED[typ]
            raw = buf[off:off + n]
            val = int.from_bytes(raw, "little") if n in (2, 4) else raw
            yield pid, typ, val
            off += n
        elif typ in VAR:
            ln = struct.unpack_from("<I", buf, off)[0]
            yield pid, typ, (off + 4, off + ln)
            off += ln
        else:
            yield pid, typ, ("UNKNOWN_TYPE", off)
            return


def main(path):
    c = cfb.read_cfb(path).get("Contents")
    print("FILE", os.path.basename(path), "magic", c[:4].hex())
    trailer = struct.unpack_from("<I", c, 0x1A)[0]
    tlen = struct.unpack_from("<I", c, trailer)[0]
    directory = None
    for pid, typ, val in blocks(c, trailer + 4, trailer + tlen):
        if typ == 0x90:
            directory = val
    if directory is None:
        print("  no directory found")
        return
    entries = []
    for seq, (pid, typ, val) in enumerate(blocks(c, *directory)):
        ent = {"seq": seq}
        if typ == 0x88:
            for p2, t2, v2 in blocks(c, *val):
                if p2 in (0x02, 0x04, 0x05) and isinstance(v2, int):
                    ent[p2] = v2
        entries.append(ent)
    for e in entries:
        if 0x02 in e and 0x04 in e:
            line = f"  seq={e['seq']} (0x{e['seq']:X}) type=0x{e[0x02]:02X} off={e[0x04]}"
            if 0x05 in e:
                line += f" parent={e[0x05]}"
            if e[0x02] == 0x43:
                off = e[0x04]
                clen = struct.unpack_from("<I", c, off)[0]
                shapes = []
                master = None
                for pid, typ, val in blocks(c, off + 4, off + clen):
                    if pid == 0x02 and isinstance(val, tuple) and typ in VAR:
                        shapes = [v for p3, t3, v in blocks(c, *val) if t3 == 0x70]
                    if pid == 0x0D and isinstance(val, int):
                        master = val
                line += f" page_shapes={shapes} master={master}"
            if e[0x02] in (0x01, 0x20, 0x10, 0x30):
                off = e[0x04]
                clen = struct.unpack_from("<I", c, off)[0]
                for pid, typ, val in blocks(c, off + 4, off + clen):
                    if pid in (0x09, 0x27) and isinstance(val, int):
                        line += f" prop0x{pid:02X}={val}"
            print(line)


if __name__ == "__main__":
    for f in sys.argv[1:]:
        main(f)

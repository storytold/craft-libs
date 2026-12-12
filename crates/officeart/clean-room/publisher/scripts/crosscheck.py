"""Cross-check client anchor / client data pair meanings against Publisher's own COM
values (from the generator logs) and against the Contents chunk directory.

Usage: python -I crosscheck.py <logs_dir> <file.pub> [...]

Reads every SHAPE line in <logs_dir>/gen_*.log:
  SHAPE <file> <pageN|masterN> <idx> <name> <ID> <type> <left> <top> <width> <height>
(COM units: points from the page's top-left corner; page size from the DOC line.)

For each shape container in EscherStm that has ClientData 0x6801:
  - check 0x6801 equals the COM Shape.ID of a shape listed for that file
  - check the four ClientAnchor values against the COM rectangle converted to EMU
    measured from the page centre: L = (left - pageW/2) * 12700, etc.
  - check the Contents directory entry with that sequence number exists and its type,
    and whether a page chunk lists it.
"""
import glob
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402
import contents_dir  # noqa: E402

CONT = {0xF000, 0xF001, 0xF002, 0xF003, 0xF004, 0xF005}


def shapes_from_stream(stm):
    """Yield dicts for each SpContainer: {anchor:[(id,val)], data:[(id,val)], child:rect, fsp:(spid,flags,type)}"""
    out = []

    def pairs(body):
        return [struct.unpack_from("<Hi", body, 4 + 6 * i) for i in range((len(body) - 4) // 6)]

    def walk(start, end, top):
        off = start
        while off + 8 <= end:
            vi, typ, ln = struct.unpack_from("<HHI", stm, off)
            if not (0xF000 <= typ <= 0xFFFF):
                if top:
                    off += 4  # inter-drawing u32
                    continue
                return
            b0, b1 = off + 8, off + 8 + ln
            if typ == 0xF004:
                sh = {}
                o = b0
                while o + 8 <= b1:
                    _, t2, l2 = struct.unpack_from("<HHI", stm, o)
                    body = stm[o + 8:o + 8 + l2]
                    if t2 == 0xF010:
                        sh["anchor"] = pairs(body)
                    elif t2 == 0xF011:
                        sh["data"] = pairs(body)
                    elif t2 == 0xF00F:
                        sh["child"] = struct.unpack_from("<iiii", body, 0)
                    elif t2 == 0xF00A:
                        sh["fsp"] = struct.unpack_from("<II", body, 0) + (struct.unpack_from("<H", stm, o)[0] >> 4,)
                    o += 8 + l2
                out.append(sh)
            elif typ in CONT:
                walk(b0, b1, False)
            off = b1

    walk(0, len(stm), True)
    return out


def load_logs(logdir):
    shapes, pages = {}, {}
    for lf in sorted(glob.glob(os.path.join(logdir, "gen_*.log"))):
        for line in open(lf, encoding="utf-8", errors="replace"):
            line = line.rstrip("\r\n")
            if line.startswith("DOC "):
                parts = dict(x.split("=") for x in line.split()[2:])
                pages[line.split()[1]] = (float(parts["pageW"]), float(parts["pageH"]))
            elif line.startswith("SHAPE\t"):
                f = line.split("\t")
                shapes.setdefault(f[1], {})[int(f[5])] = (f[2], f[4]) + tuple(float(x) for x in f[7:11])
    return shapes, pages


def main():
    logdir = sys.argv[1]
    com, pages = load_logs(logdir)
    totals = {"anchor_ok": 0, "anchor_bad": 0, "id_ok": 0, "id_missing": 0, "dir_ok": 0, "dir_bad": 0}
    for path in sys.argv[2:]:
        name = os.path.basename(path)
        streams = cfb.read_cfb(path)
        stm = streams.get("Escher/EscherStm")
        if stm is None:
            continue
        print("FILE", name)
        # Contents directory
        import io
        import contextlib
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            contents_dir.main(path)
        dirtypes, onpage = {}, {}
        for line in buf.getvalue().splitlines():
            if line.strip().startswith("seq="):
                kv = line.split()
                seq = int(kv[0].split("=")[1])
                dirtypes[seq] = kv[2].split("=")[1]
                if "page_shapes=" in line:
                    lst = line.split("page_shapes=")[1].split("]")[0].strip("[")
                    for v in filter(None, (x.strip() for x in lst.split(","))):
                        onpage[int(v)] = seq
        pw, ph = pages.get(name, (612.0, 792.0))
        for sh in shapes_from_stream(stm):
            data = dict(sh.get("data", []))
            if 0x6801 not in data:
                continue
            seq = data[0x6801]
            msg = f"  spid={sh['fsp'][0]} 0x6801={seq}"
            t = dirtypes.get(seq)
            if t:
                totals["dir_ok"] += 1
                msg += f" Contents[seq].type={t} on_page_chunk={onpage.get(seq)}"
            else:
                totals["dir_bad"] += 1
                msg += " Contents[seq]=MISSING"
            c = com.get(name, {}).get(seq)
            if c is None:
                totals["id_missing"] += 1
                msg += " COM-ID: no COM shape with this ID (child of group?)"
            else:
                totals["id_ok"] += 1
                where, sname, left, top, w, h = c
                msg += f" COM: {where} '{sname}'"
                anc = dict(sh.get("anchor", []))
                if all(k in anc for k in (0x2001, 0x2002, 0x2003, 0x2004)):
                    exp = (round((left - pw / 2) * 12700), round((top - ph / 2) * 12700),
                           round((left + w - pw / 2) * 12700), round((top + h - ph / 2) * 12700))
                    got = (anc[0x2001], anc[0x2002], anc[0x2003], anc[0x2004])
                    ok = exp == got
                    totals["anchor_ok" if ok else "anchor_bad"] += 1
                    msg += f" anchor={got} expected={exp} {'OK' if ok else 'MISMATCH'}"
            print(msg)
    print("TOTALS", totals)


if __name__ == "__main__":
    main()

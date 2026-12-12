"""Dump Escher/EscherStm and Escher/EscherDelayStm of .pub files (stdlib only).

Usage: python -I escher_dump.py <file.pub> [...]

For every record: offset, header fields, and for selected atoms a decode.
Record header per [MS-ODRAW] 2.2.1: u16 (recVer low 4 bits | recInstance << 4),
u16 recType, u32 recLen.

Pad probing: wherever a record ends (at any nesting level), if the bytes that follow
are NOT the next record of the parent (or the parent's end), this tool reports it as
GAP. At the top level of a stream, after every record it prints a line
  TOPEND <type> end=<off> next4=<hex> u32=<n> as_hdr_noskip=<valid?> as_hdr_skip4=<valid?>
so both reading strategies ("always skip 4" and "skip only if the next 8 bytes are not
a valid header") can be evaluated. A header is "valid" here when: recType is in
0xF000..0xFFFF ([MS-ODRAW] 2.2.1), recVer == 0xF iff the type is a known container,
and recLen fits in the bytes that remain.

Client anchor (0xF010) / client data (0xF011) bodies are decoded as
  u32 lead, then (u16 id, u32 value) pairs, with any leftover bytes reported.
"""
import struct
import sys
import os

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402

CONTAINERS = {0xF000, 0xF001, 0xF002, 0xF003, 0xF004, 0xF005, 0xF118, 0xF11F}
NAMES = {
    0xF000: "DggContainer", 0xF001: "BStoreContainer", 0xF002: "DgContainer",
    0xF003: "SpgrContainer", 0xF004: "SpContainer", 0xF005: "SolverContainer",
    0xF006: "FDGGBlock", 0xF007: "FBSE", 0xF008: "FDG", 0xF009: "FSPGR",
    0xF00A: "FSP", 0xF00B: "FOPT", 0xF00D: "ClientTextbox", 0xF00F: "ChildAnchor",
    0xF010: "ClientAnchor", 0xF011: "ClientData", 0xF012: "FConnectorRule",
    0xF118: "FRITContainer", 0xF119: "FDGSL", 0xF11A: "ColorMRUContainer",
    0xF11E: "SplitMenuColorContainer", 0xF11F: "?F11F", 0xF121: "SecondaryFOPT",
    0xF122: "TertiaryFOPT", 0xF01A: "BlipEMF", 0xF01B: "BlipWMF", 0xF01C: "BlipPICT",
    0xF01D: "BlipJPEG", 0xF01E: "BlipPNG", 0xF01F: "BlipDIB", 0xF029: "BlipTIFF",
    0xF02A: "BlipJPEG_CMYK",
}


def hdr(buf, off):
    if off + 8 > len(buf):
        return None
    vi, typ, ln = struct.unpack_from("<HHI", buf, off)
    return vi & 0xF, vi >> 4, typ, ln


def valid_hdr(buf, off, limit):
    h = hdr(buf, off)
    if h is None or off + 8 > limit:
        return False
    ver, inst, typ, ln = h
    if not (0xF000 <= typ <= 0xFFFF):
        return False
    if (ver == 0xF) != (typ in CONTAINERS):
        return False
    return off + 8 + ln <= limit


def name(t):
    return NAMES.get(t, "?")


class Dumper:
    def __init__(self, out):
        self.out = out
        self.stats = []
        self.cur_dg = None
        self.cur_hdr = None

    def p(self, s):
        self.out.write(s + "\n")

    def decode_pairs(self, buf, off, ln, typ, depth):
        ind = "  " * depth
        body = buf[off:off + ln]
        if len(body) < 4:
            self.p(f"{ind}  [{name(typ)}] body too short: {body.hex()}")
            return
        lead = struct.unpack_from("<I", body, 0)[0]
        rel = "==recLen" if lead == ln else ("==recLen+8" if lead == ln + 8 else "!=recLen")
        n_pairs = (ln - 4) // 6
        left = (ln - 4) % 6
        self.p(f"{ind}  lead_u32={lead} ({rel}) recLen={ln} pairs={n_pairs} leftover={left}")
        ids = []
        for i in range(n_pairs):
            pid, val = struct.unpack_from("<HI", body, 4 + 6 * i)
            sval = struct.unpack_from("<i", body, 4 + 6 * i + 2)[0]
            ids.append(pid)
            self.p(f"{ind}    pair id=0x{pid:04X} u32=0x{val:08X} ({val}) s32={sval}")
        if left:
            self.p(f"{ind}    leftover bytes: {body[4 + 6 * n_pairs:].hex()}")
        self.stats.append(("PAIRS", typ, lead, ln, n_pairs, left, ids,
                           self.cur_dg, self.cur_hdr,
                           [struct.unpack_from("<i", body, 6 + 6 * i)[0] for i in range(n_pairs)]))

    def walk(self, buf, start, end, depth, top):
        off = start
        while off < end:
            if not valid_hdr(buf, off, end):
                self.p(f"{'  ' * depth}GAP/INVALID at {off} (parent end {end}): "
                       f"{buf[off:min(off + 16, end)].hex()}")
                self.stats.append(("INVALID", off, end, depth))
                return
            ver, inst, typ, ln = hdr(buf, off)
            ind = "  " * depth
            self.p(f"{ind}@{off} {name(typ)} 0x{typ:04X} ver=0x{ver:X} inst=0x{inst:03X} len={ln}")
            body = off + 8
            rend = body + ln
            self.cur_hdr = (ver, inst)
            if typ in CONTAINERS:
                self.walk(buf, body, rend, depth + 1, False)
            else:
                self.atom(buf, body, ln, typ, inst, depth)
            off = rend
            if top:
                nxt = buf[off:off + 4]
                u32 = struct.unpack("<I", nxt)[0] if len(nxt) == 4 else None
                v0 = valid_hdr(buf, off, end)
                v4 = valid_hdr(buf, off + 4, end)
                self.p(f"TOPEND {name(typ)} 0x{typ:04X} start={off - ln - 8} recLen={ln} end={off} "
                       f"streamlen={end} next4={nxt.hex()} u32={u32} "
                       f"as_hdr_noskip={v0} as_hdr_skip4={v4} "
                       f"end+4==streamlen={off + 4 == end}")
                self.stats.append(("TOPEND", typ, off - ln - 8, ln, off, end, nxt.hex(), u32, v0, v4))
                if typ in (0xF000, 0xF002) and not v0 and (v4 or off + 4 == end):
                    self.p(f"  (skipping 4 bytes after 0x{typ:04X})")
                    off += 4
                elif not v0 and off < end:
                    if v4 or off + 4 == end:
                        self.p(f"  (non-F000/F002 record also followed by 4 extra bytes; skipping)")
                        off += 4
                    else:
                        self.p("  (cannot continue)")
                        return

    def atom(self, buf, off, ln, typ, inst, depth):
        ind = "  " * depth
        b = buf[off:off + ln]
        if typ in (0xF010, 0xF011, 0xF00D):
            self.decode_pairs(buf, off, ln, typ, depth)
        elif typ == 0xF00A and ln >= 8:
            spid, fl = struct.unpack_from("<II", b, 0)
            self.p(f"{ind}  spid={spid} flags=0x{fl:08X} shapetype={inst}")
        elif typ == 0xF008 and ln >= 8:
            csp, spidcur = struct.unpack_from("<II", b, 0)
            self.p(f"{ind}  drawingId={inst} csp={csp} spidCur={spidcur}")
            self.cur_dg = inst
        elif typ == 0xF006 and ln >= 16:
            spidMax, cidcl, cspSaved, cdgSaved = struct.unpack_from("<IIII", b, 0)
            self.p(f"{ind}  spidMax={spidMax} cidcl={cidcl} cspSaved={cspSaved} cdgSaved={cdgSaved}")
            for i in range((ln - 16) // 8):
                dgid, cspid = struct.unpack_from("<II", b, 16 + 8 * i)
                self.p(f"{ind}    IDCL dgid={dgid} cspidCur={cspid}")
        elif typ in (0xF009, 0xF00F) and ln >= 16:
            self.p(f"{ind}  rect={struct.unpack_from('<iiii', b, 0)}")
        elif typ in (0xF00B, 0xF122, 0xF121):
            n = inst
            for i in range(min(n, ln // 6)):
                pid, val = struct.unpack_from("<HI", b, 6 * i)
                self.p(f"{ind}    opt 0x{pid:04X} = 0x{val:08X} ({val})")
        elif typ == 0xF007 and ln >= 36:
            btWin, btMac = b[0], b[1]
            size, cRef, foDelay = struct.unpack_from("<III", b, 20)
            self.p(f"{ind}  btWin={btWin} btMac={btMac} uid={b[2:18].hex()} size={size} cRef={cRef} "
                   f"foDelay=0x{foDelay:08X} extra={b[32:].hex()}")
        else:
            self.p(f"{ind}  body[:32]={b[:32].hex()}")


def dump_file(path, out):
    streams = cfb.read_cfb(path)
    d = Dumper(out)
    out.write(f"FILE {os.path.basename(path)}\n")
    for sname in ("Escher/EscherStm", "Escher/EscherDelayStm"):
        buf = streams.get(sname)
        if buf is None:
            out.write(f"STREAM {sname} absent\n")
            continue
        out.write(f"STREAM {sname} len={len(buf)}\n")
        d.walk(buf, 0, len(buf), 0, True)
    out.write("\n")
    return d.stats


if __name__ == "__main__":
    for f in sys.argv[1:]:
        dump_file(f, sys.stdout)

"""Round-2 analysis of Publisher Escher streams (stdlib only).

Usage:
  python -I analyse_r2.py <mode> <observe_dir> <file.pub> [...]
modes:
  records  record-type histogram per saver, FSP shape types, undefined types, depth/size stats
  props    every property ID per table, fBid/fComplex, ODRAW-defined?, complex-size checks,
           IMsoArray checks, same ID in more than one table of one shape, per-shape label
  blips    FBSE fields, BLIP header at foDelay, metafile header, data vs input-file hashes
  groups   group FSPGR / anchors / child anchors at every level
  sizes    per-file maxima (record count, depth, largest record, BLIP, FBSEs, property table)

ODRAW reference data: ref/odraw23/opids.tsv (opid, fBid, fComplex, section, name) and the
"SHOULD be specified in this table" lists of [MS-ODRAW] 2.2.9 (FOPT) / 2.2.11 (Tertiary)
saved in ref/odraw22/*.txt. Shape labels: LABEL lines in logs/gen_r2*.log.
"""
import collections
import glob
import hashlib
import os
import re
import struct
import sys
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cfb  # noqa: E402
from md4 import md4  # noqa: E402

# Record types named in the [MS-ODRAW] 2.2 table of contents (section pages fetched in ref/).
ODRAW_TYPES = {
    0xF000: "DggContainer", 0xF001: "BStoreContainer", 0xF002: "DgContainer",
    0xF003: "SpgrContainer", 0xF004: "SpContainer", 0xF005: "SolverContainer",
    0xF006: "FDGGBlock", 0xF007: "FBSE", 0xF008: "FDG", 0xF009: "FSPGR", 0xF00A: "FSP",
    0xF00B: "FOPT", 0xF00D: "ClientTextbox", 0xF00F: "ChildAnchor", 0xF010: "ClientAnchor",
    0xF011: "ClientData", 0xF012: "FConnectorRule", 0xF014: "FArcRule", 0xF017: "FCalloutRule",
    0xF01A: "BlipEMF", 0xF01B: "BlipWMF", 0xF01C: "BlipPICT", 0xF01D: "BlipJPEG",
    0xF01E: "BlipPNG", 0xF01F: "BlipDIB", 0xF029: "BlipTIFF", 0xF02A: "BlipJPEG",
    0xF118: "FRITContainer", 0xF119: "FDGSL", 0xF11A: "ColorMRUContainer", 0xF11D: "FPSPL",
    0xF11E: "SplitMenuColorContainer", 0xF121: "SecondaryFOPT", 0xF122: "TertiaryFOPT",
}
CONTAINERS = {0xF000, 0xF001, 0xF002, 0xF003, 0xF004, 0xF005}
OPT_TYPES = {0xF00B: "FOPT", 0xF121: "SecFOPT", 0xF122: "TerFOPT"}


def ref_dir(obs):
    return os.path.join(obs, "ref")


def load_opids(obs):
    d = {}
    for line in open(os.path.join(ref_dir(obs), "odraw23", "opids.tsv"), encoding="utf-8"):
        f = line.rstrip("\n").split("\t")
        if f[0].startswith("0x"):
            d[int(f[0], 16)] = (f[1], f[2], f[3], f[4])
    return d


def load_table_lists(obs, opids):
    byname = {v[3]: k for k, v in opids.items()}
    res = {}
    for key, fn in (("FOPT", "10dc2fe1-9e69-48dc-a1d1-2921dfb9c28e.txt"),
                    ("TerFOPT", "a687e90c-1748-4f57-8758-be31cfb36185.txt")):
        t = open(os.path.join(ref_dir(obs), "odraw22", fn), encoding="utf-8").read()
        t = t.split(" 0 1 2 3 4 5")[0]
        names = re.findall(r"[A-Za-z]+:([A-Za-z0-9\- ]+?)(?= [A-Za-z]+:| *$)", t)
        res[key] = {byname[n.strip()] for n in names if n.strip() in byname}
    return res


def parse(buf, start, end, depth, out, top=False):
    """Append nodes (dict) to out; returns nothing. Top level skips the drawing-index u32."""
    off = start
    while off + 8 <= end:
        vi, typ, ln = struct.unpack_from("<HHI", buf, off)
        if not (0xF000 <= typ <= 0xFFFF):
            if top:
                out.append(dict(kind="u32", off=off, val=struct.unpack_from("<I", buf, off)[0], depth=depth))
                off += 4
                continue
            out.append(dict(kind="bad", off=off, depth=depth))
            return
        n = dict(kind="rec", off=off, ver=vi & 15, inst=vi >> 4, typ=typ, len=ln, depth=depth,
                 children=[])
        out.append(n)
        if typ in CONTAINERS:
            parse(buf, off + 8, off + 8 + ln, depth + 1, n["children"])
        off += 8 + ln


def walk(nodes):
    for n in nodes:
        yield n
        if n.get("children"):
            yield from walk(n["children"])


def opt_props(buf, n):
    """List of (id, fBid, fComplex, value, complexbytes) for an FOPT-like node; plus leftover."""
    cnt = n["inst"]
    b0 = n["off"] + 8
    props = []
    for i in range(cnt):
        opid, val = struct.unpack_from("<Hi", buf, b0 + 6 * i)
        props.append([opid & 0x3FFF, (opid >> 14) & 1, opid >> 15, val, None])
    cpos = b0 + 6 * cnt
    for p in props:
        if p[2]:
            size = p[3] & 0xFFFFFFFF
            p[4] = buf[cpos:cpos + size]
            cpos += size
    leftover = (b0 + n["len"]) - cpos
    return props, leftover


def load_labels(obs):
    lab = {}
    for lf in glob.glob(os.path.join(obs, "logs", "gen_r2*.log")):
        for line in open(lf, encoding="utf-8", errors="replace"):
            f = line.rstrip("\r\n").split("\t")
            if f[0] == "LABEL":
                lab[(f[1], int(f[3]))] = f[2]
    return lab


def shapes(buf, nodes):
    """Yield (spcontainer node, dict of child records by type, list of children)."""
    for n in walk(nodes):
        if n["kind"] == "rec" and n["typ"] == 0xF004:
            kids = [c for c in n["children"] if c["kind"] == "rec"]
            yield n, kids


def client_pairs(buf, c):
    body = buf[c["off"] + 8:c["off"] + 8 + c["len"]]
    return {struct.unpack_from("<H", body, 4 + 6 * i)[0]: struct.unpack_from("<i", body, 6 + 6 * i)[0]
            for i in range((len(body) - 4) // 6)}


def load(path):
    st = cfb.read_cfb(path)
    stm = st.get("Escher/EscherStm") or b""
    dly = st.get("Escher/EscherDelayStm") or b""
    nodes, dnodes = [], []
    parse(stm, 0, len(stm), 0, nodes, top=True)
    parse(dly, 0, len(dly), 0, dnodes, top=False)
    return stm, dly, nodes, dnodes


def saver(path):
    b = os.path.basename(path)
    return b.split("_")[0]


def mode_records(obs, files):
    hist = collections.defaultdict(collections.Counter)
    shp = collections.defaultdict(collections.Counter)
    where = collections.defaultdict(set)
    for f in files:
        stm, dly, nodes, dnodes = load(f)
        s = saver(f)
        for strm, ns in (("Stm", nodes), ("Delay", dnodes)):
            for n in walk(ns):
                if n["kind"] != "rec":
                    continue
                hist[s][(strm, n["typ"])] += 1
                where[(strm, n["typ"])].add(os.path.basename(f))
                if n["typ"] == 0xF00A:
                    shp[s][n["inst"]] += 1
    for s in sorted(hist):
        print(f"== record types, saver prefix {s}")
        for (strm, t), c in sorted(hist[s].items()):
            nm = ODRAW_TYPES.get(t, "NOT IN [MS-ODRAW] 2.2")
            print(f"  {strm:5s} 0x{t:04X} {nm:24s} {c}")
    print("\n== OfficeArtFSP shape types (recInstance) per saver")
    for s in sorted(shp):
        print(f"  {s}: " + ", ".join(f"{k}x{v}" for k, v in sorted(shp[s].items())))
    print("\n== files containing each rarer record type (<= 6 files)")
    for k, v in sorted(where.items()):
        if len(v) <= 6:
            print(f"  {k[0]} 0x{k[1]:04X}: {sorted(v)}")


def mode_props(obs, files):
    opids = load_opids(obs)
    lists = load_table_lists(obs, opids)
    labels = load_labels(obs)
    seen = collections.defaultdict(lambda: dict(count=0, fbid=set(), fcx=set(), files=set(), vals=set()))
    dup_report, complex_report, leftovers = [], [], []
    for f in files:
        stm, dly, nodes, dnodes = load(f)
        fn = os.path.basename(f)
        # options in Dgg (drawing defaults) and in shapes
        owners = []
        for n in walk(nodes):
            if n["kind"] == "rec" and n["typ"] == 0xF000:
                owners.append(("Dgg", n, [c for c in n["children"] if c["kind"] == "rec"]))
        for n, kids in shapes(stm, nodes):
            owners.append(("Sp", n, kids))
        for okind, n, kids in owners:
            label = None
            for c in kids:
                if c["typ"] == 0xF011:
                    pr = client_pairs(stm, c)
                    if 0x6801 in pr:
                        label = labels.get((fn, pr[0x6801]))
            per_table = {}
            for c in kids:
                if c["typ"] in OPT_TYPES:
                    tname = OPT_TYPES[c["typ"]]
                    props, left = opt_props(stm, c)
                    if left:
                        leftovers.append((fn, tname, c["off"], left))
                    per_table[tname] = props
                    for pid, fb, fc, val, cx in props:
                        key = (okind, tname, pid)
                        e = seen[key]
                        e["count"] += 1
                        e["fbid"].add(fb)
                        e["fcx"].add(fc)
                        e["files"].add(fn)
                        if len(e["vals"]) < 4:
                            e["vals"].add(val & 0xFFFFFFFF)
                        if fc and cx is not None:
                            info = f"size={len(cx)} op={val & 0xFFFFFFFF}"
                            if len(cx) >= 6:
                                ne, na, cb = struct.unpack_from("<HHH", cx, 0)
                                eb = 4 if cb == 0xFFF0 else cb
                                if 6 + ne * eb == len(cx):
                                    info += f" IMsoArray(nElems={ne},alloc={na},cbElem=0x{cb:X}) exact"
                                elif ne * eb == len(cx):
                                    info += f" IMsoArray-like but WITHOUT 6-byte header? n={ne} cb={cb}"
                                else:
                                    info += f" not IMsoArray(6+{ne}*{eb}={6 + ne * eb})"
                            complex_report.append((fn, label, okind, tname, pid, info, cx[:24].hex()))
            ids_by_table = {t: {p[0] for p in ps} for t, ps in per_table.items()}
            tl = list(ids_by_table)
            for i in range(len(tl)):
                for j in range(i + 1, len(tl)):
                    both = ids_by_table[tl[i]] & ids_by_table[tl[j]]
                    for pid in sorted(both):
                        vi = [p[3] for p in per_table[tl[i]] if p[0] == pid][0]
                        vj = [p[3] for p in per_table[tl[j]] if p[0] == pid][0]
                        dup_report.append((fn, label, okind, pid, tl[i], vi & 0xFFFFFFFF, tl[j], vj & 0xFFFFFFFF))
    print("== Property IDs seen. Columns: owner table id fBid fComplex count files ODRAW(section name, spec fBid/fComplex) in-ODRAW-list-for-this-table sample-values")
    for (okind, tname, pid), e in sorted(seen.items(), key=lambda kv: (kv[0][1], kv[0][2], kv[0][0])):
        od = opids.get(pid)
        if od:
            odtxt = f"{od[2]} {od[3]} (fBid {od[0]}, fComplex {od[1]})"
        else:
            odtxt = "NOT DEFINED IN [MS-ODRAW] 2.3"
        inlist = ""
        if tname in lists:
            inlist = "listed" if pid in lists[tname] else "not-listed"
        vals = ",".join(f"0x{v:X}" for v in sorted(e["vals"]))
        print(f"  {okind:3s} {tname:7s} 0x{pid:04X} fBid={sorted(e['fbid'])} fCx={sorted(e['fcx'])} n={e['count']} files={len(e['files'])} | {odtxt} | {inlist} | {vals}")
    print("\n== Complex property data")
    for r in complex_report:
        print("  " + " | ".join(str(x) for x in r))
    print("\n== Same property ID in more than one table of one owner")
    for r in dup_report:
        print(f"  {r[0]} label={r[1]} {r[2]} id=0x{r[3]:04X} {r[4]}=0x{r[5]:X} {r[6]}=0x{r[7]:X}")
    if not dup_report:
        print("  none")
    print("\n== Tables whose complex data does not end exactly at recLen:", leftovers if leftovers else "none")


def blip_info(dly, off):
    if off + 8 > len(dly):
        return None
    vi, typ, ln = struct.unpack_from("<HHI", dly, off)
    ver, inst = vi & 15, vi >> 4
    body = dly[off + 8:off + 8 + ln]
    meta = typ in (0xF01A, 0xF01B, 0xF01C)
    one = {0xF01A: 0x3D4, 0xF01B: 0x216, 0xF01C: 0x542, 0xF01D: (0x46A, 0x6E2), 0xF01E: 0x6E0,
           0xF01F: 0x7A8, 0xF029: 0x6E4, 0xF02A: (0x46A, 0x6E2)}.get(typ)
    ones = one if isinstance(one, tuple) else (one,)
    nuid = 1 if inst in ones else (2 if inst - 1 in ones else None)
    r = dict(off=off, typ=typ, ver=ver, inst=inst, len=ln, nuid=nuid, total=8 + ln)
    p = 16 * (nuid or 1)
    r["uid1"] = body[:16].hex()
    if meta:
        cbSize, l, t, rr, b, px, py, cbSave, comp, filt = struct.unpack_from("<IiiiiiiIBB", body, p)
        r.update(cbSize=cbSize, rcBounds=(l, t, rr, b), ptSize=(px, py), cbSave=cbSave,
                 compression=comp, filter=filt)
        data = body[p + 34:]
        r["datalen"] = len(data)
        r["recLen_rule"] = ln == len(data) + (50 if nuid == 1 else 66)
        if comp == 0:
            try:
                raw = zlib.decompress(data)
                r["decompressed"] = len(raw)
                r["data_for_hash"] = raw
            except Exception as ex:  # noqa: BLE001
                r["decompress_error"] = str(ex)
        else:
            r["data_for_hash"] = data
    else:
        r["tag"] = body[p]
        data = body[p + 1:]
        r["datalen"] = len(data)
        r["recLen_rule"] = ln == len(data) + (17 if nuid == 1 else 33)
        r["data_for_hash"] = data
        r["magic"] = data[:8].hex()
    r["md4_uid1_matches_data"] = md4(r["data_for_hash"]) == r["uid1"]
    return r


def mode_blips(obs, files):
    inputs = {}
    for d in ("inputs", "inputs2"):
        for p in glob.glob(os.path.join(obs, "files", d, "*")):
            data = open(p, "rb").read()
            inputs[hashlib.sha256(data).hexdigest()] = os.path.basename(p) + " (whole file)"
            if data[:2] == b"BM":
                inputs[hashlib.sha256(data[14:]).hexdigest()] = os.path.basename(p) + " (minus 14-byte BMP file header)"
            if data[:4] == bytes.fromhex("D7CDC69A"):
                inputs[hashlib.sha256(data[22:]).hexdigest()] = os.path.basename(p) + " (minus 22-byte placeable header)"
    for f in files:
        stm, dly, nodes, dnodes = load(f)
        fn = os.path.basename(f)
        fbses = [n for n in walk(nodes) if n["kind"] == "rec" and n["typ"] == 0xF007]
        bstore = [n for n in walk(nodes) if n["kind"] == "rec" and n["typ"] == 0xF001]
        if not fbses and not dnodes:
            continue
        print(f"FILE {fn} EscherDelayStm={len(dly)} bytes, BLIP records={len(dnodes)}, FBSE={len(fbses)}"
              + (f", BStore recInstance={bstore[0]['inst']}" if bstore else ""))
        used = set()
        for i, n in enumerate(fbses):
            b = stm[n["off"] + 8:n["off"] + 8 + n["len"]]
            btW, btM = b[0], b[1]
            uid = b[2:18].hex()
            tag, size, cref, fo = struct.unpack_from("<HIII", b, 18)
            unused1, cbName, unused2, unused3 = b[32], b[33], b[34], b[35]
            name = b[36:36 + cbName].decode("utf-16-le", "replace") if cbName else ""
            emb = len(b) - 36 - cbName
            print(f"  FBSE#{i + 1} ver={n['ver']} inst={n['inst']} recLen={n['len']} btWin32={btW} btMacOS={btM} "
                  f"rgbUid={uid} tag=0x{tag:X} size={size} cRef={cref} foDelay=0x{fo:X} unused1={unused1} "
                  f"cbName={cbName} unused2={unused2} unused3={unused3} name={name!r} embeddedBytes={emb}")
            bi = blip_info(dly, fo) if size else None
            if bi:
                used.add(fo)
                h = hashlib.sha256(bi.pop("data_for_hash", b"")).hexdigest()
                src = inputs.get(h, "no input file matches")
                print(f"    BLIP@{fo}: type=0x{bi['typ']:04X} ver={bi['ver']} inst=0x{bi['inst']:X} UIDs={bi['nuid']} "
                      f"recLen={bi['len']} total={bi['total']} FBSE.size==total:{size == bi['total']} "
                      f"recLen_rule_ok={bi['recLen_rule']} uid1==FBSE.rgbUid:{bi['uid1'] == uid} "
                      f"md4(uid1)==data:{bi['md4_uid1_matches_data']}")
                rest = {k: v for k, v in bi.items() if k not in ('off', 'typ', 'ver', 'inst', 'len', 'nuid', 'total', 'uid1', 'recLen_rule', 'md4_uid1_matches_data')}
                print(f"      {rest}")
                print(f"      data sha256={h[:16]}... -> {src}")
        for dn in dnodes:
            if dn["kind"] == "rec" and dn["off"] not in used:
                print(f"  DELAY record @{dn['off']} type=0x{dn['typ']:04X} len={dn['len']} NOT referenced by any FBSE foDelay")
            elif dn["kind"] != "rec":
                print(f"  DELAY stream: unparsable bytes at {dn['off']}")


def mode_groups(obs, files):
    labels = load_labels(obs)
    for f in files:
        stm, dly, nodes, dnodes = load(f)
        fn = os.path.basename(f)
        dg1 = None
        for n in nodes:
            if n["kind"] == "rec" and n["typ"] == 0xF002:
                fdg = n["children"][0]
                if fdg["inst"] == 1:
                    dg1 = n
        if dg1 is None:
            continue
        top = [c for c in dg1["children"] if c.get("typ") == 0xF003]
        if not top:
            continue
        found = []

        def rec_group(spgr, level, parent_fspgr):
            kids = [c for c in spgr["children"] if c["kind"] == "rec"]
            if not kids:
                return
            gsp = kids[0]
            info = {}
            for c in gsp["children"]:
                if c["kind"] != "rec":
                    continue
                body = stm[c["off"] + 8:c["off"] + 8 + c["len"]]
                if c["typ"] == 0xF009:
                    info["fspgr"] = struct.unpack_from("<iiii", body, 0)
                elif c["typ"] == 0xF00F:
                    info["child"] = struct.unpack_from("<iiii", body, 0)
                elif c["typ"] == 0xF010:
                    pr = client_pairs(stm, c)
                    info["anchor"] = tuple(pr.get(k) for k in (0x2001, 0x2002, 0x2003, 0x2004))
                elif c["typ"] == 0xF011:
                    pr = client_pairs(stm, c)
                    info["seq"] = pr.get(0x6801)
            if level > 0:
                lab = labels.get((fn, info.get("seq")), "")
                line = f"  level {level} group seq={info.get('seq')} {lab} FSPGR={info.get('fspgr')}"
                if "anchor" in info:
                    a, g = info["anchor"], info["fspgr"]
                    line += f" ClientAnchor={a} FSPGR-anchor offset=({g[0] - a[0]},{g[1] - a[1]}) size-equal={(g[2] - g[0], g[3] - g[1]) == (a[2] - a[0], a[3] - a[1])}"
                if "child" in info:
                    line += f" ChildAnchor(in parent FSPGR)={info['child']} parentFSPGR={parent_fspgr} equals-own-FSPGR={info['child'] == info.get('fspgr')}"
                found.append(line)
            for c in kids[1:]:
                if c["typ"] == 0xF003:
                    rec_group(c, level + 1, info.get("fspgr"))
                elif c["typ"] == 0xF004 and level > 0:
                    for cc in c["children"]:
                        if cc.get("typ") == 0xF00F:
                            body = stm[cc["off"] + 8:cc["off"] + 24]
                            found.append(f"    level {level} leaf ChildAnchor={struct.unpack_from('<iiii', body, 0)} within FSPGR={info.get('fspgr')}")
        rec_group(top[0], 0, None)
        if found:
            print("FILE", fn)
            for line in found:
                print(line)


def mode_sizes(obs, files):
    for f in files:
        stm, dly, nodes, dnodes = load(f)
        fn = os.path.basename(f)
        recs = [n for n in walk(nodes) if n["kind"] == "rec"]
        if not recs:
            continue
        depth = max(n["depth"] for n in recs) + 1  # levels counted from 1 = top-level record
        big = max(recs, key=lambda n: n["len"])
        bigatom = max((n for n in recs if n["typ"] not in CONTAINERS), key=lambda n: n["len"])
        fb = sum(1 for n in recs if n["typ"] == 0xF007)
        opts = [n for n in recs if n["typ"] in OPT_TYPES]
        maxopt = max(opts, key=lambda n: n["inst"]) if opts else None
        maxcx = 0
        for n in opts:
            props, _ = opt_props(stm, n)
            maxcx = max(maxcx, sum(len(p[4]) for p in props if p[4] is not None))
        bl = max((n for n in walk(dnodes) if n["kind"] == "rec"), key=lambda n: n["len"], default=None)
        sp = sum(1 for n in recs if n["typ"] == 0xF004)
        print(f"{fn}: EscherStm={len(stm)} EscherDelayStm={len(dly)} records={len(recs)} SpContainers={sp} "
              f"maxDepth={depth} largestRecord=0x{big['typ']:04X} len={big['len']} largestAtom=0x{bigatom['typ']:04X} len={bigatom['len']} "
              f"FBSEs={fb} largestPropTable={OPT_TYPES[maxopt['typ']] if maxopt else '-'} n={maxopt['inst'] if maxopt else 0} "
              f"maxComplexBytesInOneTable={maxcx} largestBLIP={('0x%04X len=%d' % (bl['typ'], bl['len'])) if bl else '-'}")


if __name__ == "__main__":
    mode, obs, files = sys.argv[1], sys.argv[2], sys.argv[3:]
    {"records": mode_records, "props": mode_props, "blips": mode_blips,
     "groups": mode_groups, "sizes": mode_sizes}[mode](obs, files)

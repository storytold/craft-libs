"""Minimal Compound File Binary reader written from [MS-CFB] (stdlib only).

read_cfb(path) -> dict mapping '/'-joined stream paths to bytes.
Follows [MS-CFB] 2.2 (header), 2.3 (FAT), 2.4 (mini FAT), 2.5 (DIFAT), 2.6 (directory).
"""
import struct

ENDOFCHAIN = 0xFFFFFFFE
FREESECT = 0xFFFFFFFF
NOSTREAM = 0xFFFFFFFF


def read_cfb(path, segments=None):
    """segments: optional dict; filled with stream path -> list of (file_offset, length)
    giving where each piece of the stream lives in the file (for in-place patching)."""
    data = open(path, "rb").read()
    if data[:8] != bytes.fromhex("D0CF11E0A1B11AE1"):
        raise ValueError("not a compound file")
    (minor, major, bom, sshift, mshift) = struct.unpack_from("<HHHHH", data, 0x18)
    (ndir, nfat, dir_start, _txn, cutoff, minifat_start, nminifat,
     difat_start, ndifat) = struct.unpack_from("<IIIIIIIII", data, 0x28)
    ssz = 1 << sshift
    msz = 1 << mshift

    def sector(n):
        off = (n + 1) * ssz
        return data[off:off + ssz]

    difat = list(struct.unpack_from("<109I", data, 0x4C))
    s = difat_start
    for _ in range(ndifat):
        if s in (ENDOFCHAIN, FREESECT):
            break
        vals = struct.unpack("<%dI" % (ssz // 4), sector(s))
        difat.extend(vals[:-1])
        s = vals[-1]
    fat = []
    for fs in difat[:nfat]:
        fat.extend(struct.unpack("<%dI" % (ssz // 4), sector(fs)))

    def chain(start, table, limit):
        out, n, seen = [], start, set()
        while n not in (ENDOFCHAIN, FREESECT) and n < limit:
            if n in seen:
                raise ValueError("FAT loop")
            seen.add(n)
            out.append(n)
            n = table[n]
        return out

    dirbytes = b"".join(sector(n) for n in chain(dir_start, fat, len(fat)))
    entries = []
    for i in range(len(dirbytes) // 128):
        e = dirbytes[i * 128:(i + 1) * 128]
        nlen = struct.unpack_from("<H", e, 64)[0]
        name = e[:max(nlen - 2, 0)].decode("utf-16-le", "replace")
        typ = e[66]
        left, right, child = struct.unpack_from("<III", e, 68)
        start = struct.unpack_from("<I", e, 116)[0]
        size = struct.unpack_from("<Q", e, 120)[0]
        if major == 3:
            size &= 0xFFFFFFFF
        entries.append(dict(name=name, type=typ, left=left, right=right,
                            child=child, start=start, size=size))
    root = entries[0]
    ministream = b"".join(sector(n) for n in chain(root["start"], fat, len(fat)))
    minifat = []
    for n in chain(minifat_start, fat, len(fat)):
        minifat.extend(struct.unpack("<%dI" % (ssz // 4), sector(n)))

    root_chain = chain(root["start"], fat, len(fat))

    def stream_bytes(e, segs=None):
        if e["size"] < cutoff:
            ms = chain(e["start"], minifat, len(minifat))
            parts = [ministream[m * msz:(m + 1) * msz] for m in ms]
            if segs is not None:
                for m in ms:
                    big = root_chain[(m * msz) // ssz]
                    segs.append(((big + 1) * ssz + (m * msz) % ssz, msz))
        else:
            ns = chain(e["start"], fat, len(fat))
            parts = [sector(n) for n in ns]
            if segs is not None:
                segs.extend(((n + 1) * ssz, ssz) for n in ns)
        return b"".join(parts)[:e["size"]]

    out = {}

    def walk(idx, prefix, depth=0):
        if idx == NOSTREAM or idx >= len(entries) or depth > 64:
            return
        e = entries[idx]
        walk(e["left"], prefix, depth + 1)
        walk(e["right"], prefix, depth + 1)
        p = prefix + e["name"]
        if e["type"] == 2:
            segs = [] if segments is not None else None
            out[p] = stream_bytes(e, segs)
            if segments is not None:
                segments[p] = segs
        elif e["type"] == 1:
            out[p + "/"] = None
            walk(e["child"], p + "/", depth + 1)

    walk(root["child"], "")
    return out

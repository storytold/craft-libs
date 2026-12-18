#!/usr/bin/env python3
"""Derive Tiny-combining.ttf from fonts-build's Tiny-glyf.ttf (standard library only).

usage: make-tiny-combining.py SOURCE.ttf OUTPUT.ttf
"""
import struct
import sys


def read_tables(data):
    count = struct.unpack(">H", data[4:6])[0]
    tables = []
    for i in range(count):
        tag, _, offset, length = struct.unpack(">4sIII", data[12 + 16 * i : 28 + 16 * i])
        tables.append((offset, tag, data[offset : offset + length]))
    # Keep the source's physical table order.
    return {tag: body for _, tag, body in sorted(tables)}, [tag for _, tag, _ in sorted(tables)]


def checksum(body):
    body += b"\0" * (-len(body) % 4)
    return sum(struct.unpack(">%dI" % (len(body) // 4), body)) & 0xFFFFFFFF


def format4_cmap(mapping):
    # Runs of consecutive characters with one idDelta share a segment; 0xFFFF ends the table.
    segments = []
    for c in sorted(mapping):
        delta = (mapping[c] - c) & 0xFFFF
        if segments and segments[-1][1] == c - 1 and segments[-1][2] == delta:
            segments[-1] = (segments[-1][0], c, delta)
        else:
            segments.append((c, c, delta))
    segments.append((0xFFFF, 0xFFFF, 1))
    n = len(segments)
    search_range = 2 * (1 << (n.bit_length() - 1))
    body = struct.pack(">HHH", 2 * n, search_range, (n.bit_length() - 1) * 1)
    body += struct.pack(">H", 2 * n - search_range)
    body += b"".join(struct.pack(">H", end) for _, end, _ in segments) + b"\0\0"
    body += b"".join(struct.pack(">H", start) for start, _, _ in segments)
    body += b"".join(struct.pack(">H", delta) for _, _, delta in segments)
    body += b"\0\0" * n
    return struct.pack(">HHH", 4, 6 + len(body), 0) + body


def main(source, output):
    data = open(source, "rb").read()
    tables, order = read_tables(data)

    # cmap: the source's code points plus a, o and U+0303, which reuse glyphs 2, 9 and 3.
    mapping = {0x20: 1, 0x41: 2, 0x3001: 3, 0x300C: 4, 0x3042: 5, 0x4E00: 6, 0x4E01: 7, 0x4E03: 8, 0xFF01: 9}
    mapping.update({0x61: 2, 0x6F: 9, 0x303: 3})
    subtable = format4_cmap(mapping)
    header = struct.pack(">HH", 0, 2) + struct.pack(">HHI", 0, 3, 20) + struct.pack(">HHI", 3, 1, 20)
    tables[b"cmap"] = header + subtable

    # hmtx/hhea: glyph 3 (U+0303) gets advance 0; glyphs 0 to 4 get a full metric record.
    lsb = 100
    advances = [1000, 1000, 1000, 0, 1000]
    num_glyphs = struct.unpack(">H", tables[b"maxp"][4:6])[0]
    hmtx = b"".join(struct.pack(">Hh", a, lsb) for a in advances)
    hmtx += struct.pack(">h", lsb) * (num_glyphs - len(advances))
    tables[b"hmtx"] = hmtx
    hhea = bytearray(tables[b"hhea"])
    hhea[34:36] = struct.pack(">H", len(advances))
    tables[b"hhea"] = bytes(hhea)

    # GDEF: glyph class definition, format 1 from glyph 2: base (2), mark (3), base (9).
    classes = [1, 3, 0, 0, 0, 0, 0, 1]
    tables[b"GDEF"] = (
        struct.pack(">HHHHHH", 1, 0, 12, 0, 0, 0)
        + struct.pack(">HHH", 1, 2, len(classes))
        + struct.pack(">%dH" % len(classes), *classes)
    )
    order.insert(order.index(b"GSUB"), b"GDEF")

    # head.checkSumAdjustment is zero while the checksums are taken.
    tables[b"head"] = tables[b"head"][:8] + b"\0\0\0\0" + tables[b"head"][12:]

    # Directory is sorted by tag; table data keeps the physical order.
    tags = sorted(tables)
    offset = 12 + 16 * len(tags)
    placed = {}
    for tag in order:
        placed[tag] = offset
        offset += (len(tables[tag]) + 3) & ~3
    search_range = 16 * (1 << (len(tags).bit_length() - 1))
    out = struct.pack(">IHHHH", 0x00010000, len(tags), search_range, len(tags).bit_length() - 1, 16 * len(tags) - search_range)
    for tag in tags:
        out += struct.pack(">4sIII", tag, checksum(tables[tag]), placed[tag], len(tables[tag]))
    body = b""
    for tag in order:
        body += tables[tag] + b"\0" * (-len(tables[tag]) % 4)
    font = bytearray(out + body)
    # head.checkSumAdjustment
    head = placed[b"head"]
    font[head + 8 : head + 12] = b"\0\0\0\0"
    font[head + 8 : head + 12] = struct.pack(">I", (0xB1B0AFBA - checksum(bytes(font))) & 0xFFFFFFFF)
    open(output, "wb").write(font)


main(sys.argv[1], sys.argv[2])

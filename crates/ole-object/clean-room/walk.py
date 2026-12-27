#!/usr/bin/env python3
"""Walk the packager's data in one `\\1Ole10Native` stream and print where each field ends.

Run as `python3 -I walk.py oleObject1.bin`. Prints lengths, numbers and yes/no answers only, never a
name, a path or the file, so the output of a private sample can be kept. Python standard library only.
"""
import struct
import sys


def native_stream(b):
    """The stream's bytes, by the header, FAT, directory and mini stream of [MS-CFB] (small files)."""
    u32 = lambda o: struct.unpack_from("<I", b, o)[0]
    size = 1 << struct.unpack_from("<H", b, 30)[0]
    sector = lambda i: b[(i + 1) * size:(i + 2) * size]
    words = lambda d: struct.unpack("<%dI" % (len(d) // 4), d)
    fat = [n for i in range(109) if u32(76 + 4 * i) < 0xFFFFFFFA for n in words(sector(u32(76 + 4 * i)))]

    def chain(at, table, read):
        out, seen = b"", set()
        while at < 0xFFFFFFFA:
            assert at not in seen, "a chain of sectors runs in a circle"
            seen.add(at)
            out, at = out + read(at), table[at]
        return out

    directory = chain(u32(48), fat, sector)
    entries = {}
    for at in range(0, len(directory), 128):
        e = directory[at:at + 128]
        name = e[:max(struct.unpack_from("<H", e, 64)[0] - 2, 0)].decode("utf-16-le")
        entries[name] = struct.unpack_from("<IQ", e, 116)
    start, length = entries["\x01Ole10Native"]
    if length >= 4096:
        return chain(start, fat, sector)[:length]
    mini = chain(entries["Root Entry"][0], fat, sector)
    return chain(start, words(chain(u32(60), fat, sector)), lambda i: mini[i * 64:i * 64 + 64])[:length]


def walk(s):
    at = 0

    def number(fmt, name):
        nonlocal at
        value = struct.unpack_from(fmt, s, at)[0]
        print(f"{at:6} {name}: {value}")
        at += struct.calcsize(fmt)
        return value

    def terminated(name):
        nonlocal at
        end = s.index(0, at)
        text, start, at = s[at:end], at, end + 1
        print(f"{start:6} {name}: {len(text)} bytes, then a NUL")
        return text

    def counted(name, unit):
        nonlocal at
        n = number("<I", name + ", count")
        data = s[at:at + n * unit]
        assert len(data) == n * unit, "runs past the end"
        print(f"{at:6} {name}: {len(data)} bytes")
        at += len(data)
        return data

    size = number("<I", "size")
    print(f"       the size is the rest of the stream: {size == len(s) - 4}")
    number("<H", "first marker")
    label, source = terminated("label"), terminated("source path")
    print(f"       the source path ends with the label: {source.endswith(label)}")
    number("<H", "reserved")
    number("<H", "second marker")
    temporary = counted("temporary path", 1)
    print(f"       its count includes a final NUL: {temporary[-1:] == bytes(1)}")
    counted("file", 1)
    if at < len(s):
        for name, first in (("temporary path", temporary[:-1]), ("label", label), ("source path", source)):
            text = counted(name + " in UTF-16", 2).decode("utf-16-le")
            print(f"       the same text as the first {name}: {text == first.decode('cp1252')}")
    print(f"{at:6} end; bytes left over: {len(s) - at}")


with open(sys.argv[1], "rb") as f:
    walk(native_stream(f.read()))

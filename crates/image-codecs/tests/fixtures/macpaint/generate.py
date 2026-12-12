"""Original MacPaint test pages; MIT OR Apache-2.0. Python standard library only.

Layout: Apple Technical Note PT24, 1988-10-01; PackBits: Apple TN1023.
The expected bitmap is created before compression, without invoking a decoder.
"""
import hashlib
import binascii
import json
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent
WIDTH, HEIGHT = 576, 720


def bitmap():
    result = bytearray()
    for y in range(HEIGHT):
        for column in range(WIDTH // 8):
            # Asymmetric rows, both solid colors, single bits, stripes and all byte values.
            if y % 8 == 0:
                value = 0
            elif y % 8 == 1:
                value = 255
            elif y % 8 == 2:
                value = 128 >> (column % 8)
            elif y % 8 == 3:
                value = 0xAA if column < 36 else 0x55
            else:
                value = (column * 37 + y * 19) % 256
            result.append(value)
    return bytes(result)


def pack(row):
    result = bytearray([128])  # UnPackBits must ignore no-op controls.
    at = 0
    while at < len(row):
        end = at + 1
        while end < len(row) and row[end] == row[at]:
            end += 1
        if end - at >= 2:
            result.extend([257 - (end - at), row[at]])
            at = end
        else:
            start = at
            at += 1
            while at < len(row) and not (at + 1 < len(row) and row[at] == row[at + 1]):
                at += 1
            result.append(at - start - 1)
            result.extend(row[start:at])
    return bytes(result)


def demo_bitmap():
    """Original geometric lighthouse/coast drawing; no fonts or external artwork."""
    pixels = bytearray(WIDTH * HEIGHT)

    def dot(x, y, value=1):
        if 0 <= x < WIDTH and 0 <= y < HEIGHT:
            pixels[y * WIDTH + x] = value

    def line(x0, y0, x1, y1, thickness=1):
        steps = max(abs(x1 - x0), abs(y1 - y0), 1)
        for i in range(steps + 1):
            x = x0 + (x1 - x0) * i // steps
            y = y0 + (y1 - y0) * i // steps
            for dy in range(thickness):
                for dx in range(thickness):
                    dot(x + dx, y + dy)

    def rectangle(x0, y0, x1, y1, filled=False):
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                if filled or x in (x0, x1) or y in (y0, y1):
                    dot(x, y)

    rectangle(18, 18, 557, 701)
    rectangle(23, 23, 552, 696)
    for y in range(70, 177):
        for x in range(383, 490):
            distance = (x - 436) ** 2 + (y - 123) ** 2
            if distance <= 52 ** 2 and (distance >= 47 ** 2 or (x + y) % 7 == 0):
                dot(x, y)
    for x, y in [(78, 80), (170, 126), (272, 62), (360, 199), (91, 249), (493, 242)]:
        line(x - 6, y, x + 6, y)
        line(x, y - 6, x, y + 6)
    # Lighthouse, with broad alternating bands and a glazed lantern.
    line(235, 492, 263, 246, 3)
    line(339, 492, 311, 246, 3)
    for y in range(266, 485):
        left = 263 - (y - 246) * 28 // 246
        right = 311 + (y - 246) * 28 // 246
        if (y // 30) % 2 == 0:
            rectangle(left, y, right, y, True)
    rectangle(253, 207, 321, 247)
    for x in (263, 277, 297, 311):
        line(x, 208, x, 246, 2)
    line(245, 207, 287, 175, 3)
    line(287, 175, 330, 207, 3)
    line(247, 247, 329, 247, 3)
    line(287, 175, 287, 157, 2)
    line(264, 220, 50, 162)
    line(264, 234, 50, 280)
    line(310, 220, 526, 191)
    line(310, 234, 526, 309)
    rectangle(276, 443, 301, 492, True)
    # Island and sea; irregular coastline and alternating wave arcs make orientation clear.
    coastline = [(52, 547), (119, 528), (156, 534), (209, 502), (241, 511),
                 (279, 493), (335, 510), (374, 505), (421, 530), (520, 556)]
    for first, second in zip(coastline, coastline[1:]):
        line(*first, *second, 3)
    for row in range(8):
        y = 566 + row * 13
        for x in range(39 + (row % 2) * 19, 532, 43):
            line(x, y, x + 10, y + 4)
            line(x + 10, y + 4, x + 28, y + 1)
    # Small boat at lower left, distinct from the lighthouse.
    line(81, 465, 81, 518, 2)
    line(83, 468, 115, 504, 2)
    line(115, 504, 83, 504, 2)
    line(55, 520, 126, 520, 2)
    line(55, 520, 69, 533, 2)
    line(69, 533, 111, 533, 2)
    line(111, 533, 126, 520, 2)
    return bytes(sum(pixels[(offset + bit)] << (7 - bit) for bit in range(8))
                 for offset in range(0, len(pixels), 8))


def encode(expected, mixed):
    header = bytearray(512)
    if mixed:
        header[:4] = struct.pack('>I', 2)
        header[4:308] = bytes((index * 29 + 7) % 256 for index in range(304))
    body = bytearray()
    for offset in range(0, len(expected), 72):
        row = expected[offset:offset + 72]
        body.extend(pack(row) if mixed else bytes([71]) + row)
    return bytes(header + body)


def macbinary(data, version):
    header = bytearray(128)
    name = b'Original page'
    header[1] = len(name)
    header[2:2 + len(name)] = name
    header[65:69] = b'PNTG'
    header[69:73] = b'TEST'
    secondary = b'Original secondary metadata' if version == 129 else b''
    resource = b'Original resource data' if version else b''
    comment = b'Original comment' if version == 129 else b''
    header[83:91] = struct.pack('>II', len(data), len(resource))
    header[99:101] = struct.pack('>H', len(comment))
    if version:
        header[120:124] = struct.pack('>HBB', len(secondary), version, 129)
        if version == 130:
            header[102:106] = b'mBIN'
        header[124:126] = struct.pack('>H', binascii.crc_hqx(header[:124], 0))
    result = bytearray(header)
    for section in (secondary, data, resource, comment):
        result.extend(section)
        result.extend(bytes(-len(section) % 128))
    return bytes(result)


def main():
    expected = bitmap()
    (ROOT / 'page.bitmap').write_bytes(expected)
    manifest = {'author': 'PhotoCraft historical import contribution (Codex-assisted)',
                'license': 'MIT OR Apache-2.0', 'generator': 'generate.py',
                'width': WIDTH, 'height': HEIGHT, 'expected': 'page.bitmap',
                'expected_sha256': hashlib.sha256(expected).hexdigest(), 'files': []}
    literal, mixed = encode(expected, False), encode(expected, True)
    demo = demo_bitmap()
    (ROOT / 'lighthouse.bitmap').write_bytes(demo)
    cases = [('literal.mac', literal, expected, 'page.bitmap'),
             ('mixed.pntg', mixed, expected, 'page.bitmap'),
             ('macbinary-i.bin', macbinary(mixed, 0), expected, 'page.bitmap'),
             ('macbinary-ii.bin', macbinary(mixed, 129), expected, 'page.bitmap'),
             ('macbinary-iii.bin', macbinary(mixed, 130), expected, 'page.bitmap'),
             ('lighthouse.mac', encode(demo, True), demo, 'lighthouse.bitmap')]
    for filename, data, oracle, expected_name in cases:
        (ROOT / filename).write_bytes(data)
        manifest['files'].append({'file': filename, 'sha256': hashlib.sha256(data).hexdigest(),
                                  'bytes': len(data), 'expected': expected_name,
                                  'expected_sha256': hashlib.sha256(oracle).hexdigest()})
    (ROOT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()

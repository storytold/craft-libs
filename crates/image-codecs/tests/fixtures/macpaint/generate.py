"""Original MacPaint test pages; MIT OR Apache-2.0. Python standard library only.

Layout: Apple Technical Note PT24, 1988-10-01; PackBits: Apple TN1023.
The expected bitmap is created before compression, without invoking a decoder.
"""
import hashlib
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


def main():
    expected = bitmap()
    (ROOT / 'page.bitmap').write_bytes(expected)
    manifest = {'author': 'PhotoCraft historical import contribution (Codex-assisted)',
                'license': 'MIT OR Apache-2.0', 'generator': 'generate.py',
                'width': WIDTH, 'height': HEIGHT, 'expected': 'page.bitmap',
                'expected_sha256': hashlib.sha256(expected).hexdigest(), 'files': []}
    for filename, mixed in [('literal.mac', False), ('mixed.pntg', True)]:
        header = bytearray(512)
        if mixed:
            header[:4] = struct.pack('>I', 2)
            header[4:308] = bytes((index * 29 + 7) % 256 for index in range(304))
        body = bytearray()
        for offset in range(0, len(expected), 72):
            row = expected[offset:offset + 72]
            body.extend(pack(row) if mixed else bytes([71]) + row)
        data = header + body
        (ROOT / filename).write_bytes(data)
        manifest['files'].append({'file': filename, 'sha256': hashlib.sha256(data).hexdigest(),
                                  'bytes': len(data), 'version': 2 if mixed else 0})
    (ROOT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()

"""Original synthetic ILBM swatches; MIT OR Apache-2.0, same as this repository.

Run with Python 3 (standard library only). No external artwork or decoder used.
Layout: EA ILBM specification, BMHD/CMAP/CAMG/BODY and ByteRun1 appendix.
"""
import hashlib
import json
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PALETTE = [(255, 127, 1), (1, 255, 129), (17, 33, 255), (255, 255, 255)]
PALETTE += [((i * 37 + 11) % 256, (i * 73 + 29) % 256, (i * 19 + 53) % 256)
            for i in range(4, 32)]


def chunk(tag, data):
    return tag + struct.pack('>I', len(data)) + data + bytes(len(data) % 2)


def pack(row):
    # Include a no-op and use both repeat and literal packets, never across rows.
    out = bytearray([128])
    i = 0
    while i < len(row):
        end = i + 1
        while end < min(i + 128, len(row)) and row[end] == row[i]:
            end += 1
        if end - i >= 2:
            out.extend((257 - (end - i), row[i]))
            i = end
        else:
            out.extend((0, row[i]))
            i += 1
    return bytes(out)


def make(width=65, height=2, compression=0, masking=0, mode=0x80, extra=False, demo=False):
    palette = PALETTE + ([(201, 3, 241)] * 32 if extra or not mode else [])
    header = struct.pack('>HHhhBBBBHBBhh', width, height, 0, 0, 6, masking,
                         compression, 0, 33, 1, 1, width, height)
    body = bytearray()
    expected = bytearray()
    for y in range(height):
        indices = [(min(x // 8, 31) + (32 if y >= height // 2 else 0)) if demo
                   else ((x if y == 0 else 63 - x) % 64) for x in range(width)]
        opaque = [(x + y) % 3 != 0 for x in range(width)]
        for plane in range(6 + (masking == 1)):
            # Deliberately set unused padding bits: none may become image pixels.
            row = bytearray([255] * (((width + 15) // 16) * 2))
            for x, idx in enumerate(indices):
                on = opaque[x] if plane == 6 else (idx >> plane) & 1
                if not on:
                    row[x // 8] &= ~(128 >> (x % 8))
            body.extend(pack(row) if compression else row)
        for x, idx in enumerate(indices):
            if mode:
                rgb = PALETTE[idx % 32]
                rgb = tuple(v // 2 for v in rgb) if idx >= 32 else rgb
            else:
                rgb = palette[idx]
            expected.extend(rgb)
            if masking:
                expected.append(255 if (opaque[x] if masking == 1 else idx != 33) else 0)
    data = b'ILBM' + chunk(b'BMHD', header)
    data += chunk(b'CMAP', bytes(v for color in palette for v in color))
    if mode:
        data += chunk(b'CAMG', struct.pack('>I', mode))
    data += chunk(b'BODY', body)
    return b'FORM' + struct.pack('>I', len(data)) + data, bytes(expected)


def main():
    cases = {
        'ehb-stored': {},
        'ehb-byterun1': {'compression': 1},
        'ehb-mask': {'compression': 1, 'masking': 1},
        'ehb-transparent': {'masking': 2},
        'ehb-extra-cmap': {'extra': True},
        'ordinary-control': {'mode': 0},
        'ehb-demo': {'width': 257, 'height': 128, 'compression': 1, 'demo': True},
    }
    manifest = {'generator': 'generate.py', 'author': 'PhotoCraft EHB contribution (Codex-assisted)',
                'license': 'MIT OR Apache-2.0', 'origin': 'Original generated swatches',
                'palette_rgb8': PALETTE, 'files': []}
    for name, options in cases.items():
        data, expected = make(**options)
        path = ROOT / (name + '.iff')
        path.write_bytes(data)
        # Raw expected pixels avoid a second image container and retain exact alpha.
        suffix = '.rgba' if options.get('masking') else '.rgb'
        (ROOT / (name + suffix)).write_bytes(expected)
        manifest['files'].append({'file': path.name, 'sha256': hashlib.sha256(data).hexdigest(),
                                  'width': options.get('width', 65), 'height': options.get('height', 2),
                                  'options': options, 'expected': name + suffix,
                                  'expected_sha256': hashlib.sha256(expected).hexdigest()})
    (ROOT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()

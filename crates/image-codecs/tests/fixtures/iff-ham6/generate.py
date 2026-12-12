"""Original HAM6 fixtures; MIT OR Apache-2.0, as the repository.

Python standard library only. Run `python -I generate.py`.
EA ILBM, January 1986 / October 1988: BMHD, CMAP, CAMG, BODY,
Appendix D ByteRun1, and Appendix F "How Amiga HAM mode works".
Expected pixels below are hand-tabulated, not decoded from the stored commands.
"""
import hashlib
import json
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SPEC = "https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap"
PALETTE = [
    (23, 67, 109), (241, 5, 137), (9, 199, 73), (123, 45, 211),
    (1, 2, 3), (254, 128, 65), (32, 96, 160), (7, 247, 119),
    (213, 87, 41), (53, 131, 229), (15, 201, 99), (177, 63, 145),
    (39, 153, 227), (101, 19, 253), (233, 171, 11), (251, 129, 3),
]
# The first three rows start with blue, red and green modifications respectively.
# Each ends in a color different from palette 0, exposing scanline-state leakage.
TAIL_CODES = [0x01, 0x1F, 0x20, 0x3F, 0x02, 0x10, 0x2F, 0x30,
              0x03, 0x17, 0x28, 0x39, 0x0F, 0x3F]
TAIL_RGB = [(241, 5, 137), (241, 5, 255), (0, 5, 255), (0, 255, 255),
            (9, 199, 73), (9, 199, 0), (255, 199, 0), (255, 0, 0),
            (123, 45, 211), (123, 45, 119), (136, 45, 119),
            (136, 153, 119), (251, 129, 3), (251, 255, 3)]
COMMANDS = [
    [0x11, 0x22, 0x33] + TAIL_CODES,
    [0x2C, 0x1A, 0x35] + TAIL_CODES,
    [0x3E, 0x21, 0x12] + TAIL_CODES,
    list(range(16)) + [0x1D],
]
EXPECTED = [
    [(23, 67, 17), (34, 67, 17), (34, 51, 17)] + TAIL_RGB,
    [(204, 67, 109), (204, 67, 170), (204, 85, 170)] + TAIL_RGB,
    [(23, 238, 109), (17, 238, 109), (17, 238, 34)] + TAIL_RGB,
    PALETTE + [(251, 129, 221)],
]


def chunk(tag, data):
    return tag + struct.pack(">I", len(data)) + data + bytes(len(data) % 2)


def pack(row):
    # A no-op followed by repeat/literal packets, separately for every plane row.
    output = bytearray([128])
    position = 0
    while position < len(row):
        end = position + 1
        while end < min(position + 128, len(row)) and row[end] == row[position]:
            end += 1
        count = end - position
        if count > 1:
            output.extend((257 - count, row[position]))
        else:
            output.extend((0, row[position]))
        position = end
    return bytes(output)


def make(compression=0, masking=0, scale=1):
    width, height = 17 * scale, 4 * scale
    header = struct.pack(">HHhhBBBBHBBhh", width, height, 0, 0, 6, masking,
                         compression, 0, 0x22, 1, 1, width, height)
    body, expected = bytearray(), bytearray()
    for y in range(height):
        codes = [code for code in COMMANDS[y // scale] for _ in range(scale)]
        colors = [color for color in EXPECTED[y // scale] for _ in range(scale)]
        opaque = [x % 4 != 1 for x in range(width)]
        for plane in range(6 + (masking == 1)):
            # Nonzero unused bits must never become output pixels or held color.
            row = bytearray([255] * (2 * ((width + 15) // 16)))
            for x, code in enumerate(codes):
                bit = opaque[x] if plane == 6 else (code >> plane) & 1
                if not bit:
                    row[x // 8] &= ~(128 >> (x % 8))
            body.extend(pack(row) if compression else row)
        for x, color in enumerate(colors):
            expected.extend(color)
            if masking:
                visible = opaque[x] if masking == 1 else codes[x] != 0x22
                expected.append(255 if visible else 0)
    data = b"ILBM" + chunk(b"BMHD", header)
    data += chunk(b"CMAP", bytes(v for color in PALETTE for v in color))
    data += chunk(b"CAMG", struct.pack(">I", 0x800)) + chunk(b"BODY", body)
    return b"FORM" + struct.pack(">I", len(data)) + data, bytes(expected)


def main():
    cases = {
        "ham6-stored": {},
        "ham6-byterun1": {"compression": 1},
        "ham6-mask": {"compression": 1, "masking": 1},
        "ham6-transparent": {"masking": 2},
        "ham6-demo": {"compression": 1, "scale": 7},
    }
    manifest = {
        "generator": "generate.py", "author": "PhotoCraft HAM6 contribution (Codex-assisted)",
        "license": "MIT OR Apache-2.0", "origin": "Original synthetic command/color grid",
        "specification": SPEC, "edition": "January 1986, October 1988 updates",
        "palette_rgb8": PALETTE, "command_rows": COMMANDS,
        "expected_rgb8_rows": EXPECTED, "files": [],
    }
    for name, options in cases.items():
        data, expected = make(**options)
        suffix = ".rgba" if options.get("masking") else ".rgb"
        (ROOT / (name + ".iff")).write_bytes(data)
        (ROOT / (name + suffix)).write_bytes(expected)
        scale = options.get("scale", 1)
        manifest["files"].append({
            "file": name + ".iff", "sha256": hashlib.sha256(data).hexdigest(),
            "width": 17 * scale, "height": 4 * scale, "options": options,
            "expected": name + suffix, "expected_sha256": hashlib.sha256(expected).hexdigest(),
        })
    (ROOT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

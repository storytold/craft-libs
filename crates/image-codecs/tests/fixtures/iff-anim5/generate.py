"""Generate original indexed ANIM-5 controls. SPDX-License-Identifier: MIT OR Apache-2.0"""
from hashlib import sha256
import json
from pathlib import Path
from struct import pack

OUT = Path(__file__).resolve().parent
W, H = 16, 6
INITIAL = bytes.fromhex("000000 ff0000 00ff00 ffff00")
CHANGED = bytes.fromhex("000000 00ffff 0000ff ff00ff")
# Hand-authored, uncompressed raster. Each line has plane 0 then plane 1.
BODY = bytes.fromhex("""
    ff00 00ff
    0000 0000
    0000 0000
    0000 0000
    0000 0000
    ffff ffff
""")
# Sixteen big-endian offsets per DLTA. Only one plane changes per record.
DELTAS = (
    # Frame 2 modifies plane 0 in the left byte. Skip 1, repeat 3.
    pack(">16I", 64, *([0] * 15)) + bytes.fromhex("02 01 00 03 3c   00"),
    # Frame 3 modifies plane 1 on the right. Skip 1, then 4 literals.
    pack(">16I", 0, 64, *([0] * 14)) + bytes.fromhex("00   02 01 84 18 3c 7e ff"),
    # Frame 4 adds two left overlays and a right edge mark to frame 2.
    pack(">16I", 0, 64, *([0] * 14)) + bytes.fromhex("02 02 82 18 24   02 04 81 81"),
)
# Expected output is drawn directly in complete rows, independent of the
# packed input and without any delta or planar decoding.
TOP = "1111111122222222"
BASE = "3333333333333333"
Z = "0000000000000000"
LEFT = "0011110000000000"
ROWS = (
    [TOP, Z, Z, Z, Z, BASE],
    [TOP, LEFT, LEFT, LEFT, Z, BASE],
    [TOP, "0000000000022000", "0000000000222200", "0000000002222220",
     "0000000022222222", BASE],
    [TOP, LEFT, "0013310000000000", "0031130000000000", "0000000020000002", BASE],
)
# Independent display times and full RGB swatches indexed by the row digits.
DISPLAY = [0, 3, 9, 14]
SWATCHES = {
    "initial": [(0, 0, 0), (255, 0, 0), (0, 255, 0), (255, 255, 0)],
    "changed": [(0, 0, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255)],
}


def chunk(name, payload):
    return name + pack(">I", len(payload)) + payload + bytes(len(payload) % 2)


def anhd(op, ticks):
    data = pack(">BBHHhhIIBBI16x", op, 0, W, H, 0, 0, 0, ticks, 0, 0, 0)
    assert len(data) == 40
    return chunk(b"ANHD", data)


def save(name, payload):
    (OUT / name).write_bytes(payload)
    return {"file": name, "size": len(payload), "sha256": sha256(payload).hexdigest()}


def main():
    header = pack(">HHhhBBBBHBBhh", W, H, 0, 0, 2, 0, 0, 0, 0, 1, 1, W, H)
    first = chunk(b"FORM", b"ILBM" + chunk(b"BMHD", header) + anhd(0, 0)
                  + chunk(b"CMAP", INITIAL) + chunk(b"BODY", BODY))

    # Store one concatenated, row-major reference per output kind.
    indices = [bytes(map(int, "".join(rows))) for rows in ROWS]
    assert all(len(frame) == W * H for frame in indices)
    outputs = [save("frames.idx", b"".join(indices))]
    for variant in ("palette", "fixed"):
        encoded = first
        rgb = bytearray()
        for i, frame in enumerate(indices):
            if i:
                update = chunk(b"CMAP", CHANGED) if variant == "palette" and i == 1 else b""
                encoded += chunk(b"FORM", b"ILBM" + anhd(5, (3, 6, 5)[i - 1]) + update
                                 + chunk(b"DLTA", DELTAS[i - 1]))
            colors = SWATCHES["changed" if variant == "palette" and i else "initial"]
            rgb.extend(c for idx in frame for c in colors[idx])
        outputs.append(save(variant + ".anim", chunk(b"FORM", b"ANIM" + encoded)))
        outputs.append(save(variant + ".rgb", bytes(rgb)))
    record = {
        "author": "PhotoCraft historical image recovery project with OpenAI Codex assistance",
        "license": "MIT OR Apache-2.0",
        "origin": "Original geometric patterns and hand-authored byte streams in generate.py",
        "specification": "https://wiki.amigaos.net/wiki/ANIM_IFF_CEL_Animations",
        "revision": "6 June 2013",
        "width": W, "height": H, "planes": 2, "ticks_per_second": 60,
        "display_ticks": DISPLAY, "outputs": outputs,
    }
    (OUT / "manifest.json").write_bytes((json.dumps(record, indent=2) + "\n").encode())


if __name__ == "__main__":
    main()

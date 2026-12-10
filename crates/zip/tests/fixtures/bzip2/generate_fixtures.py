"""Original deterministic full-block bzip2 probes; generated with Python stdlib bz2.
The xorshift generator uses the high byte to avoid short-range low-bit correlation.
No external documents, assets, or random machine state are inputs.
"""
from pathlib import Path
import bz2
import hashlib
import json
import platform

MASK = (1 << 64) - 1
SEED = 0x2721

def noise(length):
    state = ((SEED * 0x9E3779B97F4A7C15) & MASK) | 1
    output = bytearray()
    for _ in range(length):
        state ^= (state << 13) & MASK
        state ^= state >> 7
        state ^= (state << 17) & MASK
        output.append((state >> 56) & 255)
    return bytes(output)

root = Path(__file__).parent
rows = []
for length, level in [(100_000, 1), (900_000, 9)]:
    plain = noise(length)
    encoded = bz2.compress(plain, compresslevel=level)
    assert bz2.decompress(encoded) == plain
    assert len(encoded) > length
    name = f'full-block-{level}.bz2'
    (root / name).write_bytes(encoded)
    rows.append(dict(file=name, level=level, decoded=length, compressed=len(encoded),
                     encoder="Python stdlib bz2", python_version=platform.python_version(),
                     sha256=hashlib.sha256(encoded).hexdigest(),
                     plaintext_sha256=hashlib.sha256(plain).hexdigest()))
(root / 'reference-receipt.json').write_text(json.dumps(rows, indent=2)+'\n',encoding='utf-8')
print(json.dumps(rows))

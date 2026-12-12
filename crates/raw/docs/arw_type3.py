"""Reproduce the type-3 measurements from original CC0 files. See arw-type3.md.

Run with Python 3, NumPy and Pillow. No raw image decoder is used.
The small classic TIFF reader is only for these six known input files.
"""
import hashlib
import io
import re
import struct
import sys
from collections import Counter
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(sys.argv[1])


def read(sample):
    data = (ROOT / str(sample)).read_bytes()
    assert data[:4] == b"II*\0"

    def field(directory, tag):
        count, = struct.unpack_from("<H", data, directory)
        for i in range(count):
            pos = directory + 2 + 12 * i
            key, kind, n, off = struct.unpack_from("<HHII", data, pos)
            if key == tag:
                fmt = "<" + str(n) + {1: "B", 3: "H", 4: "I"}[kind]
                return struct.unpack_from(fmt, data, pos + 8 if struct.calcsize(fmt) <= 4 else off)
        raise ValueError(tag)

    root, = struct.unpack_from("<I", data, 4)
    raw, = field(root, 330)
    assert field(raw, 259) == (32767,) and field(raw, 0x7000) == (3,)
    assert field(raw, 258) == (12,) and field(raw, 33422) == (0, 1, 1, 2)
    w, = field(raw, 256)
    h, = field(raw, 257)
    start, = field(raw, 273)
    size, = field(raw, 279)
    jpeg, = field(root, 513)
    length, = field(root, 514)
    preview = Image.open(io.BytesIO(data[jpeg:jpeg + length])).convert("RGB")
    # Emit one ASCII digit per bit. No byte stuffing.
    bits = np.unpackbits(np.frombuffer(data, "u1", size, start))
    return (bits + 48).tobytes(), w, h, preview


def departures(bits, zero):
    """Search gaps between flat runs for a difference and its exact inverse."""
    votes = Counter()
    for run in re.finditer(b"(?:" + zero + b"){4,}", bits):
        start = run.end()
        for size in range(2, 26):
            if not bits.startswith(zero * 3, start + 2 * size):
                continue
            left = bits[start:start + size]
            right = bits[start + size:start + 2 * size]
            # First unequal bit starts the complementary magnitude fields.
            n = (int(left, 2) ^ int(right, 2)).bit_length()
            if 0 < n < size and all(a != b for a, b in zip(left[-n:], right[-n:])):
                votes[n, left[:-n]] += 1
    return votes


def recover():
    bits, *_ = read(2730)
    print("start", bits[:80])
    # The long period-three run at the beginning has three possible phases.
    scores = {}
    for k in range(3):
        phase = bits[30 + k:33 + k]
        scores[phase] = departures(bits, phase)
        print("phase", phase, scores[phase].most_common(10))
    zero = max(scores, key=lambda z: scores[z].total())
    prefixes = [zero]
    for n in range(1, 9):
        prefixes.append(max((p for k, p in scores[zero] if k == n),
                            key=lambda p: scores[zero][n, p]))
    # Extend the observed unary progression to the TIFF precision.
    for n in range(5, 9):
        assert prefixes[n] == b"0" + prefixes[n - 1]
    while len(prefixes) <= 12:
        prefixes.append(b"0" + prefixes[-1])
    print("prefixes", prefixes)
    return prefixes


def unpack(bits, prefixes):
    # A separate, bit-string implementation. Stop at the first unused prefix,
    # without using the TIFF dimensions to choose a sample count.
    width = max(map(len, prefixes))
    lookup = {}
    for n, prefix in enumerate(prefixes):
        for extra in range(1 << (width - len(prefix))):
            key = format((int(prefix, 2) << (width - len(prefix))) + extra,
                         f"0{width}b").encode()
            assert key not in lookup
            lookup[key] = len(prefix), n
    diffs = np.empty(len(bits) // 3, dtype=np.int16)
    hist = [0] * len(prefixes)
    pos = count = 0
    while (entry := lookup.get(bits[pos:pos + width])) is not None:
        length, n = entry
        pos += length
        v = int(bits[pos:pos + n], 2) if n else 0
        if n and v < (1 << (n - 1)):
            v -= (1 << n) - 1
        pos += n
        diffs[count] = v
        count += 1
        hist[n] += 1
    tail = bits[pos:]
    print("categories", hist, "consumed", pos, "tail", tail)
    assert tail == b"0" * 23 + b"1" + b"0" * (-(pos + 24) % 32)
    samples = diffs[:count].cumsum(dtype=np.int64)
    print("samples", count, "range", samples.min(), samples.max(),
          "ceiling hits", (samples == 4095).sum())
    assert samples.min() >= 0 and samples.max() <= 4095
    return samples.astype(np.int32)


def correlation(a, b):
    return float(np.corrcoef(a.ravel(), b.ravel())[0, 1])


def register(frame, jpeg):
    # Optional cross-check on the original embedded JPEG. The fitted
    # centre distinguishes top-aligned TIFF rows from bottom alignment.
    import cv2
    cv2.setNumThreads(2)
    reference = np.asarray(jpeg)[:, :, 1].astype("f")
    green = np.sqrt((frame[::2, 1::2].astype("f") + frame[1::2, ::2].astype("f")) / 2)
    scaled = cv2.resize(green, jpeg.size, interpolation=cv2.INTER_AREA)

    def edges(x):
        return x - cv2.GaussianBlur(x, (0, 0), 4)

    criteria = (cv2.TERM_CRITERIA_COUNT | cv2.TERM_CRITERIA_EPS, 35, 1e-6)
    score, matrix = cv2.findTransformECC(edges(reference), edges(scaled),
                                        np.eye(2, 3, dtype="f"), cv2.MOTION_AFFINE,
                                        criteria, None, 5)
    centre = matrix @ np.array([jpeg.width / 2, jpeg.height / 2, 1])
    print("ECC", round(score, 4), "centre", (centre * frame.shape[::-1] / jpeg.size).round(2))


def measure(sample, prefixes):
    bits, w, h, jpeg = read(sample)
    print(sample, w, h, "bytes", len(bits) // 8)
    values = unpack(bits, prefixes)
    # Test a raster split along either declared axis with up to 64 extra sites.
    lengths = {v for d in (w, h) for v in range(d, d + 65) if len(values) % v == 0}
    lags = {1, w, 2 * w, h, 2 * h} | {i * v for v in lengths for i in (1, 2)}
    errors = {lag: round(float(abs(values[lag::23] - values[:-lag:23]).mean()), 2)
              for lag in sorted(lags)}
    print("lag errors", errors)
    pitch = min(lengths, key=lambda v: errors[2 * v])
    assert pitch == h + 8 and len(values) == w * pitch
    runs = values.reshape(w, 2, pitch // 2)
    # The green pair is on the off-diagonal in the tagged CFA.
    green = abs(runs[::2, 0] - runs[1::2, 1]).mean()
    other = abs(runs[::2, 1] - runs[1::2, 0]).mean()
    print("diagonal errors", round(green, 2), round(other, 2))
    assert green < other
    frame = runs.transpose(2, 1, 0).reshape(pitch, w)[:, ::-1]
    if "--register" in sys.argv:
        register(frame, jpeg)
    raster = frame[:h]
    rgb = np.asarray(jpeg.resize((320, 216)), dtype=float)

    def shrink(a):
        return np.array(Image.fromarray(a.astype("f")).resize((320, 216)))

    g = shrink(raster[::2, 1::2] + raster[1::2, ::2])
    # Interleaving versus leaving two half-height planes stacked.
    stacked = shrink(values.reshape(w, pitch).T[:h, ::-1])
    print("green vs JPEG: direct, x flip, y flip, both, stacked",
          [round(correlation(np.sqrt(a.clip(0)), rgb[:, :, 1]), 4)
           for a in (g, g[:, ::-1], g[::-1], g[::-1, ::-1], stacked)])
    print("sensor sha256", hashlib.sha256(raster.astype("<u2").tobytes()).hexdigest(),
          flush=True)


if __name__ == "__main__":
    codes = recover()
    for number in (2053, 2271, 2448, 2497, 2730, 5346):
        measure(number, codes)

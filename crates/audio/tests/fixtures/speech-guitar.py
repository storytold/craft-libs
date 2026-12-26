#!/usr/bin/env python3
"""Synthesise `speech-guitar.wav`: two seconds of a spoken-like voice over a plucked guitar in a
small room, 44.1 kHz stereo, from nothing but this script (no recording, no third-party audio).

The voice is a formant synthesiser: a glottal pulse train with a falling, jittered pitch (or noise
for the fricatives and bursts) through five resonators that glide between vowel and consonant
targets. The guitar is a Karplus-Strong string per note with a body resonance. Both go through two
short reverberators, one per channel, over a faint noise floor, and are dithered to the output
depth. A fixed seed makes every run write the same file.

    python3 speech-guitar.py [bits] [out.wav]      # bits: 16 (default) or 24

The committed fixture is the 16-bit output, compressed with the reference `flac` tool:

    flac -8 --no-padding --no-seektable -f -o speech-guitar.flac speech-guitar.wav
"""

import math
import random
import struct
import sys

RATE = 44_100
SECONDS = 2.0
N = int(RATE * SECONDS)
rng = random.Random(5426)

# Formant targets (Hz) F1-F5 per sound; one set of bandwidths serves all sounds.
VOWELS = {
    "a": (750, 1220, 2600, 3300, 4200),
    "e": (480, 1900, 2550, 3350, 4200),
    "i": (300, 2250, 3000, 3600, 4300),
    "o": (500, 900, 2450, 3300, 4200),
    "u": (330, 800, 2300, 3200, 4100),
    "m": (280, 1100, 2200, 3200, 4100),
    "n": (280, 1700, 2600, 3300, 4100),
    "l": (360, 1300, 2700, 3300, 4200),
    "s": (320, 1400, 2600, 3300, 6000),
    "f": (340, 1100, 2400, 3300, 5000),
    "t": (400, 1700, 2600, 3300, 4800),
    "k": (400, 2000, 2500, 3300, 4500),
}
BANDWIDTHS = (80, 100, 140, 220, 300)
NOISE_GAIN = 0.004
TILT = 0.1

# What is said: (sound, seconds). Voiced sounds use the pulse train, "s", "f" noise, "t" and "k" a
# closure then a burst, "_" silence.
WORDS = [
    ("_", 0.12), ("m", 0.07), ("a", 0.16), ("l", 0.05), ("i", 0.12), ("_", 0.05),
    ("s", 0.10), ("o", 0.18), ("n", 0.06), ("a", 0.10), ("_", 0.16),
    ("f", 0.09), ("e", 0.14), ("t", 0.07), ("u", 0.15), ("l", 0.05), ("o", 0.20), ("_", 0.14),
]


def resonator(freq, bw):
    """Coefficients of a two-pole resonator with unit gain at 0 Hz."""
    c = -math.exp(-2 * math.pi * bw / RATE)
    b = 2 * math.exp(-math.pi * bw / RATE) * math.cos(2 * math.pi * freq / RATE)
    return 1 - b - c, b, c


def voice():
    # sample-by-sample targets: formants, voicing, noise, amplitude
    track = []
    for sound, dur in WORDS:
        start = len(track)
        track += [(sound, start)] * int(dur * RATE)
    track += [("_", len(track))] * (N - len(track))
    track = track[:N]
    cur = list(VOWELS["a"])
    cascade = [(0.0, 0.0)] * 5
    bank = [(0.0, 0.0)] * 5
    out = []
    phase = 0.0
    period_jitter = 0.0
    voicing = 0.0
    frication = 0.0
    lip_prev = 0.0
    tilt = [0.0, 0.0]
    for i, (sound, start) in enumerate(track):
        t = i / RATE
        target = VOWELS.get(sound, cur)
        # formants glide towards the target (about 25 ms)
        cur = [f + (g - f) * 0.0009 for f, g in zip(cur, target)]
        want_v = {"a": 1.0, "e": 1.0, "i": 1.0, "o": 1.0, "u": 1.0, "m": 0.45, "n": 0.45, "l": 0.6}.get(sound, 0.0)
        want_f = {"s": 0.35, "f": 0.18}.get(sound, 0.0)
        if sound in "tk":
            # a closure, then the burst
            want_f = 0.0 if (i - start) / RATE < 0.04 else 0.6
        # voicing and frication fade in and out over a few milliseconds
        voicing += (want_v - voicing) * 0.004
        frication += (want_f - frication) * 0.006
        # glottal source: Rosenberg-like pulse, pitch falling over the phrase, with jitter
        f0 = 150 - 35 * t / SECONDS + 4 * math.sin(2 * math.pi * 3.1 * t) + period_jitter
        phase += f0 / RATE
        if phase >= 1.0:
            phase -= 1.0
            period_jitter = rng.gauss(0, 1.2)
        open_q = 0.6
        if phase < open_q * 0.66:
            g = 0.5 * (1 - math.cos(math.pi * phase / (open_q * 0.66)))
        elif phase < open_q:
            g = math.cos(0.5 * math.pi * (phase - open_q * 0.66) / (open_q * 0.34))
        else:
            g = 0.0
        g *= 1 + rng.gauss(0, 0.03)  # breath
        # spectral tilt: the cascade lifts the upper formants, real voices fall off
        tilt[0] += TILT * (g - tilt[0])
        tilt[1] += TILT * (tilt[0] - tilt[1])
        # voiced: the formants in cascade, always running so voicing fades without clicks
        x = tilt[1] * voicing
        for k in range(5):
            a, b, c = resonator(cur[k], BANDWIDTHS[k])
            y1, y2 = cascade[k]
            x = a * x + b * y1 + c * y2
            cascade[k] = (x, y1)
        # noise excites the upper formants in parallel, as the vocal tract in front of a
        # constriction does
        n = rng.gauss(0, 1) * frication
        for k in range(2, 5):
            a, b, c = resonator(cur[k], BANDWIDTHS[k] * 3)
            y1, y2 = bank[k]
            y = a * n + b * y1 + c * y2
            bank[k] = (y, y1)
            x += y * (0.3, 0.5, 1.0)[k - 2] * NOISE_GAIN
        # lip radiation: a first difference
        out.append(x - lip_prev)
        lip_prev = x
    return out


def guitar():
    out = [0.0] * N
    # an arpeggio over the phrase: (start s, frequency Hz, loudness)
    notes = [(0.00, 82.41, 0.9), (0.30, 123.47, 0.6), (0.55, 164.81, 0.6), (0.80, 196.00, 0.5),
             (1.10, 246.94, 0.5), (1.35, 329.63, 0.45), (1.70, 110.00, 0.8), (1.95, 220.00, 0.5)]
    for start, freq, loud in notes:
        delay = RATE / freq
        length = int(delay)
        frac = delay - length
        buf = [rng.uniform(-1, 1) * loud for _ in range(length + 1)]
        # soften the pluck
        for _ in range(5):
            buf = [0.5 * (buf[j] + buf[j - 1]) for j in range(len(buf))]
        s0 = int(start * RATE)
        idx = 0
        decay = 0.996
        prev = 0.0
        for i in range(s0, N):
            a = buf[idx % len(buf)]
            b = buf[(idx + 1) % len(buf)]
            v = decay * ((1 - frac) * 0.5 * (a + b) + frac * prev)
            prev = 0.5 * (a + b)
            buf[idx % len(buf)] = v
            idx += 1
            out[i] += a
    # body: two resonances mixed with the string
    res = [resonator(105, 30), resonator(220, 60)]
    st = [(0.0, 0.0), (0.0, 0.0)]
    body = []
    for v in out:
        y = v * 0.7
        new = []
        for (a, b, c), (y1, y2) in zip(res, st):
            r = a * v + b * y1 + c * y2
            new.append((r, y1))
            y += 0.15 * r
        st = new
        body.append(y)
    return body


def room(x, taps):
    """A small reverberator: four combs and two allpasses (Schroeder), tuned per channel."""
    combs = [[0.0] * d for d in taps[:4]]
    aps = [[0.0] * d for d in taps[4:]]
    ci = [0] * 4
    ai = [0] * 2
    out = []
    for v in x:
        s = 0.0
        for k in range(4):
            buf = combs[k]
            y = buf[ci[k]]
            buf[ci[k]] = v + 0.72 * y
            ci[k] = (ci[k] + 1) % len(buf)
            s += y
        s *= 0.25
        for k in range(2):
            buf = aps[k]
            y = buf[ai[k]]
            nv = s + 0.5 * y
            buf[ai[k]] = nv
            ai[k] = (ai[k] + 1) % len(buf)
            s = y - 0.5 * nv
        out.append(s)
    return out


def main():
    bits = int(sys.argv[1]) if len(sys.argv) > 1 else 16
    path = sys.argv[2] if len(sys.argv) > 2 else "speech-guitar.wav"
    v = voice()
    peak = max(abs(s) for s in v) or 1.0
    v = [s / peak for s in v]
    g = guitar()
    peak = max(abs(s) for s in g) or 1.0
    g = [s / peak for s in g]
    dry_l = [0.8 * a + 0.3 * b for a, b in zip(v, g)]
    dry_r = [0.8 * a + 0.2 * b for a, b in zip(v, g)]
    wet_l = room(dry_l, (1116, 1188, 1277, 1356, 225, 556))
    wet_r = room(dry_r, (1139, 1211, 1300, 1379, 248, 579))
    left = [d + 0.15 * w for d, w in zip(dry_l, wet_l)]
    right = [d + 0.15 * w for d, w in zip(dry_r, wet_r)]
    peak = max(max(abs(s) for s in left), max(abs(s) for s in right))
    full = (1 << (bits - 1)) - 1
    scale = full * 0.5 / peak  # -6 dBFS
    # noise floor about 80 dB under full scale, gently low-passed, independent per channel
    floor = full * 10 ** (-80 / 20)
    frames = bytearray()
    lp = [0.0, 0.0]
    for i in range(N):
        for c, chan in enumerate((left, right)):
            lp[c] = 0.7 * lp[c] + 0.3 * rng.gauss(0, floor * 2)
            dither = rng.random() - rng.random()
            s = round(chan[i] * scale + lp[c] + dither)
            s = max(-full - 1, min(full, s))
            frames += struct.pack("<i", s)[: bits // 8]
    with open(path, "wb") as f:
        block = 2 * bits // 8
        f.write(b"RIFF" + struct.pack("<I", 36 + len(frames)) + b"WAVE")
        f.write(b"fmt " + struct.pack("<IHHIIHH", 16, 1, 2, RATE, RATE * block, block, bits))
        f.write(b"data" + struct.pack("<I", len(frames)) + frames)


if __name__ == "__main__":
    main()

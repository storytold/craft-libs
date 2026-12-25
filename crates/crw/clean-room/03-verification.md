# CRW decode verification (P4) — against LibRaw 0.22.2, zero tuning

Method: the frozen model of `02-crw-format.md` plus the frozen tables retained in
LightCraft PR #3021 were run by the local Python reference decoder over every
sample file, comparing **every sensor sample** (full values, low bits merged) against
`unprocessed_raw.exe -T` output. "EXACT" means zero mismatching samples over the whole
frame. The table extraction itself consumed these same files (known-plaintext learning),
so this is a consistency proof against the oracle, not a blind holdout; the cross-body
sharing (tables learned on one body, exact on others) is the strongest independent check.

Private files were the maintainer's own D60 photos; only aggregate verdicts are recorded here,
never filenames or content.

## Results

| File | Selector | Frame | Verdict |
|---|---|---|---|
| `crw-canon-eos-10d-a.crw` | 0 | 3152x2068 | **EXACT** |
| `crw-canon-eos-10d-b.crw` | 2 | 3152x2068 | **EXACT** |
| `crw-canon-eos-10d-c.crw` | 2 | 3152x2068 | **EXACT** |
| `crw-canon-eos-300d-a.crw` | 0 | 3152x2068 | **EXACT** |
| `crw-canon-eos-300d-b.crw` | 2 | 3152x2068 | **EXACT** |
| `crw-canon-eos-d30.crw` | 1 | 2224x1456 | **EXACT** |
| `crw-canon-eos-d60.crw` | 0 | 3152x2068 | **EXACT** |
| `crw-canon-eos-digital-rebel.crw` | 0 | 3152x2068 | **EXACT** |
| `crw-canon-powershot-g1.crw` | 1 | 2144x1560 | **EXACT** |
| `crw-canon-powershot-g5.crw` | 1 | 2672x1968 | 2685618 mismatches, first at 0 (row 0, col 0) |
| `crw-canon-powershot-g6.crw` | 0 | 3160x2344 | **EXACT** |
| `private/CRW_0476.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0478.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0486.crw` | 0 | 3152x2068 | **EXACT** |
| `private/CRW_0527.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0683.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0717.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0765.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0822.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_0879.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1011.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1153.crw` | 0 | 3152x2068 | **EXACT** |
| `private/CRW_1277.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1514.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1646.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1740.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_1776.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_2035.crw` | 1 | 3152x2068 | **EXACT** |
| `private/CRW_2219.crw` | 2 | 3152x2068 | **EXACT** |

**28 of 29 files decode EXACT** — all 10 usable public CC0 files and all 18 private
D60 files; the PowerShot G5 is the known exception (`02-crw-format.md` §4).

## Notes

- The final 1–3 samples of each frame follow the stream-end rule (chains persist);
  every "EXACT" verdict includes them.
- PowerShot G5: see `02-crw-format.md` §4 — detected and excluded; embedded-JPEG
  fallback until resolved.
- The G1 (10-bit, no low-bits plane) verifies the low-bits presence rule; the G6
  (12-bit, different geometry, w not divisible by 64) verifies the row-reset and
  block rules on a second geometry.

## Revision 2: the wider D60 sweep (2026-10-13)

The maintainer supplied 1,516 Canon EOS D60 files (private; local use only, nothing
copied into the repository, verdicts only recorded here). With the revision-1 decoder,
223 failed on unseen code-table entries and 9 were misread as 10-bit (`02-crw-format.md`,
revision 2). After the two corrections every file was compared against LibRaw 0.22.2
`unprocessed_raw.exe -T`, every sensor sample, with the Rust decoder
(`plan/crw/model/sweep_all.py`, local):

| Selector | Files | Verdict |
|---|---:|---|
| 0 | 243 | all **EXACT** |
| 1 | 1,193 | all **EXACT** |
| 2 | 80 | all **EXACT** |
| **Total** | **1,516** | **1,516 EXACT** |

The nine learned codes came from 30 of the failing files; the other 202 failing files and
the 1,284 that already decoded are a blind check of them. The public files were re-run
with the same build: 10 EXACT, the G5 still refused.

## Focal length and f-number (2026-12-18)

Not a decode check: what `Header::focal_length` and `Header::f_number` read from each CC0 file,
and why each value is believed (`04-color.md` §5). Values were read with a local stdlib script
that implements the container rules only, compared with what the decoder reports, and pinned in
`tests/samples.json`. No other tool's output was used.

| File | FocalLength word 1 / FocalUnits | Lens range (CameraSettings) | `focal_length` | FNumber word 21 | Lens limits | `f_number` |
|---|---|---|---|---|---|---|
| `crw-canon-eos-d30.crw` | 50 / 1 | 50–50 | 50 mm | 32 | f/1.40–f/21.9 | f/1.41 |
| `crw-canon-eos-d60.crw` | 0 / 1 | 0–0 | `None` | −32768 | not available | `None` |
| `crw-canon-eos-10d-a.crw` | 24 / 1 | 24–135 | 24 mm | 164 | f/3.51–f/21.9 | f/5.91 |
| `crw-canon-eos-10d-b.crw` | 85 / 1 | 24–85 | 85 mm | 140 | f/4.00–f/32.0 | f/4.56 |
| `crw-canon-eos-10d-c.crw` | 24 / 1 | 24–85 | 24 mm | 216 | f/3.51–f/21.9 | f/10.37 |
| `crw-canon-eos-300d-a.crw` | 70 / 1 | 35–70 | 70 mm | 244 | f/4.00–f/26.9 | f/14.05 |
| `crw-canon-eos-300d-b.crw` | 21 / 1 | 18–200 | 21 mm | 212 | f/3.51–f/21.9 | f/9.93 |
| `crw-canon-eos-digital-rebel.crw` | 50 / 1 | 50–50 | 50 mm | 32 | f/1.40–f/21.9 | f/1.41 |
| `crw-canon-powershot-g1.crw` | 467 / 32 | 7–21 mm | 14.59 mm | 79 | f/2.35–f/8.0 | f/2.35 |
| `crw-canon-powershot-g5.crw` | 230 / 32 | 7.19–28.8 mm | (refused) | 128 | f/2.07–f/8.0 | (refused) |
| `crw-canon-powershot-g6.crw` | 662 / 32 | 7.19–28.8 mm | 20.69 mm | 128 | f/2.74–f/8.0 | f/4.00 |

Checks, all passing: every focal length lies inside its lens's range from the independent
CameraSettings words, both ends in the same units; every f-number lies inside its lens's aperture
limits; the primes report their one focal length; the PowerShot ranges in millimetres are those
Canon publishes for the G1 and G6; and the D60 sample, which carries no lens data in any record,
reports neither value.

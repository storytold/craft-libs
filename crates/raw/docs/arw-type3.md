# Sony type 3 differential strips

These measurements use the original raw.pixls.us CC0 files listed below,
their embedded JPEGs and TIFF fields. The predictor and code were recovered
from the bytes. No camera identifier is needed. The separate direct stream
without a CFA IFD is outside the scope of this work.

## Repeating the experiment

Use unmodified files named by numeric ID, without an extension. Check each
source digest against the repository listing. From the workspace root run

    python3 crates/raw/docs/arw_type3.py /path/to/files --register
    CRAFT_RAW_ARW3_DIR=/path/to/files cargo test -j 4 -p craft-raw --lib paired_type3_files -- --ignored

The [measurement script](arw_type3.py) needs Python 3.10+, NumPy and
Pillow. Omit `--register` to skip the optional OpenCV edge registration.
It uses a small classic TIFF reader scoped to these fixtures and only
passes the embedded JPEG to the image library. The Python decoder uses
ASCII bit strings and cumulative sums independently of the Rust lookup.
The Rust test checks its full little-endian u16 hashes, probe with sparse
reads, crop, levels and gains. No image files are required by the default
test suite.

## Distinguishing strip layouts

Across the 197 CC0 ARWs checked, 116 have compression 32767 in the
CFA IFD. Each has exactly one SHORT at 0x7000. Value 1 occurs once
(1.5 bytes per pixel), 2 occurs 109 times (one byte per pixel) and 3
occurs on the six variable-rate strips below. A type 3 stream can have
either fixed length by coincidence. For example, 4 × 4 with all zero
differences takes 48 three-bit codes plus 24 stop bits, rounded up to
24 bytes. Respect the recorded variant even at those lengths. If it is
absent, retain the existing fixed-size checks. A malformed or unknown
variant cannot establish an encoding.

## Recovering the code

1. In IFD0 follow SubIFDs to the 12-bit CFA IFD. Compression is 32767,
   field 0x7000 is 3 and the strip length varies even for the same
   dimensions. Read the strip at StripOffsets for StripByteCounts bytes.
   In sample 2730 the bytes begin `60 07 ff db 6d b6 db 6d b6`. In
   high-bit-first order the latter bytes form a long period-three run.
   Reversing the bits in each byte breaks the repetition across bytes.
2. Hypothesise that repeated symbols describe a flat area. An isolated
   excursion followed by a return should have two differences of equal
   magnitude and opposite sign. Try each phase of the three-bit period.
   After four or more repeats, try two equal-length strings of 2 through
   25 bits followed by at least three repeats. Look for identical prefixes
   followed by exactly complementary suffixes. This tests the signed
   additional-bit convention of ITU T.81 F.1.2.1 without assuming its
   Huffman tables.
3. Phase 011 wins. The other two phases give only 2 and 7 matches.
   A gap `0010001 0011110`, for example, splits at the first differing
   bit into common prefix 001 and four complementary bits. For suffix
   lengths 1 through 8 the winning prefixes and vote counts are
   `11` (31), `10` (19), `010` (58), `001` (80), `0001` (134),
   `00001` (111), `000001` (45) and `0000001` (2). Assign 011 to
   zero. From category 4 onward extend the observed sequence of n−2
   zeros followed by one through category 12. This extension is tested
   by the whole-stream measurements. Every category occurs in every file.
4. For n additional bits with unsigned value v, take v if its high bit
   is set, otherwise v + 1 − 2^n. Category zero adds zero. Accumulate
   continuously from zero. The first symbols of 2730 give zero, then
   +4095, then a long saturated plateau. The cumulative range is exactly
   0 through 4095 on all six streams. Both extremes occur, so there is
   no freedom to shift the initial predictor within a 12-bit range.
5. Parse to the first unused prefix without using the TIFF dimensions
   as a stopping condition. Each remaining bit string consists of 23
   zeros, one, and precisely enough zeros to reach the next 32-bit
   boundary. The Rust reader checks this after the expected number of
   differences. It rejects unused prefixes, predictor excursions,
   truncated strips, nonzero padding and additional words. A bit change
   that yields another valid sequence cannot always be detected.

## Recovering the raster

The symbol counts are 10,119,040 and 14,131,200. Dividing by TIFF width
gives 2608 and 3072, exactly eight beyond ImageLength. Test possible
pitches dividing the count near either TIFF dimension. Compare mean
absolute differences at lag 1, each pitch and twice each pitch. Samples
two columns apart should have the same CFA colour. At twice the recovered
pitch the error approaches the lag-one error. At twice the TIFF height it
is much higher. For example, 2497 gives 28.56 at lag 1, 28.64 at 6144,
147.98 at 6128 and 418.79 at 9200.

Split each column into two consecutive half columns and interleave
them. For all six files the first half of column 0 in stream order
agrees more closely with the second half of column 1 than the opposite
pair. These must be the greens of the TIFF RGGB pattern. Compare each
reflection with the green plane of the embedded JPEG. The best fit
reads columns right to left and samples top to bottom, with even rows
first. Both the stacked-halves alternative and every reflection score
lower. Continuous prediction through the four extra samples in each
half is essential. They fall outside the declared TIFF rectangle.

As a separate check, resize square-root green to the JPEG dimensions,
subtract a Gaussian blur of sigma 4 from each image and fit an affine
transform using enhanced correlation coefficient registration. The
vertical centres measured in the extended raster are 1300.02–1300.04
and 1532.40–1532.59, within a pixel of half the TIFF height. Thus retain
the first ImageLength rows. The JPEG has its own trim, so use the
recorded crop for development.

## Levels, framing and evidence

The existing SR2 private directory reader gives four equal black levels
at 0x7310, the RGGB balance at 0x7313 and a rectangle at 0x74c3.
The zero or near-zero dark tails support the low black levels. Use
the recorded values directly and the 12-bit ceiling as fallback white.
All six streams reach 4095. The A290 has 1,099,308 such codes.
The centred maker-note output size agrees exactly with the private
rectangle, inset four on all sides. Read the CFA and orientation from
the container. No ARW2 expansion curve is applied.

The following entries give CC0 ID, body, TIFF dimensions, strip bytes,
bits consumed before the stop code, zero pad bits, black, direct green
correlation and registered edge correlation. Each white level is 4095.

- 2053 A350 — 4600×3064, 14666352, 117330779, 13, 0, 0.6051, 0.9823
- 2271 A200 — 3880×2600, 10697704, 85581591, 17, 4, 0.9731, 0.9709
- 2448 A230 — 3880×2600, 12428376, 99426973, 11, 0, 0.7204, 0.9840
- 2497 A390 — 4600×3064, 13087392, 104699090, 22, 0, 0.8930, 0.9117
- 2730 A290 — 4600×3064, 13663448, 109307541, 19, 0, 0.9271, 0.9225
- 5346 A380 — 4600×3064, 18626540, 149012287, 9, 0, 0.9388, 0.9724

The two correlations use different scales and processing. Neither
measures absolute colour accuracy. The header probe checks layout and
feasible byte bounds without reading entropy. Only full decode verifies
every difference and the exact end of the strip.

# Phase One and Leaf IIQ

## Identifying a raw

TIFF 6.0 describes IFD0, an upright 8-bit RGB preview. In the measured
little-endian files the private RawC starts at byte 8, including when
the filename ends in TIF. The Exif MakerNote can span almost the entire
file. The camera name only needs IFD0. A sparse header read keeps the
RawC directory, row index and calibration, skipping the sensor block
after checking for overlap. Full decode validates each row trailer.

The preview API returns the RGB strips wrapped in a baseline TIFF in
sensor orientation. Applying the raw orientation reproduces IFD0. A
request specifically for JPEG does not return this TIFF.

## Measurements

The following are CC0 raw.pixls.us IDs. The evidence covers both the
full sensor and Sensor+ modes. See also the row coding notes in
`src/iiq.rs`.

- 1291, 1972, 2013, 2014, 2020–2023, 2092, 2527, 2764–2767, 3550,
  3559, 3560, 3695–3697, 3704, 3896, 3900, 3901.
- 4220, 4221, 4366–4369, 4435, 4953, 6392–6395, 6397, 6398,
  7384, 7385, 7520, 7521, 7535, 7536, 7878, 8009, 8010.

All 47 files have an RGGB mosaic at the active origin. Multipliers in
0x107 are normalized to green. Matrices in 0x226 and 0x106 act on
balanced RGB. On 7535 and 7536 the first row of 0x226 sums to about
0.85, so 0x106 is used instead. The assumed output primaries and the
D50 transform approximate a colour model.

A matrix whose rows sum to 1 keeps every balanced neutral neutral, so
it cannot tell which light the 0x107 multipliers balance for. Treating
its inverse as the XYZ to camera matrix put the as-shot white off the
Planckian locus whenever the multipliers were far from 1: 7362 K with
tint +260 for 4435, and 5211 K with tint +279 for a reported IQ250
with the same 0x226 and 0x106 under tungsten. The camera matrix is
therefore stated for unbalanced camera values at the as-shot balance.
The as-shot white is D50, and `RawNotices::assumed_white` records that
it was assumed. The rendering at the as-shot balance is unchanged. Correlation with the embedded
preview tests colour phase and channel order, not absolute colorimetry.

## Split CCD response

The signed trims in 0x223 and 0x225 remove additive offsets. The
amplifiers also differ in sensitivity. Independent samples from the
same back show a step at the same readout boundary. For instance, 7535
and 7536 had about 3.3% and 3.2% jumps at column 3664 after black trims.
Record 0x419 has fractional terms −0.03314 and −0.03562. Applying the
right-side correction above black brought both jumps below 0.2%.

For four readouts, 0x431 contains seven signal levels followed by a
gain curve for each quadrant, in units of 1/10000. Older records give
fractional gains (0x41e) and corresponding response levels (0x41f).
The decoder interpolates between the measured levels in each quadrant.
The repeated flat-field grids in 0x410 and 0x40b have a rectangle and
sample spacing followed by unsigned fixed-point gains with unity at
32768. The former is common to all colours and the latter has red and
blue pairs. These are part of the split correction. For example, in
2020 the lower-left gain is about 3.2% higher but the spatial grid at
the horizontal split largely cancels it. Applying the curve alone would
introduce a new edge.

To check the result, compare log signals two sites apart across the
split, subtracting the mean of two adjoining same-colour gradients on
each side. Take the median over the boundary, excluding signals outside
150–58000 above black. Across 45 boundaries on 25 files the median
absolute step fell from 2.03% to 0.34%. The largest residual was 1.97%
on 6395, where nearby control lines also reach about 1.9%. Scene content
limits this test. No scene-dependent equalization is applied.

A sample at the white level in the file was clipped before any trim or
gain, so it stays at white after the correction. Otherwise trims and
gains below one left clipped highlights just under white: 65002 on 6398
after its trims, and 65265 to 65531 on 606 blue samples of 8009, where
the quadrant curve raised them to 67172 and the red and blue grid
brought them back. Other samples keep their corrected values.

The private calibration interpretations are empirical. Only the
measured split response layouts and supported defect records are
applied. Other factory records, alternate calibration sets, monochrome
backs and other encodings have not been verified.

## API migration

Adding `RawFormat::Iiq` breaks exhaustive matches on `RawFormat`, even
when the decoder feature is disabled. Add an `Iiq` arm as in the
`decode_report` example. Use `is_supported()` to check decoder availability
separately from container recognition.

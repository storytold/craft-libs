# Samsung SRW geometry and Bayer phase

Measurements use the 24 CC0 raw.pixls.us files identified in
[the sensor corpus test](../tests/it/srw_corpus.rs). The tag names follow TIFF, Exif and the
[Samsung maker-note tag reference](https://exiftool.org/TagNames/Samsung.html).
Coordinates are in raw pixels before orientation. The CFA starts at the stored array origin.
The default picture starts at the active origin plus the relative crop offset.

## Inventory

In each group below the raw IFD has 828d = (2,2). The first pattern is 828e.
The maker-note a010 vector is (0,0,full width,full height,left,top,right,bottom).
The last four numbers are exclusive-edge coordinates. The picture size comes from Exif
a002/a003. Tag numbers are hexadecimal and values are decimal. Files sharing values
are grouped by repository ID.

- 1204, 32769, 3688×2780 RGGB. Full 3688×2780, (16,16,3664,2752).
  Picture 3648×2736 at (16,16), RGGB.
- 4262, 32769, 3728×2781 RGGB. Full 3728×2780, (36,22,3684,2758).
  Picture 3648×2048 centred vertically in the active frame at (36,366), RGGB.
- 5684, 5913, 5985, packed 32770, 4704×3124 BGGR. Full 4688×3124, (21,14,4613,3070).
  Picture 4592×3056 at (21,14), GBRG because the left margin is odd.
- 839, 1831, 2588, 4422, 4423, 4424, 5370, packed 32770, 5632×3720 GRBG.
  Full 5582×3696, (78,16,5550,3664). Picture 5472×3648 at (78,16), GRBG.
  ID 839 has orientation 6. All other files have orientation 1.
- 881 (GRBG), 1832 and 6880 (RGGB), V1 32770, 5546×3714. ID 5365 is 5536×3714 RGGB.
  All four report full 5632×3714, (78,16,5526,3664). Picture 5472×3648 at approximately
  (48,28), GRBG after restoring the transposed cells.
- 1190, 6854, 32772, 5600×3714 GBRG. Full 5600×3714, (96,42,5568,3690).
  Picture 5472×3648 at (96,42), measured GRBG.
- 3765, 32772, 5664×3710 GBRG. Full 5664×3710, (132,40,5604,3688).
  Picture 5472×3648 at (132,40), measured RGGB.
- 837, 3668, 3669, 3670, 3671, V3 32773, 6496×4336 GRBG.
  Full 6496×4336, (0,0,6480,4320). Picture 6480×4320 at (0,0), GRBG.

## Can the tags predict the exceptions?

The following checks cover the TIFF directories, Exif, maker note and preview metadata.
There is no second Exif header inside the embedded JPEGs.

- Checked image width/length, orientation, strip offsets/counts and rows per strip
  (0100/0101, 0112, 0111/0117, 0116), X/YPosition (011e/011f), CFA (828d/828e,
  Exif a302), Exif pixel dimensions and digital zoom (a002/a003, a404).
  Only 5684, 5913 and 5985 have a302, repeating 2×2 BGGR. V1 zoom is 10/10 and
  Huffman zoom is 0/1000. RowsPerStrip on the Huffman files equals width.
  No X/YPosition, CFAPlaneColor/CFALayout (c616/c617), DefaultScale (c61e),
  DefaultCropOrigin/Size (c61f/c620), ActiveArea/MaskedAreas (c68d/c68e) or
  DefaultUserCrop (c7b5) was present.
- Raw IFD a010/a011 locate a V1 row directory, distinct from maker-note a010.
  The V1 lengths are all 14856 = 4 × 3714. Offsets are 9116378, 4283392, 4428416
  and 3192060 for 881, 1832, 5365 and 6880 respectively. Each first row begins
  16 bytes into its strip. Header bytes 8–9 are zero. IDs 881, 1832 and 6880
  have identical 16-byte headers. ID 5365 differs only in width and twice width.
  Raw a010/a011 are both zero for Huffman and a011 is zero on V3. Raw a101/a102
  are (73,0) on all Huffman files and (0,0) on V1/V3. These four tags are absent
  on the word and packed files.
- Maker 0040 (RawDataByteOrder) is zero where present and absent on Huffman.
  Maker 0050 (RawDataCFAPattern) is absent on Huffman, V3 and 881, zero on
  1832/5365/6880, 65535 on 839/2588/5684/5913/5985 and 1 elsewhere.
  Neither the presence nor the swap/roll labels give a stored Bayer phase.
- Inspected maker 0001–0004, 000a, 000e, 001f, 0020–0023, 0025, 002a, 002f,
  0030/0031, 0035, 003a–0041, 0043, 0045, 004a, 0050, 0060, 0080, 00a0/00a1,
  00c0, 00e0–00e2, 0100–0102, 0120, 0123, 0140 and the a000–a005 identification
  fields. Checked a010–a014, a018–a01c, a020–a025, a028, a030–a036, a040–a043,
  a048, a050–a057 and a060/a061. The keyed a048 vector gives black and white
  levels. The a050 series includes lens-dependent correction coefficients.
  No coordinate pair was identified. In particular 0022 and a01c vary even among
  the identically framed 4422–4424. Using them to split four V1 samples would
  assume a meaning that the measurements do not establish.
- Searched common private binary fields 0060, 0080, 00a0, 00c0 and 00e0 where
  present at matching byte positions for 8-, 16- and 32-bit values in both orders.
  No consistent pair of measured V1 origins or ordered four-site Huffman patterns
  emerged. This does not rule out an unknown encoding.

## Independent measurements

For 32772 the two origins are even in both axes. Moving the CFA to either origin
preserves GBRG. The continuous predictor consumes the stream through the final fill
bits, and spatial registration of the four subplanes agrees with adjacent Bayer sites.
For every sixth cell in both axes, compare log site ratios with log red/blue in the
box-reduced JPEG, using raw + 4 and JPEG + 12 before taking logs. Keep JPEG channels
between 15 and 240. Pearson correlations for the GRBG and RGGB hypotheses are
0.839 and −0.018 (1190), 0.944 and −0.041 (6854), −0.005 and 0.888 (3765).
The declared GBRG reverses red and blue relative to GRBG. The reader limits the
corrections to these two GBRG-labelled readouts. It never chooses phase from scene data.

For V1 the maker rectangle is 5448×3648. Its centre is (2802,1840) in the wider
coordinate system. Preserving that centre for a 5472×3648 picture gives (66,16),
which even overruns the 5536-wide frame. Removing half the width difference first
would give (23,16) or (18,16). Neither predicts the observed framing.

For registration, compare log means of 2×2 raw cells with half-size JPEG luminance.
Band-pass both with a difference of Gaussians (sigma 0.7 and 4), cross-correlate
480×480 patches and interpolate the peak on each axis. The centre implies origins
(54.01,30.94), (52.09,29.08), (40.16,24.93), (41.91,24.87) in ID order
881, 1832, 5365, 6880. Their mean rounds to (48,28) on the Bayer grid.
For 1832, left and right patches imply x ≈ 66 and 35. For 5365 they both imply
x ≈ 40. A single translation cannot reproduce all the lens-corrected JPEGs.
The decoder uses a common approximate origin for this V1 geometry. The corpus
checks both the chosen output and its distance from the measured centres.

# Four-colour Sony SRF

## Reproducing the layout

Measurements use raw.pixls.us CC0 ID 1351, its own JPEG, TIFF 6.0 and
the existing craft-raw SR2 keystream generator. All offsets below are
decimal. They describe this recording. The decoder follows file pointers
and checks the links rather than assuming absolute positions.

IFD0 describes 3360 × 2460, RGB, three 14-bit components and no strip
offset. Its byte count is exactly **one** 16-bit sample per site.
The Exif maker note starts at 164580 and ends at 862144. The remaining
16531200 bytes exactly match that count. Treating the tail as clear
14-bit samples fails. For consecutive big-endian 32-bit words, however,
XOR of words i, i+64 and i+127 has bits 31, 30, 15 and 14 clear on
all 4132673 triples. These are the lags in the SR2 generator.

1. The first little-endian maker directory has one LONG (tag 3,
   0x01000000). Its next pointer addresses 164600. Try four-byte
   windows of the pre-sensor data in both orders as SR2 keys on the
   first 40 bytes there. Look for a plausible little-endian IFD
   (small entry count, valid types and counts, in-bounds next pointer).
   The big-endian word at 201332 yields two single LONGs, tags 0 and 1,
   a pointer to 164640 and ten zero bytes.
2. Continue that stream and apply a second stream from 164640 using
   tag 0. This gives a 130-entry directory. Its tags 2 through 5
   point to a preview directory, settings, sensor start and sensor
   byte count respectively. The same structure repeats at a spacing
   of 9024 bytes in four directories. The sensor fields agree with
   the extents above. Tag 1 of the two-entry directory starts a fresh
   stream on the sensor data.
3. The preview directory at 200736 describes 672 × 492, exactly one
   fifth of each sensor dimension. Its strip starts at 200896 and
   occupies the final 661248 bytes of the maker note. The first byte
   is 109. Word 109 from that start is precisely the outer key found
   above (200896 + 4 × 109 = 201332). This gives a constant-time
   locator. Verify the decrypted preview offset and size and both
   sensor extents before trusting the result. Only the first 64 KiB
   of the note can be used for directory decryption.
4. The settings pointer is 166206. In big-endian 16-bit words the
   four entries at relative byte 520 are all 492. Columns 3300–3335
   independently have median 492 on all four phases. The decrypted
   raster ranges from 0 to 16368. All four phases have a pile-up at
   16368, with 63427, 534, 114664 and 111606 sites respectively.

## Settings record boundaries

In each of the four decrypted directories, the settings start just after
the next-IFD pointer. For the first directory this is
`164640 + 2 + 130 × 12 + 4 = 166206`. The first external SHORT array
(tag 0x20, 96 words) begins at 168426. The intervening 2220 bytes are
identical in all four records. The decoder derives the boundaries from
the directory size and the array pointer, checks that the array fits
before the next directory, and reads the black levels, matrix and gains
only within the resulting slice.

Checking the numeric ranges alone misses a damaged offset. Flipping
bit 10 of the first settings pointer in 1351 moves it to 167230.
Reading from there takes the matrix and gains from table data, including
a plausible gain triplet of 212, 222, 230. The directory bounds reject
this case. These checks do not authenticate individual sample values.

## Colour and geometry

At byte 1612 in the settings, 539, 256, 528 resemble the R/G/B triplets
in directory tags 0xc0–0xce. Immediately preceding them are twelve
words including values just below 32768. Reading them as signed 15-bit
coefficients gives three rows of four with dominant coefficients near
1024, so use ten fractional bits. Both the matrix and the triplet
repeat in all four settings records.

To check the interpretation, split the unscaled 2 × 2 phases in row
order. Subtract 492, average down to the 640 × 480 embedded JPEG
grid and align to its green channel. On midtone cells, correlation
between each plane's log fraction of the mean and the corresponding
JPEG log fraction gives 0.882 for phase 1 versus red and 0.926 for
phase 2 versus blue. Compare every input permutation for both matrix
shapes (three rows of four and four rows of three). Apply the RGB
triplet after matrix multiplication. Score by the sum of log R/G and
B/G correlations minus the Euclidean distance of median neutral ratios
from unity. The winner is three rows in phase order 1,3,2,0, scoring
1.72 versus 1.43 for swapping the two remaining colours. The mosaic is
E R / B G. On 5654 JPEG near-neutrals (channel spread below 5, channels
between 40 and 230, unclipped sensor planes above 40 after subtraction)
the result is 1.023, 1, 1.011. Return the interpolated linear camera RGB
with the matrix applied and separate as-shot gains for development.
The public CFA model accepts only three colour indices. Passing four
interleaved components to the current developer would drop the fourth.
Three linear components preserve the contribution of all four filters
through the recorded transform. The result is camera RGB, so the 3×4
matrix is consumed here and the developer still applies white balance.
This representation does not preserve the original mosaic for remosaicing.

Column means show image data at 5 through 3292 inclusive. Exclude one
extra site on either side for the interpolation footprint. Register
the square root of the four-plane mean from the first 3280 columns,
resized to JPEG size, against JPEG green after subtracting Gaussian
blur (sigma 4). Affine ECC is 0.9524. The fitted centre is
(1647.49, 1229.45), extents about 3266 × 2450. Use the nearest
4:3 window with dimensions divisible by eight, 3264 × 2448 at (16,6).
This is a measured crop. No exact crop tag was identified. The layout
guard confines the interpretation to the measured RGBE geometry.
Other SRF designs, including the untested V3, remain unsupported.

An independent plane-wise interpolation, signed matrix multiplication
and rounding to little-endian u16 RGB reproduced the full sensor hash
in the paired test. To run it with an original local file, set
CRAFT_RAW_SRF_FILE to its path and run
`cargo test -j 4 -p craft-raw --lib paired_srf -- --ignored`.
The directory and colour tests use generated data and run by default.

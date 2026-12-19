# Bare CHDK sensor frames

The `headerless` feature reads a complete sensor rectangle with no
container. A CRW or CR2 suffix does not establish the format. The
payload has no camera ID, white balance, colour matrix or gravity tag.
Return the raster in sensor order with the CFA anchored at its origin.
A portrait exposure can still need a user rotation.

## Why a short table

An exact size selects candidate layouts. It cannot determine stride,
bit depth, active edges or which of two non-green sites is red. The
table limits automatic detection to layouts with measured packing and
a registered companion DNG. Different cameras can share a layout.
For example, CC0 DNG 4116 has the same dimensions as 1270 but the
opposite green diagonal. Never infer a camera model from dimensions.

Read the 10- or 12-bit codes MSB first inside little-endian 16-bit
words. For these layouts, swapping each byte pair gives the packing
used by the DNG strip. White is the code ceiling and black the nominal
pedestal from the paired DNG. These are fallback levels on a bare frame.

## Recognition and limits

Known signatures take precedence. Require at least three quarters of
row 0, its first 64 samples separately, and row 2 to lie within 25%
of black. This checks for an unrelated prefix even if the body contains
a real mosaic. Check for zero fill at both ends and in each of 96 patches
of 64 by 4 sites across twelve bands. Compare same-colour differences
two sites apart on both axes with the spread of patch means. Accumulate
diagonal differences over sixteen cells to reduce noise. Require a
stronger response on the expected green diagonal, closer agreement of
the greens than of red and blue, and at least four low-nibble values.
Reject ambiguous matches.

The sparse plan requests the exact rows the probe needs. Full decode
additionally rejects completely zero rows between the bands. This is
statistical recognition. A blank, strongly tinted or highly textured
exposure can fail. An imitation of the checked sites or a different
sensor with identical geometry, packing, pedestal and green diagonal
can pass. A red/blue exchange alone is not identifiable from statistics.

## Paired measurements

All IDs here refer to raw.pixls.us CC0 samples. Compare the DNG raw
IFD dimensions, depth, CFA, levels and active rectangle. Independently
unpack the dump by reversing byte pairs, expanding bits and grouping by
sample depth. For registration, average each mosaic down to 640 by 480,
subtract the first percentile, clamp at zero and take the square root.
Use SIFT matches (ratio below 0.72) and a robust similarity fit. Each
listed fit is near unit scale with rotation within 1.3 degrees. Check
red/blue order by correlating registered (R - B) / (mean + 1) images
from the four separately resized CFA planes in the central 520 by 380
region. Exchanging red and blue negates the correlation.

Each line gives dimensions, dump/DNG, registration inliers and chroma
correlation. The first three layouts use 10 bits and black 31. The
remainder use 12 bits and black 127 except the last with black 511.

- 2888 × 2136 RGGB — 1271/1272, 260, 0.992
- 3152 × 2340 RGGB — 2390/2389, 625, 0.948
- 3736 × 2772 RGGB — 1981/1980, 252, 0.441
- 3720 × 2772 RGGB — 2813/2814, 648, 0.934
- 4104 × 3048 GBRG — 1267/1268, 300, 0.995
- 4168 × 3060 RGGB — 3295/3296, 306, 0.868
- 4176 × 3060 RGGB — 747/748, 885, 0.650 and 2026/2025, 427, 0.923
- 4704 × 3504 GBRG — 1269/1270, 221, 0.991 and 1273/1276, 266, 0.989
- 4784 × 3516 RGGB — 6985/6984, 1185, 0.866
- 5248 × 3920 RGGB — 2924/2923, 178, 0.879
- 5344 × 3950 RGGB — 2926/2925, 374, 0.941
- 5632 × 3710 RGGB — 1274/1275, 219, 0.994

Where DNG crops differ, use their intersection (including 2011 and
2918 for the 3152-wide layout). DNG 2814 declares the full frame
active. Both 2813 and 3170 show transitions at x=6 and y=12, consistent
with DNG 905. Use its rectangle. Extract the bzip2 archive around 2889
before probing.

No corresponding scene was established for 1359, 2664, 2881 or 3157.
The other bare byte, low-bit-first and shifted-word samples lacked
paired evidence. Scene colours by themselves cannot verify their CFA,
levels and raster direction. Leave these layouts out.

To repeat the metadata and full sensor hash checks, put the original
files named by numeric ID in a directory and run

    CRAFT_RAW_CHDK_DIR=/path/to/files cargo test -p craft-raw --test it paired_chdk -- --ignored

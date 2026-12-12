# Bare Bayer frames

The `headerless` feature decodes an exact sensor rectangle without a
container. A suffix such as CRW or CR2 says nothing about this layout.
There is no embedded JPEG, camera ID, as-shot balance, matrix or gravity
tag in these payloads. Return the stored raster in sensor order, with
the CFA anchored at the full frame origin. A portrait shot can still
need a user rotation. Leave camera and colour metadata empty.

## Recognition

Container signatures and TIFF take precedence. For a matching byte
count, check 96 patches of 64 × 4 sites, aligned to whole packing
groups on twelve pairs of row pairs. Compare differences two sites
apart along rows and columns against the spread of the patch means.
Require both axes to vary, a green response on the expected diagonal
and a smaller difference between the two green planes than between
red and blue. Sum over 16 cells before comparing diagonals to suppress
noise and scene detail. A scalar gradient alone can give a very small
diagonal difference. The green signal must also exceed 52% of the
total. At least four low-nibble values must occur (2813 has four
ordinary residues plus zero). Discard ambiguous matches.

The thresholds are conservative scene tests. Blank, very dark, strongly
tinted or highly textured frames can fail them. A bare array has no
authenticity marker. Another source emitting the same bytes or deliberately
imitating the sampled regions cannot be excluded. The full decoder
checks padding on every shifted word. The sparse plan requests complete
bands to avoid hundreds of small reads.

## Canon

For each raw.pixls.us CC0 ID below, compare the raw with the listed CC0
DNG references. Read the raw IFD dimensions, BitsPerSample, CFAPattern,
BlackLevel, WhiteLevel and ActiveArea. The raw size equals the uncompressed
strip byte count. Reversing each byte pair gives the same MSB-first bit
order as the DNG strip. Unpack across word boundaries. In row 2 at least
three quarters of sites must fall within 25% of the stated black. The
other edges were checked against the transition to image data.

- 1271 and 1765 use 2888 × 2136 as in 1272, 2909 and the expanded 5098.
- 2012, 2390, 4729, 5674 and the extracted 2889 use 3152 × 2340 as
  in 2011, 2389 and 2918. The chart in 4729 confirms the red/blue order.
- 2881 uses 3336 × 2480 as in 2882 and 3823.
- 1981 uses 3736 × 2772 as in 1980.
- 2813 and 3170 use 3720 × 2772 as in 2814 and 905. The measured
  image starts near column 6 and row 12 even though 2814 declares
  the entire frame active.
- 3157 uses 4080 × 3048 as in 3156.
- 1267 uses 4104 × 3048 as in 1268.
- 1359 uses 4160 × 3124 as in 1358. The reference's rotation is
  per exposure, so it cannot be transferred to the dump.
- 3295 uses 4168 × 3060 as in 3296.
- 747 and 2026 use 4176 × 3060 as in 748 and 2025.
- 2664 uses 4464 × 3276 as in 2128. Blue sky above green hills
  distinguishes GBRG from GRBG.
- 1269 and 1273 use 4704 × 3504 as in 1270 and 1276. Reference 4116
  has the same size but the opposite green diagonal.
- 6985 uses 4784 × 3516 as in 6984.
- 2924 uses 5248 × 3920 as in 2923 and 5222.
- 2926 uses 5344 × 3950 as in 2925.
- 1274 uses 5632 × 3710 as in 1275, with a higher pedestal of 511.

The first four layouts have 10-bit codes. The remainder use 12 bits.
Shared layouts use conservative common bounds where reference crops
differ. To check the raster direction independently, compare every
sixteenth row with the corresponding DNG scene. Correlations in stored
order include 0.856 for 1267/1268, 0.957 for 1273/1276, 0.990 for
1274/1275 and 0.922 for 2026/2025. Some references are other exposures
or other cameras sharing a layout. In those cases use the green diagonal,
border positions and scene landmarks with the reference tags.

2889 has a bzip2 archive around exactly 9,219,600 bytes. 4729 is the
same camera's bare format. Extract archives before probing. No 14-bit
bare capture was identified. A 14-bit DNG alone cannot verify one.

## Other CC0 measurements

Factor the sample count into even row lengths and compare same-colour
vertical neighbours to horizontal ones. Inspect the reconstructed
planes, both red/blue assignments and the scene in sensor order. These
frames have picture to the edges and no optical black strip. Black is
a nominal fallback based on dark tails and the intersection of the
dark red and blue responses with green. Whites use observed saturation
codes or the corresponding layout's range. They are not per-shot
calibrations. All have RGGB except the byte raster below.

- 737 and 738 (GIT2) have 12 bits shifted left four in little-endian
  words, at 4608 × 3456 and 4608 × 2592. The sky, tree canopy and
  coloured objects beside the driveway agree across both fields of view.
  778 (Yi) has the first size with a shift of two. Board markings,
  wiring and a blue display distinguish channel order. 987 (M20) is
  also 4608 × 3456 but packs 12 bits low end first into the second
  size. Blue sky sits above the buildings. All show a floor near 200
  and a plateau at 4094, with isolated outliers.
- 2167 and 4103 (Paralenz) have 3840 × 2160 words shifted two.
  The skyline in 2167 and the order of the colour chart patches
  in 4103 agree. 2167 approaches 200 and clips at 4094.
- 3110 (G3 Duo) has 4000 × 3000 words shifted four. Blue sky and
  a warm foreground finger reverse colour on exchanging red and blue.
  The low tail approaches zero and 83,642 sites reach 3947.
- 2199, 2200 and 2201 (SJ6) are low-end-first packed 12-bit frames
  of the same brown gate, plant pot and white building at three
  fields of view. All span 0 to 3839. Their widths are 4624, 4024
  and 3760. The second and third heights are 3036 and 2832.
- 2615 and 2629 (5000X) pack 4000 × 3000 12-bit sites low end first.
  The printed chart and the beach sky verify order. The first has a
  dark peak around 214 and clips at 4094. The second spans 0 to 3894.
  Sample every 64th row and require at least 16 values above 3894 or
  below 128 and none in the opposite tail. Reject ambiguous frames.
- 3130 (Xplorer V) packs 4320 × 3240 10-bit codes low end first.
  The red drone lights above the landscape would be blue if swapped.
  The measured endpoints are 0 and 1023.
- 6785 (ImB35mm) is a 4608 × 3328 GRBG byte raster. The strongest
  nearby same-colour row recurrence is at 9216 bytes. The red train
  nose and blue sky distinguish GRBG from GBRG. All 256 codes occur.

1716 and 1717 (GIT2P) show mostly foliage. The two green sites are
clear, but there is no reliable independent red/blue reference.
Leave both out, including 1717 which shares a byte count with 2199.

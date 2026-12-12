# Sigma X3F sensor data

The following layouts were measured from CC0 files on raw.pixls.us. The
identifiers below are repository file numbers. The compressed data yielded
the expected sample counts with less than a byte left per TRUE plane and
less than a 32-bit word left per format 6 row. No file names or model names
participate in dispatch.

## Consumption

The default x3f feature enables probe_info, decode and x3f::decode_native.
A header probe decompresses bounded calibration metadata but skips the
sensor entropy streams. The common RawImage has cpp = 3 and no CFA. Treat
these as interleaved linear camera channels in red, green, blue sensitivity
order. Use the active area, apply its relative crop, subtract each channel's
black, and apply the gains once. Skip demosaicing. The result still needs
a sensor colour transform.

For a developer doing its own spatial reconstruction, decode_native returns
all three native planes with their strides equal to their widths. Its info
describes the common grid. The Quattro red and green grids have half the
width and height of that grid. Standard decode replicates each lower sample
over its 2 by 2 footprint. The blue plane can include extra columns on the
right (6272 stored vs 5888 common on 1111 and 5540). Decode every stored
column to maintain predictor phase. Only the native API keeps the extra
columns. No samples are synthesized in the native API.

## Layout evidence

All integers below are little endian except entropy bits, read MSB first.
The final word points to SECd, with a count at byte 8 and twelve-byte
entries from byte 12 (offset, size, type). Entries need not be sorted.
IMA2 identifies SECi sections. Image types 1 and 3 carry sensor data.
Type 2 carries rendered previews. SECp uses UTF-16 property offsets in
code units. The large JPEG's Exif supplies camera identity when properties
are absent. Versions 2 and 3 have output width, height and rotation at
byte 28, version 4 at byte 40. All observed rotations were zero.

- 4462 (SD14), format 6. After the 28-byte image header come 1024 signed
  16-bit differences and 1024 code descriptors. The high five bits give
  the length and the low 27 bits give a right-aligned code. Zero descriptors
  are unused. The last height words are row offsets relative to the stream
  after the tables. Each row starts three predictors at zero. Signed dark
  readings reach -70. Adding 32768 preserves these in u16. Black uses that
  pedestal and white uses a fallback of 4095 above it. CAMF 2 remains opaque.
  The native API reports the Sunlight preset but no numeric gains or matrix.
  The centered active area follows the header and matches the preview.
- 1116 and 1863 (DP1 and SD15), 853, 855, 894, 1211, 3499, 4918 and
  5759 (Merrill), format 30. Three 16-bit predictors start at byte 28.
  At byte 36, each two-byte pair gives a length and left-aligned prefix
  for the difference category at that index. The additional bits follow
  ITU-T T.81 F.1.2.1. Three byte counts start at 64. Streams start at
  76 and each length rounds up to 16 bytes for locating the next stream.
  Each plane has four predictors indexed by row and column parity. The
  first two values predict vertically and subsequent values horizontally.
- 1111 and 5540 (format 35), 6756 (37), 2494 (39), Quattro.
  Three pairs of 16-bit dimensions precede the predictors. Prefixes start
  at 48, lengths at 84 and streams at 96. Version 4 header fields 31 to
  34 specify half-open crop edges within the active area. On 1111 these
  are 304, 0, 5120, 3616. The resulting 4816 by 3616 crop matches the JPEG
  and raises preview brightness correlation from 0.771 to 0.985.

## Calibration and limits

CAMF types 4 and 5 carry prefix pairs at 28 and a coded length at 56.
Type 4 uses the plane predictor on a rectangular grid. Each pair of 12-bit
values yields three bytes in high-to-low order. Type 5 accumulates byte
deltas from zero. The declared decoded byte count ends the records before
a coded trailer. CMb records have block-relative name and payload pointers.
CMbM describes a typed array with a dimension count and a data pointer.
ActiveImageArea and DarkShieldTop give inclusive edges.

RawOffset matches shield medians of 256 or 2048 on Quattro. Elsewhere
the decoder measures each plane in DarkShieldTop when available.
RawSaturationLevel provides per-channel white on 1116 and 1863.
Otherwise the code ceiling from ImageDepth is a fallback, not a measured
clipping point. The selected preset picks WBGain and CCMatrix records.
Daylight corresponds to Sunlight. CAMF 5 WhiteBalance = 1 coincides
with automatic WB in all four Exif records. DigitalISOGain multiplies
the gains before green normalization. On 2494 the recorded 4, 4, 2
reduces the mean absolute error in normalized midtone RGB against the
preview from 0.769 to 0.136 after the correction matrix.

The native correction is the recorded camera matrix. Its output primaries
are unknown, so it is not assigned to a DNG XYZ field. Spatial gain,
defect repair, nonlinear colour and tone processing are outside this reader.
Other CAMF 5 WB selections, nonzero rotations and older encodings remain
unverified. The decoder caps the expanded grid at 128 Mi samples and
decoded calibration at 8 MiB, in addition to caller sample limits.

## Reproduction

Place the fourteen CC0 files under their numeric ids in CRAFT_RAW_X3F_DIR
and run cargo test -p craft-raw --test it x3f_cc0 -- --ignored.
The hashes cover interleaved little-endian u16 data including masked edges.
They pin decoding, while the preview measurements independently check the
geometry and channel interpretation. Sampling every eighth active crop
pixel, subtracting black, applying WB and averaging into a 90 by 60 grid
gave correlations of 0.899 to 0.994 between the channel mean raised to
0.45 and JPEG mean brightness. On midtones, normalized red minus blue
correlated 0.646 to 0.985 after the recorded correction where available.
These scene comparisons cannot establish absolute colour accuracy.

## Bounds and representation checks

All 14 files have version 2 directories, sensor image sections and
calibration sections. Section versions are independent of the FOVb file
version. Some type 2 previews have a different section version. The
sensor reader checks the major version only for the structures it needs.

In the 13 readable calibration streams the CMbM name precedes the
descriptor and the array starts after all the 12-byte dimension entries.
Element widths measured from the array lengths are one byte for type 5,
two for 0 and 6 and four for 1, 2 and 3. Alignment can leave unused bytes
after the array. For instance WhiteBalance on all four Quattro files is
one type 5 element in four bytes of storage. The reader confines values
to the declared array and counts every CMb block towards the 8192 limit,
including skipped text and property blocks.

On 4462 the first and last 12 columns over the active row range have a
combined median of 32768 in every layer. Minima across the frame are
32698, 32741 and 32712. Subtracting the pedestal after conversion to
float preserves those negative differences. The common and native APIs
use the same units for levels and samples. Applying the pedestal to
explicit metadata levels is covered synthetically. The only available
format 6 sample has opaque calibration.

To check the Quattro footprint, reduce blue to 2 by 2 means and compare
horizontal differences with green, sampling every fourth lower-plane
site inside the active area with an eight-site margin. Try each blue
origin shift from -3 through +3 on both axes. Zero shift maximizes Pearson
correlation on 1111 (0.9925), 2494 (0.9928), 5540 (0.9556) and 6756
(0.9930). The extra columns on 1111 and 5540 contain varying values.
Keep them in the native plane and use the first 5888 columns for the
common grid.

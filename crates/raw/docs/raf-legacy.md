# RAF with a bare sensor block

The [FujiFilm RAF tag list](https://exiftool.org/TagNames/FujiFilm.html#RAF)
identifies the header records. The packing and coordinate transforms below
come from measurements on the CC0 raw.pixls.us files listed here.

## Storage

The big-endian offset and length at bytes 100 and 104 point directly to
16-bit words. The length equals twice the product of the two dimensions
in record 0x0100. Record 0x0121 describes the image before the default
crop at 0x0110 and 0x0111. Its presence and the absence of TIFF magic
distinguish these files from the raw-IFD family. Sensor decoding requires
a complete directory and non-overlapping blocks. The earliest block
bounds the header extensions even when the JPEG pointer is absent.

Most readouts carry 14-bit codes in little-endian words. The right-to-left
column readouts carry 12-bit codes in big-endian words. Some little-endian
files have out-of-range words in the masked border, so testing the maximum
code alone can give the wrong byte order. White comes from a saturation
plateau or the nominal code range. We interpret 0x4000 as black offsets
and 0x2ff0 as white balance gains in G, R, G, B order. All samples record
equal green offsets. For SuperCCD, if they differ, the decoder lifts the
lower green phase to the higher pedestal before interpolation and reports
that pedestal. It assigns the first green to sites that share their rising
diagonal with red. No sample confirms this assignment. The decoder retains
camera colour space. We did not identify a calibrated colour matrix.

The decoder uses the primary block. The S3 Pro, S5 Pro and S200EXR
samples also have secondary image data. Combining exposures is outside
this decode.

## Geometry

The S5500 (1769) and S200EXR (3425) samples have an ordinary RGGB grid.
For SuperCCD the vertical image and crop units are pairs of lines.
A stored row r and column k locate a site on a square grid of half-pitch
steps. Three readouts give the same diagonal lattice.

- S9500 (1373), S9600 (1642), S5200 (1970), S5000 (2726) and S7000
  (3495) use x = 2k + (r mod 2), y = r.
- S3 Pro (1964), S5 Pro (2634), S6500fd (3122), S100FS (4068) and
  S6000fd (5549) use x = k, y = 2r + (k mod 2).
- S2 Pro (3562) and DBP for GX680 (2574) use x = 2 rows − 1 − 2r −
  (y mod 2), y = band start + k. The S2 Pro has a single band. On the
  GX680 the stride and band size at bytes 112 and 116 are 1,376 and
  5,305,856 bytes. Eight successive bands each supply 688 picture rows.
  The resulting grid is 7,712 by 5,504 with a 7,648 by 5,408 active area.

The S3 Pro records the same 0x0130 order as the column readouts. Record
0x0120 gives half the margin around the 0x0121 image within the readout
frame, vertically in pairs of lines: 2 and 32 for the S3 Pro, 0 and 64 for
the S6500fd, S6000fd and S100FS, 16 and 48 for the S2 Pro and 16 and 16
for the GX680. When the image fits both the line frame and the column
frame, this record selects the frame. Without a match the file is not decoded.

Green occupies odd picture rows. On even rows red and blue alternate,
exchanging places every two rows. The two Bayer axes run along the
diagonals. For each missing component at an occupied site, weight its
neighbours by the inverse gradient along each ray. The sample twice
as far away measures the same colour as the centre, so the gradient
does not compare different channels. Near the boundary use the mean
of available neighbours. At empty sites combine horizontal and vertical
pairs, favouring the pair with less RGB variation. This preserves each
recorded component and avoids allocating the empty corners of a rotated bounding box. Consumers receive three
channels and no CFA for these files.

## Checks

For each of the 14 files, compare the active image with its embedded
JPEG in stored orientation. Reduce both to 160 by 120, subtract the
reported black offsets and apply the recorded gains to the raw channels.
For Bayer, take one sample per colour from each 2 by 2 cell before resizing.
Pearson correlation of log(1 + 50 × green / white) with JPEG green
ranged from 0.956 to 0.999. All 14 exceeded the horizontal, vertical and
combined flips. For the GX680 the scores were 0.964 for the stored
orientation and 0.165 for the strongest flip.
The normalized red-minus-blue signal correlated positively in all 14
(0.791 to 0.996). These checks establish orientation and colour phase.
They do not measure colour accuracy. The synthetic affine-plane test
checks the individual pixel offsets and transitions across bands.
A neutral step in both directions tests for alternating colour along
straight edges.

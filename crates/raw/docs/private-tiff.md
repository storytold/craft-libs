# Sensor images behind TIFF thumbnails

Sources are TIFF 6.0, Exif, ITU-T T.81 Annex H, the
[Canon maker-note tag names](https://exiftool.org/TagNames/Canon.html)
and measurements of three CC0 raw.pixls.us files. Run
`CRAFT_RAW_PRIVATE_TIFF_DIR=/path/to/files cargo test -p craft-raw --test it private_tiff`
with 1958.TIF, 3194.TIF and 2465.TIF in that directory. The test hashes the
whole stored array in little-endian u16 order, including margins.

## Canon lossless-JPEG TIFF

This is the earlier layout in the Canon TIFF reader (feature and format
family `cr2`). IFD0 is 288×192 RGB. The next IFD is also a thumbnail.
The Exif maker note is an IFD with absolute offsets. Its LONG 0081 points
directly to SOI. On 3194, tag 0082 (RawDataLength) actually holds the
absolute offset of the next JPEG, 9705965. Adding it to 0081 would run
past EOF. On 1958 the tag is absent. Bound the scan by that offset or
EOF and require its own EOI. The camera writes padding after EOI.

- 1958, EOS-1D. At 288912, SOF3 gives 2496×831, two 12-bit components.
  This yields 2496×1662 samples. Exif gives 2464×1648 at estimated (16,6).
- 3194, EOS-1Ds. At 289168, SOF3 gives 4082×1359 with the same coding.
  This yields 4082×2718 samples. Exif gives 4064×2704 at estimated (8,6).

Every scanline holds two full rows. Keep interleaved samples in order
and break the line halfway. Against IFD0, Pearson correlation between
box-reduced cell brightness raised to 0.45 and thumbnail brightness
is 0.961 and 0.937. Interpreting the components as separate rows gives
0.282 and 0.243. Log red/blue correlation is 0.886 and 0.876 for GRBG.
The other diagonal gives −0.047 and −0.051. Neither file tags the CFA.

All four borders contain image detail. Use the whole array as active,
then centre the Exif crop rounding the origin down to even coordinates.
With the Exif dimensions fixed, high-pass registration of the Bayer
planes to IFD0 on 1958 estimates (15.7,5.1). The 2032×1352 JPEG on 3194
gives (8.4,6.4). These are estimates, not tagged borders. No masked
pedestal or saturation plateau was evident. Use the zero black fallback
and the usual Canon plateau check with 12-bit full scale (4095 here).

Maker 00a4 (WhiteBalanceTable) contains 24 records of 24 SHORTs. The
first RGB triple is (829,512,700) and (807,512,632), respectively.
Normalizing by green gives red/blue gains 1.619/1.367 and 1.576/1.234.
On IFD0 pixels with channel spread below 6 and mean between 60 and 200,
median raw green/red and green/blue are 1.591/1.363 and 1.579/1.259.
The other record fields do not establish an XYZ calibration. Leave the
colour matrices absent so a host can apply its own camera profile.

## Kodak byte mosaic

On 2465 (EOS DCS 3) the reduced 160×128 gray IFD0 points through 014a
to a planar three-channel thumbnail and a 1280×1024 full-size gray
SubIFD. The latter holds one uncompressed strip of 1310720 bytes at
63488. The parent has the 256-entry SHORT GrayResponseCurve (0123).
Map each stored byte through this monotonically increasing table once.
Codes 0–21 map to zero and 255 maps to 7855, requiring 13 output bits.
Two columns at each edge have only codes 18–22, versus scene detail
immediately inside them. Exclude those columns from the active area.

For thumbnail pixel (x,y), red, green and blue are the original bytes
at offsets (3,4), (4,4) and (4,5) from (8x,8y). All 61440 values agree
exactly. This establishes GRBG, and the thumbnail contains no channel
gains. There is no KodakIFD neutral triple or identified colour matrix.
Leave those values unknown. In particular, averaging the scene would
turn the subject's colour into a white-balance adjustment.

The two layouts use their own structural tests. Other thumbnail shells
remain eligible for the existing fallback and other vendor readers.

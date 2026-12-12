# Kodak raw TIFF layouts

The `kodak` feature reports `RawFormat::KodakDcs` for these layouts. Detection uses make and strip structure. The measurements below come from the CC0 raw.pixls.us files listed in the [corpus test](../tests/it/kodak_corpus.rs).

* DCS520C (2573) carries a two-component lossless JPEG and a TIFF response curve.
* DCR (1347, 2319, 2635, 2970, 5138) carries compression 65000 in a CFA strip. Each group of up to 256 columns restarts two predictors. The difference widths and the rounded payload length account for every byte between consecutive directory boundaries. The Kodak IFD maps predicted codes to 12-bit linear values and supplies the crop and neutral.
* Packed KDC (2339, 2345, 2969, 3482) carries a full JPEG and a separate MSB-first sensor raster. Private directory offsets advance by exactly 16 rows at 12 bits per pixel. The vendor IFD supplies the sensor and output sizes. The default crop centres the output within the raster. Registration against the JPEG can differ by a few pixels.
* DC120 KDC (2338) stores a byte per sample. The four row phases and their progression come from measuring circular displacements between rows. The 848 by 976 mosaic retains non-square pixels. Apply the crop and pixel aspect to obtain 820 by 615 square pixels.

For DCR and KDC, black defaults to zero. DCR white comes from the response curve. Packed KDC uses the shared white estimate. DC120 uses the byte ceiling. White balance uses a neutral triple for DCR and gain triples for KDC. The colour transform assumes the near-unit-sum vendor matrices map balanced RGB to ROMM RGB primaries for packed KDC and sRGB primaries for DCR and DC120. On 2339, 2969 and 3482, treating the packed KDC matrix as ROMM RGB lowered the mean absolute difference from the JPEG in RGB divided by per-pixel channel mean (midtones, approximate 2.2 display gamma). It is approximate. The previews provide a framing and appearance check, not a calibrated colour reference. The monochrome P712 preview cannot verify chroma.

To repeat the optional test, put the unmodified CC0 files in a directory with just the raw.pixls.us ID as each filename and run

    CRAFT_RAW_KODAK_DIR=/path/to/files cargo test -p craft-raw kodak_cc0 -- --ignored

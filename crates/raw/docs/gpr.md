# GoPro GPR (VC-5)

A GPR is a DNG whose raw image is one tile of `Compression` 9: a VC-5 (SMPTE ST 2073) wavelet stream.
`src/dng.rs` reads the container and `src/vc5.rs` the stream; both are part of the `dng` feature.

## Where the decoder comes from

This is a port under licence, not a clean-room derivation.

- **Stream syntax, codebook 17, companding, dequantization, the 2/6 inverse wavelet, the log curve and the Bayer
  repacking:** GoPro's GPR SDK, <https://github.com/gopro/gpr>, `source/lib/vc5_common` and
  `source/lib/vc5_decoder`, Copyright 2018 GoPro Inc., Apache-2.0 or MIT at your option (`NOTICE`).
- **The codebook check:** `tests/data/gpr-table17.inc` is the SDK's `table17.inc` at revision
  `446c736a38fb14f51343605c0780d347dc602f89`, unmodified (`ATTRIBUTION.md`).
- **Written here:** the split into bands by chunk size, the parallel decode, and an error wherever the stream is
  malformed.
- No other raw decoder's source was consulted, and no GPL, LGPL or AGPL source.

The code moved here from [LightCraft #2787](https://github.com/storytold/lightcraft/pull/2787).

## What decodes

The two layouts the SDK writes: RGGB at 14 bits and GBRG at 12 bits. Any other `CFAPattern`, a lowpass precision
above 16 bits, and a prescale table that changes within the stream are reported as unsupported.
So is an IFD that declares another raster than the codec makes: several samples per pixel, no CFA, floating-point or
under 12-bit samples, or interleaved rows or columns. `RawImage::bits` is the codec's depth, not `BitsPerSample` (16 in
GoPro's files).

Only the pixels are refused: `probe_info` still describes such a file from its headers, where it would any DNG. A
`CFAPattern` that isn't a 2 × 2 cell is corrupt, and fails both.

## Checks on real files

`docs/gpr-corpus.sha256` pins one CC0 file each from the HERO5 to HERO11 Black and the FUSION. Save them under the
listed names in a directory's `raw/` folder, then:

```sh
CRAFT_RAW_GPR_CORPUS=/path/to/that/directory cargo test -p craft-raw --test it gopro_gpr_bodies_decode -- --nocapture
```

The test checks each file's identity, dimensions, layout and white level, that the header probe agrees with the
decode, and that the two green sites of each cell agree across the image. The sample hashes pin this decoder's
output against regressions; they were not produced by GoPro's SDK. Without the variable the test prints that it was
skipped.

## Left to apps

Adding `gpr` to the extensions an app imports. `probe` already reports a GPR as `RawFormat::Dng`.

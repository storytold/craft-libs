# Sony decoder check for storytold/lightcraft#535

[Per-file measurements](sony-535.tsv) use raw.pixls.us repository IDs
and only files individually listed as CC0, verified against the source
SHA-256. The baseline is craft-libs 2276bff63e69bba1394a90f840d1466b6b3eeeeb.
There were 198 Sony files (99 different camera names). Omit 2346 (A100)
and 2053, 2271, 2448, 2497, 2730 and 5346 (type 3), covered by separate
work. This leaves 191 Sony files across 92 bodies, including R1 SR2 and
[F828 SRF](sony-srf.md). The 192nd row is a control, the Lunar ARW.

## Reading the evidence

- Stored size includes the borders. Crop is x,y,width,height in absolute
  sensor coordinates. Layout describes the decoder output. The F828 has
  four input filters and the 19 lossless M/S files store subsampled linear
  YCbCr. Both produce RGB.
- Black and white describe that output. Capture gains are green-relative.
  Independently read the SR2 directory following IFD0 tag 50740 and
  private tags 0x7200, 0x7201 and 0x7221. Compare 0x7313 (R,G,G,B)
  or 0x7303 (G,R,B,G) against the decoder, dividing by mean green.
  Compare 0x7310 or 0x7300 against mean black after scaling. A900
  packed samples use a quarter of the 14-bit black. ARW6 uses twice
  that scale. Lossless M/S adds 512 to the reference black and already
  includes white balance, so check balanced_with and apply unity gains.
  All 191 baseline successes agree to within 0.001 in gain and exactly
  on the scaled black. SRF uses its own settings directory.
- Average the cropped image into a 96 × 72 grid, accumulating CFA phases
  separately and averaging green phases. Subtract black, multiply by
  the reported gains, compare with a box reduction of the embedded JPEG.
  Green correlation is Pearson correlation between square-root linear
  green (floored at zero) and JPEG green. For R/G and B/G take medians
  over cells with all JPEG channels strictly between 60 and 220, spread
  under 9 and all balanced linear channels above 60. A dash means ten
  or fewer such cells. For SRF use the independently reconstructed RGB.
  This coarse check does not compensate lens distortion, registration,
  tone or camera colour processing. It cannot establish colour accuracy.
- The largest blue ratio excursions occur on 783, 4830, 4915, 6866 and
  6869. Their gains agree with the camera's private records. The JPEG
  measurements alone give no reason to override those records. The
  reported horizontal crop discrepancy on the A7R III/IV family remains
  in this baseline and is addressed separately by craft-libs #2126.
- Timings cover decode alone on the 19 M/S files. Use four Rayon workers,
  opt-level 3 for craft-raw, read files before starting the clock and
  exclude hashing. Each row gives median milliseconds over three runs
  per build. Total times for one pass were 7400, 7474, 7639 ms before
  parallel row conversion and 4067, 3945, 3915 ms afterwards. Wall times
  vary with host load.
- Hash the full returned buffer as little-endian u16 samples in storage
  order, including all three channels for RGB. All previously decoded
  buffers matched. Separately hash the debug output of the image with
  the sample vector cleared and of probe_info, using the same toolchain
  for both builds. Both sets matched and probe_info equalled full frame
  info on all files. The SRF previously returned an unsupported error.

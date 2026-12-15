# HAM6 generated-fixture verification

## Evidence correction — 2026-12-12

The earlier version of this record cited three images from the VahlenkampArt
archive, whose custom terms restrict sale. Those inputs do not meet the sample
categories in `docs/clean-room.md`, and no maintainer approval is recorded.
Their historical comparison and desktop results are withdrawn as acceptance
and clean-room evidence. Not distributing the artwork did not establish its
eligibility. The prior record remains in Git history at `fb2691f9dbbf`; neither
the artwork nor its decoded output is included here.

This replacement uses only the five original generated fixtures in this
directory, licensed MIT OR Apache-2.0 and attributed in `ATTRIBUTION.md`.
These are synthetic specification checks, not historical-file or native desktop
verification. Historical compatibility with eligible inputs remains unverified
by this record. No decoder, fixture or expected-pixel bytes were changed.

## Fresh independent RGB check — 2026-12-12

The original `generate.py` was copied to a separate directory and run with
`python -I generate.py`. Its manifest and all ten binary input/expected files
were byte-identical to the committed files. The source files remained unchanged.
The manifest pins the inputs, literal expected colors, dimensions and SHA-256
hashes. The fixture README explains their coverage and public specifications.

Each generated input was decoded by an external FFmpeg process:

```sh
ffmpeg -hide_banner -loglevel error -nostdin -y -i INPUT.iff -frames:v 1 -f rawvideo -pix_fmt rgb24 OUTPUT.rgb
```

For the two RGBA expectations, the check requested `rgba` instead, compared
RGB separately and recorded alpha differences. Every process exited 0.
No FFmpeg source was read; the binary was not linked, bundled or distributed.

Reference: FFmpeg `n8.1.1-7-g3728de467d-20260519`.
Executable SHA-256:
`958aeaa0ea3e74e5e273157e6f045c94804bb72913261d8ef6c3d772743d13df`.

| Original generated input | Pixels | Different RGB bytes | Alpha reference |
| --- | ---: | ---: | --- |
| `ham6-stored.iff` | 68 | 0 | Not applicable |
| `ham6-byterun1.iff` | 68 | 0 | Not applicable |
| `ham6-mask.iff` | 68 | 0 | 16 alpha bytes differ |
| `ham6-transparent.iff` | 68 | 0 | 1 alpha byte differs |
| `ham6-demo.iff` | 3,332 | 0 | Not applicable |
| Total | 3,604 | 0 | Alpha agreement is not claimed |

FFmpeg emits opaque alpha for the mask and transparent-code cases. Consequently,
the full-RGBA check fails for those two files; only their RGB check passes.
The committed literal expectations and codec integration tests cover alpha
according to BMHD semantics. They are not an independent alpha-renderer result.

The existing filtered codec run below passed on 2026-12-12: 55 passed, zero
failed or ignored, 637 filtered out. This includes HAM6, HAM8 and DRNG
regressions; the substring filter also selects some TIFF tests.

```sh
cargo test -p craft-image-codecs --no-default-features --features iff --test it iff_ --locked --offline
```

## Limits

This record does not establish eligible historical recovery, normal File > Open,
physical Amiga output, gamma or pixel-aspect behavior, metadata preservation,
full application integration or released support. Generated comparisons do not
replace those separate verification tasks.

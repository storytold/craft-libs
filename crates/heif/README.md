# craft-heif

An optional HEIF / HEIC decoder and writer for iPhone and Mac photos, shared by LightCraft and PhotoCraft. It was moved from
LightCraft's `lightcraft-heif`. [`heic-rs`](https://github.com/tbraun96/heic-rs)
(pure Rust, no `unsafe`, MIT OR Apache-2.0, written from the H.265 / HEIF specifications) reads the
container and reconstructs the HEVC pictures; this crate turns them into 16-bit RGB itself so the
result matches libheif to within one code value:

- the colour description is the item's `colr nclx` (or its first tile's), else the HEVC VUI
  (iPhones: full range), else the H.265 defaults; an unspecified matrix is BT.601. heic-rs alone
  assumes BT.709 limited range, about 8 code values off on every iPhone photo;
- chroma is upsampled by nearest neighbour, or centred bilinear when a `clap` starts on an odd
  pixel, as libheif does;
- `imir` axis 0 flips top and bottom, as libheif writes and reads it (heic-rs names it the other way);
- a grid's ICC profile may sit on its tiles.

Single pictures and grid-tiled photos, 4:2:0 and monochrome, 8- to 10-bit, alpha auxiliary images
(other auxiliary images — HDR gain maps, depth — are ignored), the container's rotation/mirror/crop,
ICC, EXIF and XMP, and the file's thumbnail item. 4:2:2 and 4:4:4 (Canon/Sony "HIF") are refused
with `Error::Unsupported`: heic-rs 0.1.1 loses sync on them.

A `clap` that is below one pixel on a side, or that reaches outside the image after it is rounded to
whole pixels, crops nothing; the other transforms still apply. A photo whose `clap` has a zero
denominator is `Error::Malformed`, and a thumbnail with one is passed over.

```rust
let info = craft_heif::probe(&bytes)?;           // size, depth, alpha: check limits first
let img = craft_heif::decode(&bytes, &craft_heif::Options::default())?;
// img.width, img.height, img.has_alpha, img.bit_depth, img.data (RGB/RGBA u16), img.colour, img.icc, img.exif, img.xmp
let raw = craft_heif::decode_ne_bytes(&bytes, &Default::default())?; // raw.data: two bytes a sample, native order
let thumb = craft_heif::decode_thumbnail(&bytes, 256, &Default::default())?; // Option<Decoded>
let (exif, xmp) = craft_heif::read_metadata(&bytes)?;  // no picture decoded: for cataloguing
```

Chroma is upsampled like libheif by default.
`craft_heif::Options { chroma: craft_heif::Chroma::Apple, ..Default::default() }` matches Apple's
decoder (and so Photoshop on macOS) instead; the two differ only next to sharp colour edges, where
Apple's blends the neighbouring column and, for 4:2:0, the neighbouring row.

Errors are `Error::Unsupported` (image sequences, overlays, 4:2:2/4:4:4, …), `Error::Limit` or
`Error::Malformed`. It never panics: every call into heic-rs runs under `catch_unwind`, and a panic
inside it (PhotoCraft's fuzzing found two in 0.1.1) becomes `Error::Malformed`.

## Writing

```rust
use craft_heif::encode::{Colour, Depth, EncodeOptions, Pixels, encode};
let mut options = EncodeOptions::new(85, Colour::Icc(&profile)); // or Colour::Cicp { primaries: 1, transfer: 13 }
options.depth = Depth::Ten;
let heic = encode(width, height, Pixels::Rgb16(&rgb), &options)?;
```

`craft-video`'s HEVC encoder codes the picture as 512 × 512 tiles in parallel, 8- or 10-bit 4:2:0, full range with the
BT.601 matrix. An odd size is written a pixel larger with a `clap` crop. `options.thumbnail = 320` adds a thumbnail item. An HDR gain map (ISO 21496-1), as
`craft_gainmap::compute` measures it, goes in `options.gain_map = Some(GainMap::new(&map, &meta))`: the picture stays
the primary image, and a tone map item (`tmap`) joins it with the map for readers that know gain maps. This crate's
decoder shows the picture alone, and its limits on a file's tables (4,096 tiles, 64 KiB of item locations) refuse one
of about a gigapixel. No alpha yet.

Features: `encode` adds the writer. `decode` (default) is the decoder above. `metadata` adds `craft_heif::items`, which reads
the `Exif` and XMP items from the box structure alone (`pitm`, `iinf`, `iref`, `iloc`, `idat`),
without heic-rs:

- `items::read` returns the photo's own EXIF and XMP: the items `cdsc` ties to the primary image or
  to an image it is made from (`dimg`: grid tiles, `iden`, `iovl`, `tmap`), else those tied to no
  image. A thumbnail's or depth map's metadata is not the photo's. The first XMP packet that is valid
  UTF-8 wins. When none is valid, `items::read` returns the first one with replacement characters, and
  the decoder's `read_metadata` returns no XMP.
- `items::scan` returns every EXIF and XMP item, whichever image it describes, and says when it
  can't be sure it saw them all: `Scan::complete` is false for an incomplete or damaged item
  catalog, and an item whose bytes can't be read comes back as `Unreadable`. An app that must
  prove a file has no location (before an export that removes it) refuses when unsure.
- `items::exif_tiff` finds the TIFF stream in an `Exif` item, with or without a correct offset
  field or an `Exif\0\0` prefix.

The reader walks at most 65,536 boxes and walks `iloc` once. It gathers at most 16 MiB per item,
and a scan gathers at most 64 MiB in all. A build with
`default-features = false, features = ["metadata"]` has no heic-rs dependency, and its
`read_metadata` is `items::read`. With both features, a test checks that the two readers agree.

Feature `test-support` exposes `craft_heif::testdata`: lossless synthetic HEIF files (PCM-coded
32 × 32 HEVC pictures, grids, every property above) for the tests of the crates above. The
feature's former name, `testdata`, still turns it on until every crate that enables it uses
`test-support`.

## Why it is a separate, optional crate

- **A young decoder.** heic-rs is new and has a single maintainer. It is pinned exactly
  in the workspace's `Cargo.toml`; moving the pin is a reviewed change (re-run the crate tests and
  each app's HEIF tests, e.g. `cargo test -p lightcraft-codecs --features heif`). The other permissive candidates were
  rejected: heif-oxide's HEVC decoder (rust_h265) follows FFmpeg's (LGPL) code structure, and
  gamut-heic has no HEVC decoder of its own.
- **HEVC patents are a distributor's call.** Apps use this crate only behind a non-default
  `heif` feature, which their release packages enable. Without it, HEIC files are still
  recognised, and opening one gives a clear "HEIC/HEIF support isn't included in this build" error.

The decoder depends on no other Craft crate; the writer uses `craft-video` and `craft-gainmap`.

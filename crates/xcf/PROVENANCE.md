# XCF reader provenance

## Migration history

The enhanced reader began in PhotoCraft. The original
[#7098](https://github.com/storytold/photocraft/pull/7098) was closed and
[superseded by a six-part stack](https://github.com/storytold/photocraft/pull/7098#issuecomment-6603177553):
[#11009](https://github.com/storytold/photocraft/pull/11009) and
[#11029](https://github.com/storytold/photocraft/pull/11029) through
[#11033](https://github.com/storytold/photocraft/pull/11033). Part 2 held the
enhanced decoder before the split between shared parsing and app conversion.
The original shared reader itself had already landed separately in
[craft-libs #960](https://github.com/storytold/craft-libs/pull/960).

## Wrapper references and dependency notices

The wrapper code in `src/transport.rs` and `src/transport/xz.rs` can be reviewed
against these public format descriptions:

- [RFC 1952, gzip format version 4.3 (May 1996)](https://www.rfc-editor.org/rfc/rfc1952),
  sections 2.2 and 2.3: members, header fields and trailers.
- [XZ format version 1.2.1 (2024-04-08)](https://tukaani.org/xz/xz-file-format-1.2.1.txt),
  sections 2.1.2 and 2.2: footer and stream padding; sections 3.1.3 and 3.1.4:
  compressed and uncompressed data sizes; section 4.3: comparing the decoded
  block size pairs with the Index using constant memory; section 5.3.1: LZMA2.

Retained review records show that XZ format 1.2.1 was opened while reviewing
PhotoCraft #11029, including the block header, LZMA2 framing and the
constant-memory Index comparison. The shared validator carries the same
block walk and Index comparison forward from the
[PhotoCraft validator](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/transport/xz.rs)
into [the transport extraction](https://github.com/storytold/craft-libs/commit/f9a63fc4b70d02ce7a04bf8a9059ccaa6783df74).
The earlier dependency qualification also checked the pinned Rust decoder
packages and their APIs. RFC 1952 is a public review reference for gzip.
The retained records establish those sources and checks. They are incomplete
as a record of all sources consulted during the original implementation.

The PhotoCraft review records also contain an excerpt from GIMP 3.2.0
`app/xcf/xcf-load.c` from a lookup about tile-offset comparisons. That is
implementation source and falls outside the project's clean-room standard.
The lookup records source exposure. It does not establish that code was
copied or which parts of the shared tile logic were influenced.

The wrapper change set excludes the proposed boundary change for tiles stored
before their level table and the test specific to that change. It adds transport
handling and leaves the tile decoder and its existing tests as on the base branch.
The precision visitor in #3247 drops the historical framing change as well.
It takes the wrapper-only revision from [#3246](https://github.com/storytold/craft-libs/pull/3246)
and depends on the independent [#7169](https://github.com/storytold/craft-libs/pull/7169)
reader at `4128a394ff57`. The existing pixel decoder and the visitor both use
that reader's validated ranges. The visitor handles the empty-level sentinel
before requesting ranges. It has no separate pre-table boundary calculation.

This is an author decision to withdraw the disputed implementation. The exposure
record above remains part of the history. Review and acceptance of the independent
replacement belong to #7169. No maintainer approval is implied.

### Tile reader review history

The repository dates establish the order of the changes. They do not date
the earlier source lookup or establish who saw the returned excerpt.

| Date | Evidence |
| --- | --- |
| 2026-11-24 | [Tile-table and zlib validation](https://github.com/storytold/craft-libs/commit/ec10899f3b063b24d4c2813eba042df3e684ed0f) and the [separate pre-table limit](https://github.com/storytold/craft-libs/commit/ab58852f39afa7a2054f9b893dfe368bcef634e2) were committed separately. |
| 2026-12-06 | [The individual merge of #3196](https://github.com/storytold/craft-libs/commit/ae5f0476f929560e3296caaa65b631e9125f9e31) carried the validation change. It did not add the pre-table limit. |
| 2026-12-07 | [The source history was recorded](https://github.com/storytold/craft-libs/commit/9ff47662029730ac5fa6528f188308030190bdfb). This date describes the disclosure only. |
| 2026-12-09 | [The wrapper branch withdrew the pre-table limit](https://github.com/storytold/craft-libs/commit/b47e7d18265e3dcc38da7d2cc7b4ffeeca4fe6c5). [The replacement framing proposal](https://github.com/storytold/craft-libs/commit/4128a394ff575aa9c68f7fa5b9038a391fcdecaa) is a separate review. |

For [reader acceptance](https://github.com/storytold/craft-libs/issues/7416),
record any available dates and authorship evidence for the lookup and later
work on the same logic. If that evidence is unavailable, assess the
replacement independently of the old implementation. A successful test
does not establish independent authorship. No maintainer ruling is recorded
here.

See the [independent zlib implementation and framing review](clean-room/tile-decoding.md)
for the replacement decoder, its bounds and the scope of the review.

The existing transport test module records its small framing fixtures as original
work from public format descriptions and identifies its minimal XCF compressed
with liblzma as generated test data. This follow-up preserves those declarations
without claiming to have witnessed the original generation.

The pinned published packages were inspected for licence and notice files:

- `crabz2` 0.7.0: `Cargo.toml` declares MIT; `LICENSE-MIT` contains the
  copyright notice for John Murray (2026).
- `lzma-rust2` 0.23.0: `Cargo.toml` declares Apache-2.0; `LICENSE` contains
  that licence.

Neither package contains a separate NOTICE file. `ATTRIBUTION.md` and `NOTICE`
record both unmodified dependencies. The existing root `LICENSE-MIT` and
`LICENSE-APACHE` retain the applicable licence terms; the dependency-specific MIT
copyright is retained in `NOTICE`. This package licence check is not an audit of
third-party implementation provenance.

## Precision visitor: evidence and compatibility policies

### Transfer disposition and public API replay

The supported extension is **only XCF 12, code 675**. Do not generalize
to another precision or version. The legacy `Precision` record cannot
distinguish that perceptual format from code 650. Both yield normalized
F32 samples without a colour conversion. Use `Xcf::source_precision().transfer`
for image colour. Treat mask and channel interpretation separately.

To cross-check the original GIMP 3.2.6 files, we verified the seven inputs
below against the [pinned SHA-256 manifest](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/SHA256SUMS)
and reopened each with the stock Windows GIMP 3.2.4 console, SHA-256
`8dbb5502c69d63456ab53dc43b5c9baa8e435808a9fcad47d44c44a5e82fa3d4`.
The [corpus](https://github.com/storytold/photocraft-corpus/tree/c08e9b5af6d2d222d8c76582e9549b434fd5932c#gimp-gimp-xcf-oracles)
credits original procedural inputs under MIT OR Apache-2.0. No assets were
imported. These are finite black-box observations, outside the test fixtures.

In an isolated profile, run `python-fu-eval` with
`-n -i -s --no-data --no-fonts --quit`. For each `gimp/<stem>.xcf` call
`Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, Gio.File.new_for_path(path))`.
Record `image.get_precision().value_nick` and
`Babl.get_name(drawable.get_format())` for each layer, its non-null mask,
saved channels and the selection. Delete the image without saving.
Two initial attempts failed on the first gray file because the buffer
lacked `get_format` and the format object lacked a bound `get_name`.
The corrected run and its repeat agreed. Profile suffixes are omitted.

| Stem | Image precision | Observed drawable formats |
| --- | --- | --- |
| profile-original-gray-linear | float-linear | YA float |
| profile-original-gray-perceptual | float-perceptual | Y~A float |
| profile-original-rgb-linear | float-linear | RGBA float |
| profile-original-rgb-perceptual | float-perceptual | R~G~B~A float |
| channel | u8-non-linear | saved channel and selection Y' u8 |
| mask | u8-non-linear | both layer masks and selection Y u8 |
| effect-brightness-contrast-owner | u8-non-linear | layer R'G'B'A u8, selection Y' u8 |

For the first four files the 9 by 5 layers decoded with matching Rust
`source_precision` labels and unchanged initial sample values. The
selection format varied even between U8 files with the same precision
word 150. The public filter object exposed no mask getter in this run.
Neither selection nor layer-mask observations establish effect-mask
transfer. No role-based conversion follows from this check. Historical
authorship remains a separate question from this corroboration.


The precision visitor was extracted from the PhotoCraft part 2 work. The
[pre-migration sample reader](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/samples.rs)
and the [shared visitor commit](https://github.com/storytold/craft-libs/commit/5c3fa27eee15210f55ac4863cd396aea13622042)
document that lineage. The migration research cites the public XCF format
description and the existing project readers. The retained records do not
identify an original source for the full perceptual precision mapping.

The public [XCF format description](https://developer.gimp.org/core/standards/xcf/)
provides the baseline precision table and documents the high-depth sample-order
warning for versions 7 through 11 in its Tile data organization section.

The December 11, 2026 boundary and attachment checks use the same public
description of color, floating selections, hierarchies and levels. A grayscale
selection with alpha can target a channel or mask in an RGB image. The hierarchy
pointer list includes a zero terminator even when dummy levels are unused.
The 32-level scan limit is a reader policy. These checks use original synthetic
fixtures and do not rely on another reader's implementation.

The visitor also exposes a caller choice for versions 4 through 6. This is this
reader's conservative compatibility policy for development formats, not a claim
that the public spec documents a byte-order defect in those versions. The
default remains big-endian; only an explicit option changes it, and
`RequireExplicit` asks the caller to decide. Structural words remain big-endian.

The public [Gimp.Precision API documentation (API 3.0)](https://developer.gimp.org/api/3.0/libgimp/enum.Precision.html)
names perceptual integer, half, float and double representations. It does not
establish the XCF numeric mapping or its version boundary.

The [PhotoCraft XCF corpus](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/README.md#gimp-gimp-xcf-oracles)
attributes its original procedural assets to PhotoCraft contributors under
MIT OR Apache-2.0. The files below were added by
[photocraft-corpus #9](https://github.com/storytold/photocraft-corpus/pull/9).
At the pinned revision, the big-endian precision word at byte 26 gives:

| GIMP 3.2.6 corpus fixtures | XCF version | Precision word |
| --- | --- | --- |
| `profile-original-rgb-perceptual.xcf`, `profile-original-gray-perceptual.xcf` | 12 | 675 |
| `profile-original-rgb-linear.xcf`, `profile-original-gray-linear.xcf` | 12 | 600 |

The corpus describes these as float samples and records native-byte checks
before save and after reopen. This supports 675 for perceptual F32 in XCF 12.
The reader accepts that exact version and code pair only. It rejects the
unverified codes 175, 275, 375, 575 and 775, and rejects 675 in other
precision-bearing versions. It does not infer transfer from a numeric suffix.
The synthetic tests check this support boundary and do not establish file-format facts.

`SourceDrawable.precision` currently reports the image header's storage and
transfer metadata for every drawable, including masks and channels. The visitor
returns stored samples without applying a curve. Consumers must distinguish
image colour from mask/channel coverage by drawable context; the reported image
transfer is not evidence that a mask or channel needs that colour transform.

The wrapper suffixes in `Wrapper::from_name` are optional reader hints, not
recognition evidence or a claim that they are specified by the XCF layout:
`.xcf.gz`/`.xcfgz`, `.xcf.bz2`/`.xcfbz2`, and `.xcf.xz`/`.xcfxz`. Recognition
checks the wrapper bytes and decoded XCF signature. RFC 1952 section 2.2
describes concatenated gzip members. This reader additionally accepts terminal
zero padding for gzip and rejects other trailing data; that is an explicit
compatibility policy, not a requirement attributed to the XCF specification.
XZ concatenation and stream padding are described in XZ format sections 2.1
and 2.2. The bzip2 and XZ complete-read policies and bounded provisional probes
are part of the reader API, separate from filename hints.

Earlier crate documentation claimed evidence from files written by GIMP 3.2.
This follow-up has no retained record identifying those files, their maker,
ownership, release licence or the observations supporting the precision facts
above. It therefore does not repeat that claim as verified. The original-file
provenance and original-author reading declaration remain outstanding.

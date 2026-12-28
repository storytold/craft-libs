# craft-xcf

Reads GIMP XCF images, including gzip, bzip2 and XZ wrappers. The
[XCF specification](https://developer.gimp.org/core/standards/xcf/) describes the
image layout. [PROVENANCE.md](PROVENANCE.md) lists the wrapper references,
dependency notices and the evidence for precision, text and sample handling.

The bzip2 wrapper uses crabz2 0.7.0, which rejects legacy randomized bzip2
blocks. XCF files wrapped in a bzip2 stream containing those blocks cannot
be opened by this reader.

See the [framing and zlib implementation record](clean-room/tile-decoding.md)
for tile validation evidence and scope.

- `is_xcf`, `is_gzipped_xcf`, `gunzip`: recognise a file and inflate a compressed one.
- `transport::probe` and `probe_prefix`: recognise XCF from a bounded prefix.
  If a recognized wrapper fails during recognition, `probe` reports the error.
  Without a hint, `probe_prefix` retains early errors alongside partial bytes
  for callers that also recognize other formats. A valid unrelated payload
  remains unclaimed unless the caller requests strict recognition.
  `Source::read` completes wrapper validation and returns the decoded XCF bytes.
- `Xcf::parse`: the header, the image properties and every layer structure, as an `Image`:
  version, canvas, base type, `Precision`, `Compression`, colormap, resolution, guides, the ICC
  profile and comment parasites, the path count, and each `Layer` with its properties as GIMP
  wrote them (mode, opacity, offsets, locks, colour tag, composite mode and spaces, group flag,
  item path, text / vector / link flags, effect count). No pixel is decoded.
- `Xcf::layer_pixels`, `Xcf::layer_mask`, `Xcf::channel`: one drawable's pixels as normalised
  `f32` samples (`Pixels`), from uncompressed, RLE or zlib tiles at every precision (8, 16 and
  32-bit integer; 16, 32 and 64-bit float). Indexed pixels are expanded through the colormap.
  Each call takes its samples from a byte budget the caller owns, and a `keep_going` callback.
- `Image::tree`: the layers arranged by their item paths, with the ones whose path leads nowhere
  or nests too deep reported.

The reader repairs what GIMP writes wrongly: the length words of `PROP_COLORMAP`,
`PROP_USER_UNIT` and `PROP_LINK_LAYER` are measured, not trusted.

Layer modes, colour tags and composite settings stay numbers: their application meaning
is not decided here. There is no writer, layer-effect evaluator or native text layout.

## Optional source records

- `transport::probe` and `probe_prefix` return bounded provisional evidence;
  `Source::read` finishes wrapper validation. Suffixes are optional hints.
- `samples` visitors expose original tile-sized samples and byte-order choices
  without applying a colour profile or transfer curve. The precision describes
  the image header. Masks, channels and floating selections set `transfer_is_assumed`.
  In RGB and indexed images, a gray-alpha layer must be the first layer and
  point to a channel or another layer's mask as its floating attachment.
  For partial recovery, call `Xcf::parse_salvaging_attachments` and check
  `unresolved_floating_layers()` for zero-based indices. The recovery path
  checks same-model floating targets too. Affected layers keep their floating
  flag and bounded raw properties. Their pixel and mask reads fail before
  spending pixel budget. Healthy layers remain readable. Truncated layer
  records still fail during parsing. The parser reads channel pointers up
  front, so a truncated channel record can go undetected until a caller
  reads that channel. The default parser has no recovery mode.
  Matching a pointer alone does not establish the transfer curve.
  Only `Xcf::parse_with_source_precision` accepts version 12 code 675
  (perceptual float). Use `source_precision().transfer` for colour interpretation.
  `Precision::from_header`, `Xcf::parse` and `Xcf::parse_with` reject this precision.
  See `PROVENANCE.md`.
- `Xcf::image_properties`, `layer_properties` and `channel_properties` expose
  ordered property records; `records::parasites` preserves parasite names, flags
  and payload bytes. `records::metadata` provides typed metadata with source
  evidence and explicit partial-scan diagnostics.
- `Xcf::paths` and `records::paths` expose bounded legacy/vector/standalone source
  path geometry, not native paint or shape policy.
  In version 18 and later, a zero terminator protects the complete pointer
  table from tile reads. Without it, both pixel readers reserve the initial
  slots whose targets are distinct and inside the file beyond the scanned
  slots. A distinct forward offset can therefore displace ambiguous pixel
  data. The first invalid or repeated target ends that protection, preserving
  a tile that repeats an earlier pointer. The metadata scan still reports
  an incomplete table.
- Text-related layer parasites remain available as original bytes through
  `Xcf::layer_properties` and `records::parasites`. Typed interpretation
  is deferred until a separately reviewed clean-room record establishes the
  grammar. Rendered layer pixels continue through the regular pixel reader.
  See [PROVENANCE.md](PROVENANCE.md) for the evidence and its limits.

Optional scans return an ordered prefix with explicit stop diagnostics. Share
their `records::Budget` across scans to enforce cumulative source-work and
retained-storage limits. A partial result must not be treated as a complete list.

## Inert effect envelopes

See the [effect mask evidence](clean-room/effect-mask-evidence.md) for the
source bounds and limits on interpreting coverage.

`effects::Reader` reads ordered owner-associated effect pointers and envelopes.
Unknown properties/arguments retain source bytes; no operation is executed,
linked resource opened or profile interpreted. `effects::Budget` separately
bounds nonrefundable decode work and retained storage. Auxiliary effect-mask
access validates its header and exposes single-component source tile samples
within caller budgets; the role/transfer provenance limits still apply.

Property 46 and the GimpConfig colour-tuple interpretation lack the permitted
source evidence requested in review. Property 46 therefore stays opaque in
`unknown_properties`. `StoredEffect::clip` is `None` because the reader has
no evidence to determine whether clipping is on or off. Configuration strings no longer gain binary roles based on
tuple positions: their raw syntax and decoded octets remain available through
the generic representation. The existing synthetic tests are not independent
conformance proof. See [PROVENANCE.md](PROVENANCE.md) before treating
these interpretations as established format facts.

## Uncompressed tile-boundary ambiguity

A version 18+ path table ends with a zero pointer. If an uncompressed
tile starts at that word, the reader reserves the word for the path
table and rejects the overlapping tile. The bytes alone cannot tell
whether a writer omitted the terminator and started a transparent
tile with an all-zero word. An all-zero tile immediately after a
separate terminator decodes normally.

For a nonfinal uncompressed tile, the reader prefers its computed sample extent
when that extent ends exactly at the next primary tile pointer. An unused mip
pointer into those samples does not override that extent, including when the
header-shaped bytes reach the next primary pointer. Both pixel APIs apply this
same acceptance policy.

A shortened tile followed by an unused level header can have the same bytes
as a complete tile with a header-shaped suffix. The [published XCF format
description](https://developer.gimp.org/core/standards/xcf/#pixel-data-levels-of-detail-hierarchy)
defines contiguous primary tiles and gives unused mip levels no role in
decoding pixel data. The reader therefore uses the primary extent in this
ambiguous case. A gap before the next primary tile receives no exception.

Each pixel read excludes its own hierarchy and level framing. Layer reads
also exclude the current layer record. Channel and mask reads exclude their
current channel record, and mask reads also exclude the owning layer record.
This is a local boundary check: bytes in unrelated drawable records can
still be returned if they fall within a declared tile extent. Successful
decoding cannot establish how an ambiguous file was originally written.

## Tile framing

The tile range checks derive from the [published XCF format specification](https://developer.gimp.org/core/standards/xcf/),
using the sections “XCF file”, “Basic data types”, “Pixel data: Tiles”, “The hierarchy structure” and “Levels”
as recorded in the [independent derivation](clean-room/independent-framing.md). The first level lists a tile offset for each grid position and ends with a zero.
A drawable's ordered tile data occupies one contiguous region and can appear before or after its level structure.
The reader protects the parsed hierarchy header and the active level structure, including the tile table terminator.
Dummy levels remain unused.

The framing tests generate original byte fixtures from these layouts. They cover both pointer widths and
structural boundaries. The reader-level uncompressed fixture checks a complete tile before its level table and
rejects a short tile at the same boundary.

## Limits

| Limit | Value |
| --- | --- |
| Canvas or drawable side | 300,000 px (`MAX_SIDE`) |
| Canvas area | 1 GiB at 16 bytes per pixel (`MAX_PIXEL_BYTES`) |
| Decoded pixels | the caller's budget, charged 4 bytes a sample before allocation |
| Layers | 8192 (`MAX_LAYERS`); channels 1024 (`MAX_CHANNELS`) |
| Compressed input read for one zlib tile | 64 KiB plus twice the decoded tile size; a longer valid stream, such as one with heavy padding, is refused |
| Layer effects on one layer | 1024 |
| Properties in one list | 4096; a payload 64 MiB (`MAX_PAYLOAD`) |
| A string | 1 MiB (`MAX_STRING`) |
| Copied layer and channel names and item paths | 32 MiB in all (`MAX_METADATA_BYTES`) |
| Group nesting in `Image::tree` | 64 (`MAX_DEPTH`) |
| A gzipped file, inflated | 1 GiB (`MAX_INFLATED`) |

### Optional reader defaults

These are caller-configurable bounds, in addition to the structural limits above.

| API / limit | Default |
| --- | --- |
| `transport::Limits::max_inflated` | 1 GiB assembled output; does not cap bzip2's separate block buffer |
| `transport::Limits::probe_bytes` | XCF magic plus version and four header words; provisional evidence only |
| `transport::Limits::max_xz_memory_kib` | Decoder allowance for a 64 MiB dictionary plus decoder overhead |
| `records::Budget` | 128 MiB attempted source work, 32 MiB retained records |
| `records::Limits` | 4096 records, 1 MiB per string and 64 MiB per payload |
| `records::paths::Limits` | 1024 paths; 262144 points and strokes; 1 MiB names, 64 MiB payloads; 4096 parasites/properties |
| `records::metadata::Limits` | 65536 guides/sample points, 4096 packets, 64 issues, default record limits |

See each limit type for accounting details. Cancellation, source-work and
retained-storage accounting are separate from the caller's pixel budget.

### Effect envelope defaults and fixed caps

| API / limit | Default or cap |
| --- | --- |
| `effects::Budget` | 32 MiB retained storage, 128 MiB nonrefundable decode work |
| Effect pointer list | 1024 effects per drawable |
| Envelope properties | 4096 entries, each payload at most 64 MiB |
| Configuration lists | 1 MiB input, 8192 nodes, nesting depth 32 |

The effect reader is inert source delivery. Successful checks of synthetic
inputs do not settle the missing effect/colour/text provenance listed above.

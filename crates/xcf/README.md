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

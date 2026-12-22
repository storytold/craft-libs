# craft-xcf

Reads GIMP XCF images, including gzip, bzip2 and XZ wrappers. The
[XCF specification](https://developer.gimp.org/core/standards/xcf/) describes the
image layout. [PROVENANCE.md](PROVENANCE.md) lists the wrapper references,
dependency notices and the evidence for precision handling. Only
`Xcf::parse_with_source_precision` accepts XCF 12 code 675 (perceptual float).
Use `source_precision().transfer` to distinguish it from profile-encoded samples.
`Precision::from_header`, `Xcf::parse` and `Xcf::parse_with` reject code 675 in XCF 12.
Other unverified perceptual headers return an unknown-precision error.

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

Layer modes, colour tags and composite settings stay numbers: what they mean to an application
is not decided here. Paths, layer effects and text or vector layer data are not read (their
presence is reported). There is no writer.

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
| Transport output | 1 GiB by default (`transport::Limits::max_inflated`), separate from the bzip2 decoder's block buffer |
| Transport probe | XCF magic, version and four header words by default (`transport::Limits::probe_bytes`), provisional evidence |
| XZ decoder memory | A 64 MiB dictionary plus decoder overhead by default (`transport::Limits::max_xz_memory_kib`) |

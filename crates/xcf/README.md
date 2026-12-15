# craft-xcf

Reads GIMP XCF images, including gzip, bzip2 and XZ wrappers. The
[XCF specification](https://developer.gimp.org/core/standards/xcf/) describes the
image layout. [PROVENANCE.md](PROVENANCE.md) lists the wrapper references,
dependency notices and the evidence for precision, text and sample handling.

- `is_xcf`, `is_gzipped_xcf`, `gunzip`: recognise a file and inflate a compressed one.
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
  Perceptual precision is supported only for version 12 code 675.
  See `PROVENANCE.md`.
- `Xcf::image_properties`, `layer_properties` and `channel_properties` expose
  ordered property records; `records::parasites` preserves parasite names, flags
  and payload bytes. `records::metadata` provides typed metadata with source
  evidence and explicit partial-scan diagnostics.
- `Xcf::paths` and `records::paths` expose bounded legacy/vector/standalone source
  path geometry, not native paint or shape policy.
  In version 18 and later a zero terminator protects the full pointer table
  from tile reads. With no terminator, tiles cannot use the initial distinct
  forward offsets into the file beyond the scanned slots. The first invalid
  or repeated target ends that protection because pixels can look like a
  second copy of a pointer. This recovery rule leaves the optional metadata
  scan and its incomplete-table diagnostic independent of tile decoding.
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
`unknown_properties`; the legacy `clip` field remains its false default, not
source evidence. Configuration strings no longer gain binary roles based on
tuple positions: their raw syntax and decoded octets remain available through
the generic representation. The existing synthetic tests are not independent
conformance proof. See [PROVENANCE.md](PROVENANCE.md) before treating
these interpretations as established format facts.

## Uncompressed tile-boundary ambiguity

For a nonfinal uncompressed tile, the reader prefers its computed sample extent
when that extent ends exactly at the next primary tile pointer. An unused mip
pointer at the start of or inside those samples does not override that extent.
The exception uses the original next primary pointer, even when another dummy
already shortened the frame. Both pixel APIs apply this acceptance policy.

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

## Limits

| Limit | Value |
| --- | --- |
| Canvas or drawable side | 300,000 px (`MAX_SIDE`) |
| Canvas area | 1 GiB at 16 bytes per pixel (`MAX_PIXEL_BYTES`) |
| Decoded pixels | the caller's budget, charged 4 bytes a sample before allocation |
| Layers | 8192 (`MAX_LAYERS`); channels 1024 (`MAX_CHANNELS`) |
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

## Inert graph text

`effects::graph::parse` projects chain text into a caller-supplied schema.
It keeps the raw string, ordered property spellings, labels, dependency-first
nodes and indexed diagnostics. It never runs an operation, opens a resource
or interprets configuration. Relative coefficients stay unresolved.
Properties and indexed diagnostics describe the final projection. A reference
edit replaces an earlier scalar value and its diagnostic. The complete string,
including superseded assignments and their spelling, remains in `Graph.raw`.

Unsupported absolute integers keep their spelling and a diagnostic. Invalid
syntax, unsupported color forms and malformed relative coefficients return
an error.

The [graph evidence record](clean-room/graph.md) distinguishes the documented
chain subset, versioned command-line observations and reader policies.
The two published XCF examples do not establish full graph compatibility.

### Graph fixed caps

| Limit | Cap |
| --- | --- |
| Graph input | 32768 bytes |
| Logical tokens | 2048 |
| Nodes | 64 |
| Arguments | 256 |
| Nested auxiliary depth | 8 |

Graph parsing shares the caller's effect work/storage budget. Its bounded
synthetic tests guard the reader implementation, not independent GEGL conformance.

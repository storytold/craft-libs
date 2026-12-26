# SPP reader: provenance and derivation evidence

This record states what the reader in `crates/spp-reader` was derived from, and
what it was not. It does not claim clean-room derivation under
[`docs/clean-room.md`](../../../docs/clean-room.md): the `.spp`-specific layer
has no derivation record of the kind that standard requires (starting
assumptions, plan, source log, freeze, zero-tuning verification). What exists
is open-source port provenance plus in-code observation notes, recorded here
as-is, and one permitted sample whose decode result is pinned by a test.

## 1. Published-format layers

The container and payload decoders implement published specifications:

| Layer | Public specification / published documentation | Code |
|---|---|---|
| HDF5 container | HDF5 File Format Specification (The HDF Group), e.g. the header-message types in `container/hdf5/message.rs` | `src/container/hdf5/` |
| Qt `QDataStream` / `QVariant` | Qt documentation for `QDataStream` (Qt 5 encoding, big-endian) | `src/container/qds/` |
| Baseline JPEG (grey) | ITU-T T.81 (JPEG markers, table B.1), cited in `decode/jpeg/baseline_gray.rs` | `src/decode/jpeg/` |
| JPEG 2000 tiles | ISO/IEC 15444, via the registry crate `hayro-jpeg2000` | `src/decode/jp2_tiles.rs` |
| 7z / LZMA graph packages | 7-Zip and LZMA formats, via the registry crates `sevenz-rust2` / `lzma-rust2` | `src/decode/graph_package/` |
| LZ4 blocks | LZ4 block format, via the registry crate `lz4_flex` | `src/decode/lz4_payload.rs` |
| PNG writing, zlib inflation | PNG and DEFLATE, via `craft-material-graph`'s `png` and `deflate` modules | `src/decompile/` |

No decoder source for any of these was copied; the registry dependencies carry
their own licences (see `Cargo.toml` and `ATTRIBUTION.md`).

## 2. `.spp`-specific decoding: port, not derivation from a specification

There is no published specification for the `.spp` project format. The
`.spp`-specific behaviour — `document.bin` object classes and field tables,
channel-bit assignments, the compact texture cache, and the compiled-graph
decompiler — comes from the TextureCraft reader, written by xilefenko and
introduced in [TextureCraft #521](https://github.com/storytold/texturecraft/pull/521),
extracted at TextureCraft revision
`22a37c29e98d8e6fc8c5e611e22f0ab95b83243d`
(`crates/import-reader`, MIT OR Apache-2.0). Authorship and revisions are
preserved in `NOTICE` and in `ATTRIBUTION.md` ("SPP project reader").

The derivation trail that exists is the in-code `Measured:` notes: facts
established by creating projects with the reference application and observing
what it wrote (for example `src/model/channel.rs`, `src/decode/document/value.rs`,
`src/decode/graph_package/compiled/modes.rs`). Those notes name the observed
behaviour; they do not record separate observer and implementation sessions,
a source log, or a freeze.

**Open, for a maintainer decision:** re-derive the `.spp`-specific layer under
`docs/clean-room.md` (starting assumptions, plan, source log, freeze,
verification), accept the ported open-source provenance with this gap
recorded, or drop the affected decoding. Nothing in this change decides that;
the code findings of the review round were already addressed and are not
reopened here.

## 3. Permitted sample with pinned decode result

The decode result below was reported for this crate's head `58079efaf2`
by MistrCech (PR issue comment 8004667336) from the TextureCraft side, and is
pinned by `tests/it/pinned_sample.rs`. The sample bytes are never committed:
the test runs only when a file whose SHA-256 matches is named by
`TC_IMPORT_CORPUS`, and skips otherwise. The `.spp` embeds Substance library
resources with their own licences, so only the hashes and the decode result
are recorded.

Sample: "Medieval Cannon (free)" by Sem-Hofstede, CC BY 4.0, published
2023-06-16, a Painter 2022 project (document format 76).

- Sketchfab: https://sketchfab.com/3d-models/medieval-cannon-free-838fe97c38e84d98a730629cc86015a8
- Download: https://www.mediafire.com/file/9lwbczubh1tro5l/Cannon.zip/file
- `Cannon.zip`: 55,937,221 bytes, SHA-256
  `9447bb70d619179fc760e0d716c10493d7bc284681f48d894130e7ce7034edf6`
- `Cannon/Extra/Texture_File.spp`: 55,623,152 bytes, SHA-256
  `be9312a10639ba84bcd8609cc45fe66c359a64dcd69b912d2e8f175d801c5003`

Pinned decode at `58079efaf2` (two runs byte-identical for the examples):

| Check | Pinned value |
|---|---|
| Mesh parts / triangles | 1 / 50,298 |
| Document format version | 76 |
| Objects: total / recognised / raw / not modelled | 2,163 / 2,111 / 0 / 52 |
| Texture sets | 1 ("None"), 4 channels |
| Layer stack | 47 layers: 17 folders, 30 fill |

The reported `layers` / `import_inspect model` example output digests at the
same head were `fae70a7dd946a9c3992bc1186f3594f21ae383374a7dd275247e1588125ec8fc`
and `8aaa4a55c2866751a0a971cf826804ee3817ec08e70fdb39b62b04afb7134202`;
the test pins the decoded counts above rather than the example text, so it
does not depend on example formatting.

The format-78 sample reported in the same comment (missing `strokes3D` field
table rows, embedded ICC profiles) is a separate code gap, not addressed here.

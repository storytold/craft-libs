# craft-spp-reader

Reads `.spp` project files as data an application can turn into its own document. It does not render, and it does not
write projects. Moved from TextureCraft's project reader; TextureCraft keeps the conversion into its own document.

The crate has layers. Each layer uses only the layers above it:

- `container`: the generic file formats under a project: HDF5, Qt `QDataStream` and byte cursors.
- `decode`: the individual records: settings, resource images (raw, LZ4 or tiled JPEG 2000), the texture cache, the
  mesh scene and the document. It also unpacks graph packages (7z) and reads the compiled graphs inside them.
- `decompile`: turns a compiled graph into a graph package of engine nodes, function subgraphs and pattern
  programs. Operations that do not translate become neutral nodes with a warning, so the graph always loads.
- `model`: texture sets, layers, effects, sources and strokes, built from the document.
- `project`: one opened project file, with typed access to its parts.
- `inspect`: readable reports about one project or a folder of them.
- `blockers`: shared names for what an importer cannot evaluate yet, so importers and reports name things the same way.

Everything comes from the user's own files at run time. The crate holds no code, data or resources of the reference
app.

## Limits

The reader works on untrusted files. It checks sizes before it allocates: frame sizes for JPEG, member and package
sizes for graph packages, and the ratio of LZ4 blocks. The HDF5 structures and the QDataStream, document and compiled
graph walkers have depth limits, and the decompiler walks long operand chains with an explicit stack. Bad input gives an
error.

A short LZ4 block, or JPEG 2000 tiles that leave part of an image uncovered, give an error from `decompress`.
`decompress_padded` instead returns the image padded with zeros and the number of bytes that are missing, so an
importer can repair the image with a warning.

## Dependencies

`sevenz-rust2` and `lzma-rust2` (graph packages), `hayro-jpeg2000` (JPEG 2000 tiles), `zune-jpeg` (JPEGs other than
baseline greyscale), `lz4_flex`, and `craft-material-graph`, whose PNG writer writes the images a compiled graph stores
and whose inflater reads zlib streams. The PNG bytes are part of the decompiled graph's cache key, so the reader fixes the
compression level; `encoded_bytes_stay_the_same` pins the output.

The `dev-tools` feature builds the examples in `examples/`, which read local project files.

## Provenance

The published-format layers (HDF5, Qt `QDataStream`, JPEG, JPEG 2000, 7z/LZMA,
LZ4) implement published specifications. The `.spp`-specific decoding is a
ported open-source implementation with in-code observation notes, not a
clean-room derivation; `clean-room/README.md` records what evidence exists,
what does not, and the permitted sample whose decode result is pinned.

## Credits

The original reader and compiled graph decompiler are by xilefenko. See `NOTICE` and the repository's `ATTRIBUTION.md`.

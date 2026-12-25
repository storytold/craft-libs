# craft-prc

A reader and triangle-mesh writer for PRC (ISO 14739-1), the 3D model format a PDF `/3D` stream of `/Subtype /PRC` carries (ISO 32000-2 §13.6.3).

- Standalone: no PDF code and no app code. The caller hands it the stream's bytes; drawing the model stays in the app.
- **Licence:** MIT OR Apache-2.0. Inflation through `flate2` with a pure-Rust backend (`miniz_oxide` unless the app's build selects `zlib-rs`).
- From PdfCraft's `pdfcraft-prc` crate (revision `80e26e674d1aa33078e83c8139875047f3289eb6`), moved whole. Issue numbers in comments (`pdf-issues #…`) are PdfCraft's.
- `#![forbid(unsafe_code)]`. Never panics on input: inflated bytes, decoded elements, schema steps and walk depth are capped, and damage returns `PrcError`.

## API

```rust
PrcFile::parse(data) -> Result<PrcFile, PrcError>                 // header, file structures, model file
PrcFile::parse_with_limit(data, max_inflated) -> Result<PrcFile, PrcError>
FileStructure::section(SectionKind) -> &[u8]                       // inflated globals / tree / tessellation / geometry / extra geometry
FileStructure::schema() -> Result<Schema, PrcError>                // the globals section's leading schema
FileStructure::tessellations() -> Result<Vec<Tessellation>, PrcError> // meshes, wires, markups, compressed meshes
PrcFile::placements() / placements_with(StyleAlpha, EntityOverrides) -> Result<Vec<Placement>, PrcError>
PrcFile::model_tree() -> Result<Vec<ModelNode>, PrcError>         // the assembly tree as a model-tree panel lists it
PrcFile::lights() -> Result<Vec<ModelLight>, PrcError>            // the occurrences' active scene lights, in model space
PrcFile::view_lights() -> Result<Vec<ViewLights>, PrcError>       // each view's own scene lights, in model space
Placement::triangle_colours(&TriangleMesh) -> Option<Vec<Option<Rgba>>>
TriangleMesh::transformed(&Matrix) -> TriangleMesh
Schema::read(&mut BitReader) / Schema::skip_added_fields(entity_type, &mut BitReader)
BitReader: bit, bits, character, unsigned_integer, integer, integer_vbn, double_vbn, nbits_then_unsigned, string, float_as_bytes, double
```

- `MAX_INFLATED_BYTES` (512 MiB) bounds every section together; `TooLarge` reports the limit hit.
- `MAX_DECODED_ELEMENTS` (2^24) bounds the array elements one pass decodes (a tree walk, or one `tessellations` call), since a single bit can decode to a 4-8 byte element; `TooManyElements` reports it.
- Schema programs (how a newer producer describes fields it added) run under a nesting ceiling (64) and `MAX_SCHEMA_STEPS` (2^22), shared like `MAX_DECODED_ELEMENTS` by every program one pass runs.
- `Unsupported` names constructs the reader cannot step over (schema pointer fields, `Value_CurveIs3D`).
- `Tessellation::Mesh` is a `TriangleMesh`: positions, triangles, one triangle range per face, the stored normals and
  texture coordinates with each triangle's corner indices into them, and per-triangle line-attribute styles.
  `Wire` is a `WireTessellation`: polylines and, when stored, each point's RGBA colour; `Markup` is read past.
- `Tessellation::Compressed` is read to its end so later entities decode. Recalculated-normal meshes in the accepted 3T form are rebuilt when their arrays fit; stored-normal meshes and unsupported traversals stay `Compressed`.
- A face may carry at most 8 texture-coordinate sets; more is `Malformed`. Optimised vertex colours are `Unsupported`.
- The product tree: each drawable tessellation placed by its occurrence path's locations and the item's coordinate
  systems (a 4x4 `Matrix`), coloured by the style inheritance rules, with occurrences' entity references applied
  (`EntityOverrides`: subtree, everywhere or ignored) and style transparency combined with material alpha by `StyleAlpha`.
  A prototype's part is coloured by its own file structure's styles. Each `ModelNode` lists its name, where the name
  came from, its visibility and the range of placements it drew.
- Occurrence and prototype cycles are `Malformed`; the walk is capped at depth 64, 2^20 visits and `MAX_PLACEMENTS`.
- Lights (ambient, point, directional, spot) are kept from occurrences' and views' scene display parameters: colours from
  the file's palette, positions and directions placed by the occurrence unless the scene is absolute, spot angles in radians.
  Each names its assembly-tree node; listing stops at `MAX_LIGHTS` (2^16) with `Malformed`.
- A tree's markups (PMI), the rest of its views and clipping planes are read past, not modelled; so are textures.
- Not yet in the crate: stored-normal or one-status compressed mesh reconstruction, textures.
- The `Double` code table's rows come from [prc-rs](https://github.com/ralovich/prc-rs) (MIT); its notice is in `src/acof/table.rs`.
  A few reading choices also follow prc-rs; each is marked `// prc-rs:` in the source.

## Writing

```rust
write_prc(&MeshScene) -> Result<PrcWriteReport, PrcWriteError>   // one file structure, readable by PrcFile::parse
MeshScene::bounds() -> Option<[[f64; 3]; 2]>                      // the placed triangles' box, for a 3D view
```

- A `MeshScene` is nodes (name, optional 4x4 matrix, optional mesh, children), roots, meshes of triangle primitives (positions, optional per-vertex normals and texture coordinates, a material), materials (RGBA and emissive) and PNG or JPEG textures with S and T wraps.
- The whole scene is checked before a bit is written: indices, finite numbers, a tree (one parent per node, no repeated root, nesting at most `MAX_NODE_DEPTH`, 64, the reader's walk limit), and each texture's header. A failure is `PrcWriteError`, never a partial stream.
- `PrcWriteReport` holds the stream and counts what the writer supplied itself: flat normals for primitives without normals, and empty primitives dropped.
- Not written: lights, markups, views, B-rep, compressed tessellation.

### From a craft-mesh scene (feature `mesh`)

```rust
mesh_scene_from(&craft_mesh::Scene, units_in_mm: f64, up: UpAxis) -> FromMesh   // { scene: MeshScene, warnings }
```

- The caller names the unit (1000 for glTF's metres) and the file's up axis; `UpAxis::Y` turns each root so +Y becomes PRC's +Z.
- Linear colours become display (sRGB) values. `Blend` keeps its alpha, `Opaque` is 1, and `Mask` is drawn wholly opaque or invisible by the base alpha, since the texture is not cut out.
- Each part becomes one primitive, one vertex per distinct corner. Normals are kept when every corner has one. A base-colour texture keeps its UV set, transform and wraps, with v flipped to a bottom-left origin; only embedded PNG and JPEG images are kept.
- The hierarchy is copied from the roots, so a shared node is copied under each parent; copying stops at `MAX_NODE_DEPTH` levels or `MAX_NODE_COPIES` nodes. Indices out of range are dropped.
- `warnings` counts what was left out: other texture maps, vertex colours, skins, cameras, lights, animations, unusable images and out-of-range indices (node warnings count each copy).
- `write_prc` still refuses a result that draws nothing, holds a non-finite number, or has a node matrix whose bottom row is not 0 0 0 1.

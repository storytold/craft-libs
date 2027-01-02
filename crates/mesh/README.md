# craft-mesh

3D mesh file formats behind one neutral model. A reader turns bytes into a `Scene`; a writer turns
a `Scene` into bytes. One Cargo feature per format, all on by default.

| Feature | Format | Read | Write | Dependency |
|---|---|---|---|---|
| `stl` | STL, binary and ASCII | yes | binary and ASCII | none |
| `obj` | Wavefront OBJ with MTL | yes | OBJ and MTL | `rayon` on native targets (large files are read on several threads) |
| `ply` | PLY, ASCII and both binary byte orders | yes | binary little endian | none |
| `gltf` | glTF 2.0 (`.gltf`) and GLB | yes | GLB | `serde_json` (a dependency with every feature) |
| `threemf` | 3MF, core and materials extension | yes | no | `craft-opc`, `craft-xml` |
| `fbx` | FBX 6.x and 7.x, binary and ASCII | yes | no | `zlib-rs`, `craft-zip`, `rayon` (not on wasm32) |
| `dae` | COLLADA (`.dae`), scenes, transforms, cameras | yes | no | `craft-xml` |
| `abc` | Alembic (`.abc`), Ogawa container | yes | no | none |
| `u3d` | U3D, ECMA-363 fourth edition | CLOD meshes and scene resources (see limits below) | no | none |

USD is not here yet.

## The neutral model

- `Scene`: `meshes`, `materials`, `images`, `nodes` with `roots`, `skins`, `animations`, `cameras`,
  `lights`, plus `external` (every other file the file names) and `warnings` (what was left out or
  repaired).
- `Mesh`: a name, attribute pools (`positions` and `normals` as `f64`, `uv_sets`, per-position
  `colors`, `joints` and `weights`) and `parts`, and glTF morph targets (`morph_targets`, each a
  name and position, normal and tangent offsets, with their default `morph_weights`).
- glTF's `extensions` and `extras` of the file, nodes, meshes and materials are kept on
  `Scene`, `Node`, `Mesh` and `Material` as `serde_json` values (re-exported as
  `craft_mesh::serde_json`), whole, the ones the reader also reads into the model included.
- `Part`: the faces of a mesh that share a group name, a material and a smoothing group. A face is
  a polygon of three or more `Corner`s; each corner indexes a position and optionally a normal and
  a UV. Formats with separate indices (OBJ) are kept exactly, and polygons stay whole.
  `Part::triangles_in(&mesh.positions)` triangulates them (a fan for a convex face, ear clipping
  in the face's plane for a concave one; `Part::triangles()` only fans); `Mesh::unified()` gives
  one vertex per distinct corner as a triangle list, which is what a renderer wants.
- `Material`: metallic-roughness factors, alpha mode, double-sided, unlit, and five texture slots.
  A `TextureRef` names an `Image`, a UV set and wrap modes. An `Image` is a URI the caller
  resolves or the encoded bytes the file embedded; nothing here decodes images.
- `Node`: a name, a column-major 4×4 `transform` (and the same as `Trs` when the file gave it in
  parts), optional mesh, skin, camera and light, and children. Every reader fills `nodes`: a
  format without a hierarchy gets one root node per mesh. `Scene::instances()` walks the hierarchy
  and returns every placed mesh with its world transform.

Conventions, whatever the file:

- Positions are in the file's own axes and units. Nothing is turned or scaled (STL and PLY files
  are usually Z-up, glTF is Y-up in metres).
- UVs have their origin at the top left, v down (glTF). The OBJ and PLY readers and the OBJ writer
  flip v.
- Material colours are linear. MTL and STL colours are display colours and are converted. Vertex
  colours are the stored values scaled to 0..1.
- Missing normals stay missing. STL facets get the normal of their winding.

## Coverage

**STL.** Binary and ASCII, told apart by the exact binary size first, then by `solid` with a
`facet` or `endsolid`. Binary headers that begin with `solid`, trailing bytes, a facet count left
at 0, several ASCII solids, ASCII loops of more than three vertices, the Magics (`COLOR=` header)
and VisCAM/SolidView per-facet colours (a material and a part per colour). ASCII coordinates keep
`f64` precision. Facets with a non-finite coordinate are left out with a warning. Writers apply
the node transforms and write one solid; colours are not written.

**OBJ and MTL.** `v` with optional `r g b`, `vt`, `vn`, `f` with all four reference forms and
negative references, polygons of any size, `o` (one mesh each, holding only its own vertices in
file order), `g`, `usemtl`, `s`, `mtllib`, `\` continuations, `#` comments. A vertex or face line
that cannot be read is left out and counted in one warning; later vertices keep their numbers.
MTL: `Kd`, `d`, `Tr`, `Ke`, `Ns`, `Pr`, `Pm`, `map_Kd`, `map_Ke`, `map_Bump`/`bump`/`norm`. The
writer writes objects, vertex colours, the first UV set, normals, groups, materials, smoothing
groups and whole polygons, and an MTL library with unique material names. Lines, points and
free-form geometry are passed over.

**PLY.** ASCII, little- and big-endian binary; `\n`, `\r\n` and `\r` header lines; elements in
any order; scalar and list properties of every type. From the `vertex` element: `x y z`,
`nx ny nz`, `s t` / `u v` / `texture_u texture_v`, `red green blue alpha` (also `r g b a` and
`diffuse_*`), integer colours scaled by their type. From the `face` element: `vertex_indices` or
`vertex_index`, polygons kept whole, and a `texcoord` list of a `u v` per corner, which then is
the UV set instead of the vertices' own. A `comment TextureFile <name>` line gives the mesh a
material whose base colour texture is that file (named, never opened). A file without faces is a
point cloud (positions, no parts).
`ply::parse_header` and `ply::Rows` are public for callers that need every property as a column,
`edge` elements or thinning.
`ply::write_binary` flattens placed geometry into one object, preserving whole polygons, point
clouds, normals, the first UV set and vertex colours where available. An optional `TextureFile`
name attaches one base-colour map, to a point cloud too, and needs a UV for every vertex.
`ply::read` gives the texture to faces only, so a point cloud reads back with its UVs and no
material. PLY does not carry scene hierarchy or per-part materials.

**glTF and GLB.** The default scene's node tree (matrix or TRS); `TRIANGLES`, `TRIANGLE_STRIP` and
`TRIANGLE_FAN`, indexed or not; POSITION, NORMAL, every TEXCOORD_n (up to 8), COLOR_0, JOINTS_0,
WEIGHTS_0 in any component type the specification or `KHR_mesh_quantization` allows; strided
buffer views; accessors without a buffer view (zeros); sparse accessors; materials with their
texture slots, UV set, sampler wrap modes and `KHR_texture_transform`, `KHR_materials_emissive_strength`,
`KHR_materials_unlit`, `KHR_materials_pbrSpecularGlossiness` (diffuse colour and texture, no
metal, roughness from the glossiness); textures whose image is in `EXT_texture_webp`; images embedded
in a buffer view or a `data:` URI, or named; skins; translation, rotation and scale animations;
cameras; `KHR_lights_punctual`; morph targets (POSITION, NORMAL and TANGENT offsets, dense or
sparse, with the mesh's default `weights`, a node's own `weights` and names from
`extras.targetNames`). Primitives of a mesh that name the same accessors and morph targets share
their vertices. `write_glb` writes nodes, meshes (positions, normals, UV sets, colours, joints and
weights), skins with their inverse bind matrices, morph targets (POSITION and NORMAL offsets, the
mesh's and each node's `weights`, names in `extras.targetNames`; a target that moves fewer than
three quarters of the vertices as a sparse accessor), materials with their texture transforms and
sampler wrap modes, and images (with their `mimeType` when it is known); `write_glb_with_options`
also writes each sampler's `magFilter` and `minFilter` when its `GlbWriteOptions` set them. Parts
whose corners all have normals or UVs and parts whose corners do not are written as primitives over
separate vertices. The kept `extensions` and `extras` are written as
kept, except that the material extensions the reader reads into `Material` are written from its
fields and `KHR_lights_punctual` is not written; `extensionsUsed` lists every extension in the
file. The reader does not keep `extensionsRequired`; the writer requires only `EXT_texture_webp`,
which it uses for every texture of a WebP image. The file's textures (`texture_variants`) keep their indices, and so do nodes, materials and
skins, so kept extension data (a VRM file's, for example) still names the same things. Meshes
without triangles and images without bytes or a URI are left out, and later meshes and images
then move up; so do the textures after one the reader leaves out for want of an image, which it
names in a warning. Accessor and buffer view indices in kept extension data are not rewritten. The
other formats' writers do not write texture transforms.

**3MF.** The package is opened with `craft-opc` and the model part found through its `3dmodel`
relationship; `threemf::read_model_part` reads a model part's XML on its own. Mesh objects,
component objects and build items with their transforms (every build item a root node, every
component a child node, an object placed several times one mesh), the unit (`Model::unit`; the
scene is not scaled), base materials, colour groups (a position per vertex and colour, since
colours are per position here), texture coordinate groups (a UV pool indexed per corner) and
their textures (the package part's bytes as `Image::data`, tile styles as wrap modes). Not read:
components in another model part (the production extension), composite materials,
multi-properties, slices and beam lattices; the first three are named in a warning.

Not read: sparse accessors and required geometry extensions (Draco, meshopt) are
**FBX.** Binary files (32-bit record offsets before 7.5, 64-bit from it; every property type;
arrays plain or zlib-compressed) and ASCII files give the same record tree, which
`fbx::read_document` returns as it is. From it: `Geometry` meshes with whole polygons and the
first normal, UV and material layer elements in every mapping and reference mode (kept as
indexed pools); `Model` nodes with the full transform (offsets, pivots, pre- and post-rotation,
every rotation order) and geometric transforms; Lambert and Phong `Material`s mapped onto
metallic-roughness; `Texture`s with embedded `Video` content or file names, for the diffuse,
normal and emissive slots. Models that instance one geometry with the same materials share a
mesh, and textures that end at one image share it. `Document::axes_to_y_up` and
`Document::unit_scale` give the file's axis system and unit, which the scene does not apply.
FBX 6.x files (a `Model` holds its mesh, `Properties60`, objects connected by name) give
geometry, transforms, the hierarchy and materials. Not read: FBX 5 and older, 6.x textures,
animation, skin deformers, blend shapes, cameras, lights, NURBS.

Not read (glTF): required geometry extensions (Draco, meshopt) are `Error::Unsupported`. Points
and lines are left out and counted in a warning, as are the morph targets of a mesh with more than
`max_morph_targets`; scenes other than the default are named in one; animations of morph target
weights are passed over.
Not written: animations, cameras, lights, tangents (and so the tangent offsets of morph targets),
and `.gltf` with separate files.

**U3D.** `u3d::read(bytes, &limits)` reads self-contained streams from ECMA-363, fourth edition
(June 2007), clauses 9–10. It reconstructs CLOD base meshes and sequential resolution updates,
including meshes starting at zero resolution, to the declared full resolution. Both compressed
and no-compression profiles are accepted. Corner positions, normals, diffuse colours and 1D and
2D UV sets are converted to the neutral model; a 1D layer becomes `(U, 0)`, since it uses U only
(§9.6.1.2.4.5). Named group/model nodes keep their transforms. A node that appears more than once
(§8.7) gets a copy for each further appearance, and the copies share its mesh, so every scene node
has one parent; cycles and non-finite composed transforms are errors. Shading groups resolve
forward references to shaders and materials, including per-instance material overrides.
Single-image texture resources retain their encoded bytes; external images are named but never
opened. Declared units are retained as `Scene::extras["u3d"]["metres_per_unit"]`, not applied.
ECMA-363 names no colour space: material diffuse and emissive colours are read as display values
and stored linear, as the MTL reader does; vertex colours keep their stored values.

Where files from an independent encoder (MeshLab's U3D export) read differently from the text,
the reader follows the files, and the code says where: a Priority Update of 0 is read (§9.4.4.1
asks for more than zero, and priorities are never checked); the local third-position array leaves
out the split position and gains each new face's third position as the update goes on
(§9.6.1.3.4.6.4); a face with no direct stay-or-move prediction takes its context from its
neighbours' decoded stay or move (§9.6.1.3.4.7); and a duplicate flag on the first new face
reuses index 0 (§9.6.1.3.4.9.1.1).

This is not a complete U3D runtime. Point/line generators, subdivision, 2D glyphs, references to
other files, 3D/4D texture coordinates and multi-image texture composition are refused, and so is
a model whose geometry is an extension block, such as a free-form surface (clause 11). Animation
and bone-weight modifiers, motion resources and extension blocks that no model uses are skipped
with a warning, and the model is read in its stored pose. Artwork cameras and lights are not
imported. Material properties without a shared-model equivalent produce warnings;
ambient/specular/reflectivity terms are retained as material metadata rather than claimed as a
lossless metallic-roughness conversion. Per-corner specular colours are not mapped. Front/back
visibility masks remain in node metadata; materials draw both sides unless the caller applies
the masks. Additional shader passes and texture layers are not fully represented. An incomplete
progressive stream is an error, not a successful base-only mesh. Bytes after the declared File
Size are not read and are reported; a stream shorter than its File Size is an error.

U3D shares counts and storage allowances across all blocks and resources, including conversion
copies, colour/UV seam expansion and copied nodes. Arithmetic decoding, adjacency processing,
normal prediction and graph visits share a deterministic work allowance
(`u3d::DEFAULT_WORK_LIMIT`); merging the predicted normals of a position used by n faces usually
costs about n² work, and any input stops at the allowance. Modifier nesting is capped
at 64 or the caller's lower `max_depth`; at most 100,000 blocks are processed. Each parent link
of a U3D node becomes its own placement node, so `max_depth`, counted over scene nodes as
`Scene::instances` counts it, allows a U3D hierarchy about half as deep. Metadata fields are validated but are not imported or executed. Embedded
image codecs are not decompressed by this reader. Synthetic fixtures and the test-only encoder
are original work in `src/tests/u3d.rs` and `src/tests/u3d/`, not third-party models.

## Hostile input

Every reader takes `Limits` and returns `Error::TooLarge` past one. A count is checked against the
bytes that are there before anything is allocated from it. Nothing indexes with a value from the
file unchecked. Each limit has a test, and every reader is run over all truncations and two
mutations of every byte of good files.

| Limit | Default | Applies to |
|---|---|---|
| `max_vertices` | 20 000 000 | entries per attribute pool (OBJ: each of `v`, `vt`, `vn`, counting unused ones; glTF: vertices over all meshes; 3MF: vertices, colours and texture coordinates of the file together) |
| `max_triangles` | 20 000 000 | triangles after fanning polygons, strips and fans |
| `max_face_corners` | 4096 | corners of one face; PLY list lengths |
| `max_meshes` | 100 000 | OBJ objects, glTF meshes, 3MF objects, FBX meshes |
| `max_parts` | 100 000 | groups, material runs, glTF primitives, material slots of an FBX mesh |
| `max_materials` | 100 000 | materials; images; OBJ material libraries; 3MF base materials and textures together |
| `max_nodes` | 100 000 | nodes, and node visits when the hierarchy is walked (ends cycles); 3MF placed objects, build items and components |
| `max_depth` | 64 | node nesting; 3MF component nesting (ends cycles) |
| `max_data_bytes` | 1 GiB | buffers and material libraries taken from the resolver; embedded image bytes (in buffer views and `data:` URIs); skin and animation values; morph targets and their offsets (8 bytes per value); the binary chunk `write_glb` builds; what a 3MF package inflates to, and its textures; an FBX file's meshes, image bytes and parsed values (binary: 8 bytes per array element, and other values are not counted; ASCII: `size_of::<Prop>()` per value, each array element included, plus string bytes; record names and the overhead of records and their containers are not counted) |
| `max_extras` | 10 000 | skins, animations, cameras, lights, buffers (each); channels of one animation |
| `max_morph_targets` | 256 | morph targets of one glTF mesh; a mesh with more is read in its base shape with a warning, not refused |

Fixed bounds: a PLY header of 1 MiB, 64 elements and 256 properties per element; 2^24 components
for glTF accessors without a buffer view, over the whole file; 10 000 parts in a 3MF package; FBX
records nested 64 deep and arrays of 1 GiB.

**External files.** No reader opens a file. A reader that needs another file to parse (an OBJ
material library, a glTF buffer) asks the caller's `Resolver` for it by the name the file writes;
the resolver may decline (`None`). Images are named in `Image::uri` and not asked for, except by
the FBX reader, whose textures carry two file names that only it can try in turn.
Every name is listed in `Scene::external`. Names come from the file, so a resolver must not trust
them as paths: they may be absolute or contain `..`.

## What stays in the apps

Mapping a `Scene` onto the app's mesh, body or document types; computing normals, tangents and
UVs; welding; unit scaling and up-axis turns; flattening the hierarchy into world space (use
`Scene::instances()`); decoding images; choosing where external files come from; sampling
animations and skinning; file-size limits before reading.

## Origin

Code is original MIT OR Apache-2.0 work, ported from the apps below or implemented here from
public format descriptions. The U3D reader and its test encoder were implemented here from
ECMA-363, fourth edition. No sample files are shipped: every test generates its input.

| Module | Base | Ported in |
|---|---|---|
| `stl` reader | EffectCraft `crates/model/src/stl.rs` (detection, colour extensions, degenerate facets) | SolidCraft `read_stl`: a facet count left at 0, non-UTF-8 ASCII names. TextureCraft `mesh_import/stl.rs`: same detection, nothing extra. The Z-up to Y-up turn EffectCraft did stays in EffectCraft. |
| `stl` writers | SolidCraft `stl_binary`, `stl_ascii` | Node transforms, a header that never starts with `solid` |
| `obj` reader | EffectCraft `crates/model/src/obj.rs` (own parser, MTL, continuations, library name candidates) | SolidCraft `obj.rs`: checked references, objects holding only their vertices, bad lines counted not fatal, smoothing groups kept, pool caps. TextureCraft `mesh_import/obj.rs`: vertex colours, whole polygons, group names. MaterialCraft `mesh.rs`: bounds on unused `v`/`vt`/`vn` definitions. |
| `obj` writer | TextureCraft `mesh_export.rs` (`obj_text`, unique material names) | SolidCraft `obj_files`: several objects with running indices, control characters in names |
| `ply` | SolidCraft `ply.rs` (header bounds, three line endings, size checks before reading) | TextureCraft `mesh_import/ply.rs`: normals, UVs, alpha, whole polygons, faces before vertices |
| `gltf` reader | EffectCraft `crates/model/src/gltf.rs` (own reader over `serde_json`; skins, animations, cameras, lights) | SolidCraft `gltf_in.rs`: stricter GLB chunk checks, the required-extension policy, hierarchy caps. TextureCraft `mesh_import/gltf.rs`: COLOR_0, sparse accessors refused instead of read wrong. MaterialCraft `mesh.rs`: a bad index drops its triangle and later ones keep their vertices. |
| `gltf` writer | SolidCraft `glb.rs` (`glb_container`, accessor layout) | TextureCraft `glb_bytes`: UV sets, embedded images and texture slots |

TextureCraft, MaterialCraft and SolidCraft read OBJ and glTF through the `tobj` and `gltf` crates;
this crate does not depend on either.

## Migration

No app uses this crate yet.

| App | Replace | With | Keep in the app |
|---|---|---|---|
| EffectCraft | `crates/model/src/{stl,obj,gltf}.rs` | `stl::read`, `obj::read`, `gltf::read` | `Scene` to `Model`; the STL Y-up turn; computed normals per smoothing group and tangents; image decoding and the sibling-name lookup for textures; animation sampling. FBX stays. |
| TextureCraft | `mesh_import/{stl,obj,ply,gltf}.rs`, `obj_text`, the geometry part of `glb_bytes` | readers, `obj::write`, `gltf::write_glb` | `Scene` to `RawMesh` (world space through `instances()`), unwrap, tangents, cameras to orbit cameras, texture baking. GLB clearcoat and sheen extensions are not in the model yet, so `glb_bytes` keeps them until then. Drops `tobj` and `gltf`. |
| MaterialCraft | `crates/formats/src/mesh.rs` `obj` and `gltf` | `obj::read`, `gltf::read` with its 4M-triangle `Limits` | Non-finite normal and UV rejection, box UVs, normalising to the unit sphere. Drops `tobj` and `gltf`. |
| SolidCraft | `crates/io/src/{obj,ply}.rs`, `read_stl`, `stl_binary`, `stl_ascii`, `gltf_in.rs` parsing, `glb.rs` container | readers, `ply::parse_header`/`Rows` under `ply_complex.rs`, STL writers, `gltf::write_glb` | Millimetre scaling, crease normals, mesh bodies, component plans from the node tree, point-cloud thinning and columns, looks. An OBJ without `o` now gives one mesh with a part per `g`; SolidCraft splits by part to keep one body per group. Drops `gltf`. |
| DeckCraft | nothing merged; open PRs #1380 and #743 each add a `crates/mesh` | this crate | Rasterising |

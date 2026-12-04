# craft-mesh-ops

Operations on triangle meshes, for apps that paint, bake or preview materials on 3D models. The
crate has no UI, does no file or network I/O and has no `unsafe` code. File formats stay in
[`craft-mesh`](../mesh/README.md).

- **`Mesh`.** Positions, normals, tangents, UVs, vertex colors, indices, per-material submeshes
  and polygon-diagonal flags, with `validate`, `append`, `subdivided`, `normalize_to`, wireframe
  and UV-seam edges, and UV-tile helpers. `normalize_to` centers and scales in `f64` before storing
  the resulting positions.
  Subdivision preserves equal subnormal position, UV, and color components at edge midpoints.
  Midpoint normals and tangent directions are normalized before conversion to `f32`.
- **Normals and tangents.** Smooth normals are area weighted. `flat_normals` and
  `Mesh::try_flat_normals` give every triangle corner its own vertex with the triangle's unit
  normal, taken from the edge cross product in `f64`; glTF 2.0 asks clients to calculate flat
  normals when a mesh has none. A triangle without area gets +Z, which is this crate's own rule.
  `Mesh::try_flat_normals` carries UVs, colors, submeshes, materials and polygon diagonals over,
  and computes the tangents again when the mesh had them, with MikkTSpace where it can and the
  `f64` UV-gradient fallback described below otherwise. A mesh whose every triangle has
  coincident corners gets +X made perpendicular to each normal instead. glTF 2.0 recommends MikkTSpace for meshes
  without tangents (<https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html>). Tangents come
  from MikkTSpace except when fallback conditions apply: `w` holds the bitangent sign.
  The cases below are not exhaustive; see `Mesh::compute_tangents` for the full fallback conditions,
  including the welding-work limit.
  `compute_tangents` keeps the indices and the vertex count; a vertex whose triangles have
  different tangent frames (mirrored UVs) takes the frame of its first corner.
  `compute_tangents_split` instead splits such a vertex into one copy per frame. Faces with coincident corners stay in the mesh and reuse shared vertex frames when
  available. MikkTSpace omits those faces. A mesh with more than 2,048 noncollapsed triangles around one vertex, or with non-finite
  positions or UVs, or whose largest absolute position or UV component is nonzero and outside 1e-6 to 1e6, gets per-corner tangents from f64 UV gradients instead of MikkTSpace.
  An edge-connected region uses that fallback if it contains a face whose f32 UV gradients overflow
  or underflow, or whose f32 UV orientation disagrees with the f64 orientation: it is reversed,
  or its determinant is nonzero where the f64 determinant is zero.
  Both paths read the stored glTF UVs (v down) with v negated, so an unmirrored mapping gets
  `w = +1`. The generated corner frames of a triangle with usable UV gradients
  share one handedness sign. With `compute_tangents`, a vertex shared by mirrored triangles keeps
  the first triangle's frame, so the stored signs of the other triangle can differ; use
  `compute_tangents_split` when both sides of a mirrored seam need their own frames. It splits only
  a mesh whose indices are in range, whose index count is a multiple of 3 and whose colors are
  empty or one per vertex; any other mesh gets the `compute_tangents` result. Corners whose copy
  would need an index above `u32::MAX` keep the first frame. Tangents
  are always finite; a non-finite normal counts as +Y.
- **UV unwrapping.** `unwrap::auto_unwrap` makes a non-overlapping layout per material, splitting
  vertices where charts meet. It checks the mesh against its size limits and its attribute data
  first and returns an error without changing the mesh when a check fails. Charts are projected
  and packed in `f64`. Overlapping projected interiors get separate charts. Stacked faces
  whose projected interiors overlap are moved apart into separate charts, and when a chart's overlap search runs out of its work
  budget, each of its remaining faces becomes its own chart. A mesh with many stacked faces, or
  one that exhausts the budget, can then fail with "UV charts cannot fit" where a layout with
  overlapping charts would fit. Padding uses the
  requested resolution, with a minimum resolution of 16. A layout that cannot fit returns an
  error without changing the mesh. Missing normals use area-weighted `f64` accumulation and normalization.
- **UV G-buffer.** `UvGBuffer` records, for each texel of one material's UV space, the triangle
  and barycentrics under the texel center; `surface_at` turns them into a position, normal and
  tangent frame. `UvGBuffer::new` returns an error for a side of 0 or above `MAX_SIDE` (16,384),
  for more than `MAX_TEXELS` texels (8,192 × 8,192), when the triangles touch more than
  `MAX_BAND_ENTRIES` bands of 32 rows in all, and when the memory cannot be reserved.
- **Primitives.** Sphere, rounded box, cube, cylinder, torus and plane with UVs and tangents, and
  the built-in scenes in `primitives::BUILTINS`. `primitives::cube` and `primitives::rounded_box`
  return `Result<Mesh>`. They reject non-finite or nonpositive dimensions and dimensions whose
  doubled half extents overflow. A box bevel must be finite and between zero and 95% of its
  smallest half extent; an invalid bevel returns `GeomError::Invalid`.
  Sphere and torus seam endpoints have identical positions and retain distinct UV endpoints.
  Cylinder caps share exact rim positions with the side, and rounded-box faces share exact boundary positions.
  Lathe profile lengths and direction normalization use `f64` before the UVs and normals are stored as `f32`.
- **BVH.** `Bvh` is a binned SAH tree on all three axes with a median split when no split beats a
  leaf. It answers closest-hit, any-hit and filtered ray casts, nearest-point queries and box
  queries. Ray and triangle tests run in double precision and sum a value exactly when it is too
  close to zero for its rounding error, so the edge-function signs that decide whether the ray
  crosses the triangle are exact and a ray nearly along a triangle keeps its hit distance. Slab
  intervals include a floating-point rounding margin, and subnormal intervals are
  checked again in double precision. Nearest-point queries skip triangles with no area and find
  nothing for a zero or negative cutoff distance or for a distance that rounds to infinity. They decide the
  nearest triangle exactly and round the distance and barycentrics once to `f32`, comparing at
  most `MAX_NEAREST_CONTENDERS` (64) triangles exactly per query. When more triangles than that
  lie within the double-precision rounding error of the nearest distance, the result is the
  triangle with the smallest double-precision squared distance whose exact distance is below
  the cutoff, and its distance and barycentrics are still the exact values rounded once to `f32`. That search checks at most `MAX_NEAREST_CONTENDERS` triangles with distinct
  corners exactly against the cutoff, plus one exact evaluation of the triangle it returns when that triangle was not among them, and then stops, so it can find nothing even when a triangle it did not check
  lies within the cutoff.
- **Camera.** `OrbitCamera` and `Ray` give an orbit view and picking rays. `frame` fits a square
  viewport and returns nothing: whenever framing fails, it leaves the camera unchanged without
  reporting it. `frame_with_aspect` fits a width-to-height aspect greater than 0.0001 and returns
  an error when the aspect or framed view is invalid; call it with aspect `1.0` to detect the
  failures that `frame` ignores.

`GeomError` is the error type: `OutOfMemory` for a failed reservation in an operation
whose docs name it, and `Invalid` for every other failure. It is `#[non_exhaustive]`, so a
`match` on it needs a `_` arm. `rayon` parallelizes the UV G-buffer, and `serde` serializes
`OrbitCamera`; both are always on.

## Origin

| Part | Source |
|---|---|
| `mesh.rs`, `bvh.rs`, `primitives.rs`, `gbuffer.rs`, `unwrap.rs`, `camera.rs` and their tests | TextureCraft `crates/geom` at [386630e](https://github.com/storytold/texturecraft/commit/386630ee85cb22679295b24013575d1aecb39ad2) |
| `Mesh::subdivided` and `subdivision_shares_edge_midpoints` | MaterialCraft `crates/geom/src/mesh.rs` at [3133062](https://github.com/storytold/materialcraft/commit/3133062968b8a1566eda12a357cb06062db16687) |

MikkTSpace comes from the `mikktspace` crate; its notice is in [ATTRIBUTION.md](ATTRIBUTION.md).

## Migration

| App | Status |
|---|---|
| TextureCraft | `texturecraft-geom` is the source. The app switches to this crate in its own pull request. |
| MaterialCraft | `materialcraft-geom` is the source of `subdivided`. The app switches in its own pull request. |

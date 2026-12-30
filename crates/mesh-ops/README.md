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
  `Mesh::extra_uvs` holds the UV layouts after the first one, one UV per vertex in each. Every
  operation that adds, copies or drops vertices carries them along, and
  `Mesh::remapped_extra_uvs` does the same for vertices a caller copies.
  `validate` rejects UVs beyond `MAX_UV` (1e6) in any layout.
  `validate`, `append`, `append_all`, `from_parts`, `try_flat_normals` and the free function
  `flat_normals` accept at most `MAX_TRIANGLES` (20 million) triangles. Each has a `_with_limit`
  form that takes another limit, up to `MAX_NUMBERED_TRIANGLES` for every mesh that `u32` triangle
  numbers can address. Where the indices become a submesh or new vertices, `u32` index counts
  allow a third of that.
  `map_material_uvs` and `map_material_uvs_with` map the UVs of one material. They compute the
  tangents again only when a UV changes and the mesh has tangents.
  `map_material_uvs_with_options` takes `UvMapOptions`: `keep_tangents` keeps the
  stored tangents, for a map that only moves the UVs or scales them by one positive factor, and
  `max_triangles` sets the triangle limit.
  All three return `GeomError::OutOfMemory` and leave the mesh's contents unchanged when memory cannot be reserved.
  The capacity of an array reserved before a later reservation failed can be larger. See `Mesh::map_material_uvs` for the exceptions.
  `uv_density` gives the mesh units per UV unit of a material, `bounds_of_material` its bounds,
  and `missing_seam_edges` the hard edges that its UV layout does not split.
  `same_paint_geometry` compares two meshes without their additional layouts.
- **Normals and tangents.** `Mesh::compute_normals` gives each vertex the area-weighted normal of
  its own triangles. `Mesh::smooth_normals` and `compute_smooth_normals` give it the normal of the
  whole surface at its position, so UV and material seams do not show; a card with a back face
  keeps one normal per side. `flat_normals` and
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
  positions or UVs, or whose largest absolute position or UV component is nonzero and outside 1e-6 to 1e6, gets per-corner tangents from f64 UV gradients instead of MikkTSpace. Vertices that no triangle uses do not count.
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
  Two consecutive triangles whose `Mesh::diagonals` mark their shared edge may go to MikkTSpace as
  one face with four corners, so a warped quad gets the frames of the original quad. See
  `Mesh::compute_tangents` for the attribute, geometry, UV gradient and work limits for joining.
  `try_compute_normals`, `try_smooth_normals`, `try_compute_smooth_normals`, `try_compute_tangents` and
  `try_compute_tangents_split` return `GeomError::OutOfMemory` and leave the mesh unchanged when memory cannot be reserved. The forms without `try_` end
  the process. MikkTSpace allocates its own working buffers, and a failed allocation there ends the process in both forms.
  See `Mesh::try_compute_tangents` for large meshes and the thread pool.
- **UV unwrapping.** `unwrap::auto_unwrap` makes a non-overlapping layout per material, splitting
  vertices where charts meet. The new layout replaces `uvs`, and the additional layouts keep their
  UVs. It checks the mesh against its size limits and its attribute data
  first and returns an error without changing the mesh when a check fails. Charts are projected
  and packed in `f64`. Overlapping projected interiors get separate charts. Stacked faces
  whose projected interiors overlap are moved apart into separate charts, and when a chart's overlap search runs out of its work
  budget, the parts already checked stay whole and each other face becomes its own chart. A mesh with many stacked faces, or
  one that exhausts the budget, can then fail with "UV charts cannot fit" where a layout with
  overlapping charts would fit. Padding uses the
  requested resolution, with a minimum resolution of 16. A layout that cannot fit returns an
  error without changing the mesh. Missing normals use area-weighted `f64` accumulation and normalization.
  A triangle with one corner far from the other two is projected along its own normal, whichever corner comes first.
  `auto_unwrap` accepts and produces at most 20 million vertices and accepts at most 4 million triangles, counting
  a triangle once for each submesh that lists it. `unwrap::auto_unwrap_with_limits` takes those limits as
  `UnwrapLimits`. `UnwrapLimits::UNLIMITED` allows at most `u32::MAX` vertices and `MAX_NUMBERED_TRIANGLES` triangles
  in the mesh. The submeshes may list up to `usize::MAX` triangles in all.
  Both return an error without changing the mesh when the memory for the layout or the new tangents cannot be reserved.
  The exceptions are MikkTSpace's own working buffer allocations and Rayon's thread pool
  allocations for starting threads and queuing work. See `Mesh::try_compute_tangents`.
  `unwrap::try_weld_ids` gives each vertex the id of its position and returns an error when the
  memory cannot be reserved. It replaces `unwrap::weld_ids`.
- **UV G-buffer.** `UvGBuffer` records, for each texel of one material's UV space, the triangle
  and barycentrics under the texel center; `surface_at` turns them into a position, normal and
  tangent frame. `UvGBuffer::new` returns an error for a side of 0 or above `MAX_SIDE` (16,384),
  for more than `MAX_TEXELS` texels (8,192 × 8,192), when the triangles touch more than
  `MAX_BAND_ENTRIES` bands of 32 rows in all, and when the memory cannot be reserved.
  `UvGBuffer::with_limits` takes those three limits as `GBufferLimits`, for wide strips and
  atlases of many tiles. `GBufferLimits::UNLIMITED` accepts sides up to `MAX_EXACT_SIDE`
  (2^29) and every texel and band count that fits in memory.
  `overlaps` counts the texels under overlapping triangles, each once. Triangles that hold a texel
  center on their edges or corners are compared exactly there, so an overlap of any width counts and
  a touch does not. The count stops at `u32::MAX`. `shared_surfaces` is true when a texel belongs to more than one surface, which
  includes parts that only touch without an indexed edge or corner in common.
- **Primitives.** Sphere, rounded box, cube, cylinder, torus and plane with UVs and tangents, and
  the built-in scenes in `primitives::BUILTINS`. `primitives::cube` and `primitives::rounded_box`
  return `Result<Mesh>`. They reject non-finite or nonpositive dimensions and dimensions whose
  doubled half extents overflow. A box bevel must be finite and between zero and 95% of its
  smallest half extent; an invalid bevel returns `GeomError::Invalid`.
  Sphere and torus seam endpoints have identical positions and retain distinct UV endpoints.
  Cylinder caps share exact rim positions with the side, and rounded-box faces share exact boundary positions.
  Lathe profile lengths and direction normalization use `f64` before the UVs and normals are stored as `f32`.
- **Shapes.** `primitives::try_shape` builds a `ShapeKind` (cuboid, sphere, plane, torus, cone or
  cylinder) from `ShapeParams`, with normals, UVs and tangents. It returns `GeomError::Invalid` for
  a size that is not finite and positive or whose half is 0 in `f32`, a torus tube not smaller than
  its radius or so thin that its cross-section rounds flat in `f32`, coordinates that overflow
  `f32`, a shape with a triangle that rounds to no area or turns against its normals in `f32`,
  and fewer than 3 segments,
  2 sphere rings or 3 torus tube sides, or more than `primitives::MAX_SHAPE_SEGMENTS` (2,048).
  `primitives::try_shape_with` takes `ShapeOptions`: `without_tangents` leaves the tangents out,
  and `allow_degenerate` accepts sizes of 0, a torus tube of any size and triangles that round to
  no area or turn over.
- **Triangulation.** `triangulate::triangulate` takes an outer contour and its holes as `[f64; 2]`
  points and returns `u32` triangles over the contours in order, by ear clipping as in Eberly's
  *Triangulation by Ear Clipping*
  (<https://www.geometrictools.com/Documentation/TriangulationByEarClipping.pdf>). A vertex where
  a contour goes straight on becomes a triangle without area, so every contour edge is an edge of
  one triangle. Contours that cross or touch, a hole outside the outer contour or inside another
  hole, repeated points, contours without area, a span over 1e150 and input past
  `triangulate::MAX_OUTLINE_VERTICES` (1,000,000 points), `MAX_OUTLINE_CONTOURS` (10,000) or
  `MAX_OUTLINE_WORK` (2^30 steps) return `GeomError::Invalid`. Every side-of-line decision takes
  the exact sign of the cross product unless a product of coordinate differences falls below the
  normal `f64` range. `triangulate::signed_area` gives twice the signed area of a contour.
  `triangulate::triangulate_best_effort` gives the same triangles for contours that `triangulate`
  accepts, and also triangulates contours that cross, touch, repeat points or fold. Its triangles
  can then overlap or run clockwise, and past `MAX_OUTLINE_WORK` it finishes with a fan of
  triangles instead of an error. It keeps the checks for finite points, the span, the point count
  and the contour count.
- **Outlines.** `outline::group_contours` groups closed contours into `Outline`s by nesting depth;
  `outline::group_largest_contours` keeps the 10,000 largest instead of returning an error for
  more. A hole may touch its outer contour when grouped, and `extrude` rejects it, so such a hole
  has to be moved off it or merged into it first. `outline::extrude` builds a beveled solid from
  outlines in a y-down plane: the front cap at z = 0 facing -z, the back cap at the depth facing
  +z, with a `BevelStyle` bevel. `extrude_surfaces` splits it by `OutlineSurface`, and the
  `_stacked` forms move it `outline::STACK_GAP` (0.02) per level towards -z before the conversion
  to `f32`. Caps and walls share positions, so the solid is closed when welded by position. A
  bevel that turns a cap inside out, geometry that collapses once converted to `f32`, and an
  output over `MAX_TRIANGLES` vertices or triangles return `GeomError::Invalid`.
  `outline::extrude_best_effort` and `extrude_surfaces_best_effort` take the stacking level too and
  build the same mesh where the strict functions build one. They also build outlines whose
  contours cross or touch and bevels that are too wide, such as those of small text; that mesh can
  cross itself and have open edges. `outline::group_contours_best_effort` counts a contour as
  inside every larger one that holds its first point, even where the two cross.
- **BVH.** `Bvh` is a binned SAH tree on all three axes with a median split when no split beats a
  leaf. It answers closest-hit, any-hit and filtered ray casts, nearest-point queries and box
  queries. `Bvh::new` takes a `Mesh`, and `Bvh::try_from_triangles` takes loose triangles with the
  index to report for each and returns `GeomError::OutOfMemory` when the tree cannot be reserved.
  `Bvh::write_to` writes a tree without the corners, and `Bvh::read_for` reads it back for the
  same mesh. `Bvh::write_to` can write a tree with no triangles or only part of a mesh. `Bvh::read_for` refuses
  those trees. It requires every triangle that `Bvh::new` keeps for the given positions and indices
  to appear exactly once, inside the bounds of its nodes. `Bvh::depth` gives the number of levels,
  for a traversal with a fixed stack.
  `closest_where` and `occluded_where` pass each candidate `WideHit` with its `f64` ray parameter
  and barycentric weights to a test. They report each box they open, so a
  caller can count and stop the search. `signed_volume` tells on which side of a triangle's plane a
  point lies, with an exact sign. `plane_order` tells which of two triangles' planes a line meets
  first, exactly. Ray and triangle tests run in double precision and sum a
  value exactly when it is too close to zero for its rounding error, so the edge-function signs that decide whether the ray
  crosses the triangle are exact and a ray nearly along a triangle keeps its hit distance. The `f32`
  rejection skips the `f64` triangle test only when two edge functions have opposite signs and
  both magnitudes exceed the `f32` error bound. Slab intervals include a rounding margin. The
  subnormal retry in `f64` runs only when the interval ends at or ahead of the origin.
  Nearest-point queries skip triangles with no area and find
  only points closer than the cutoff distance: a point exactly at the cutoff is left out, so a zero
  or negative cutoff finds nothing. A distance that rounds to infinity finds nothing. Certified
  bounds in `f32` and then in `f64` leave out the triangles that cannot be the nearest. The queries
  decide the nearest triangle exactly and round the distance and barycentrics once to `f32`, comparing at
  most `MAX_NEAREST_CONTENDERS` (64) triangles exactly per query. When more triangles than that
  lie within the double-precision rounding error of the nearest distance, the result is the
  triangle with the smallest double-precision squared distance whose exact distance is below
  the cutoff, and its distance and barycentrics are still the exact values rounded once to `f32`. That search checks at most `MAX_NEAREST_CONTENDERS` triangles with distinct
  corners exactly against the cutoff, plus one exact evaluation of the triangle it returns when that triangle was not among them, and then stops, so it can find nothing even when a triangle it did not check
  is closer than the cutoff.
- **Camera.** `OrbitCamera` and `Ray` give an orbit view and picking rays. Constrained rotation
  (the default) keeps the horizon level and stops at ±89° of pitch. `set_free(true)` switches to
  free rotation, where `orbit` turns the camera about its own axes, and `set_angles` levels it
  again. `project_with_view_projection` projects many points with one matrix. `frame` fits a square
  viewport and returns nothing: whenever framing fails, it leaves the camera unchanged without
  reporting it. `frame_with_aspect` fits a width-to-height aspect greater than 0.0001 and returns
  an error when the aspect or framed view is invalid; call it with aspect `1.0` to detect the
  failures that `frame` ignores.

`GeomError` is the error type: `OutOfMemory` for a failed reservation in an operation
whose docs name it, and `Invalid` for every other failure. It is `#[non_exhaustive]`, so a
`match` on it needs a `_` arm. `rayon` parallelizes the UV G-buffer, and `serde` serializes
`OrbitCamera` and `outline::BevelStyle`; both are always on.

## Origin

| Part | Source |
|---|---|
| `mesh.rs`, `bvh.rs`, `primitives.rs`, `gbuffer.rs`, `unwrap.rs`, `camera.rs` and their tests | TextureCraft `crates/geom` at [386630e](https://github.com/storytold/texturecraft/commit/386630ee85cb22679295b24013575d1aecb39ad2) |
| Additional UV layouts, `smooth_normals`, quad tangents, `missing_seam_edges`, `uv_density`, `bounds_of_material`, `same_paint_geometry`, free camera rotation, `shared_surfaces` and their tests | TextureCraft `crates/geom` at [b7ce09a](https://github.com/storytold/texturecraft/commit/b7ce09a047) |
| `Mesh::subdivided` and `subdivision_shares_edge_midpoints` | MaterialCraft `crates/geom/src/mesh.rs` at [3133062](https://github.com/storytold/materialcraft/commit/3133062968b8a1566eda12a357cb06062db16687) |
| `triangulate.rs`, `outline.rs`, `try_shape` and their moved tests | EffectCraft `crates/model/src/triangulate.rs`, `extrude.rs`, `prim.rs` and `tests.rs` at [fae7ad7](https://github.com/storytold/effectcraft/commit/fae7ad76412f29b104a4f070373020f70bd9b479) |

MikkTSpace comes from the `mikktspace` crate; its notice is in [ATTRIBUTION.md](ATTRIBUTION.md).

## Migration

| App | Status |
|---|---|
| TextureCraft | `texturecraft-geom` is the source. The app switches to this crate in its own pull request. |
| MaterialCraft | `materialcraft-geom` is the source of `subdivided`. The app switches in its own pull request. |
| EffectCraft | `effectcraft-model`'s `triangulate`, `extrude` and `prim` modules are the source of `triangulate`, `outline` and `try_shape`. The app switches in its own pull request. |

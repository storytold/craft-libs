# craft-raster3d

A CPU renderer for a prepared 3D scene. A `Scene` holds world-space triangles, their materials and
textures, lights, an optional environment light and shadow maps, as plain arrays. The crate clips,
rasterizes and shades the scene into premultiplied linear RGBA and camera depth, renders the shadow
maps of its lights, box-filters a supersampled result to output size and converts linear pixels to
the sRGB transfer curve. It also fits a camera to a box or to a scene's drawn vertices and writes
the camera's transforms into the scene. It has no UI, does no file or network I/O and has no
`unsafe` code. Building a scene from an app's document (layers, cameras, models, text) stays in the
app.

- **Cameras.** `Camera::fit(&bounds, direction, up, perspective, aspect)` frames the eight
  corners of a `Bounds` box, and `Camera::fit_scene(&scene, ...)` frames every vertex of the
  scene's drawn triangles, so an oblique view is not padded by empty box corners. Both look along
  `direction` with a 30° vertical field of view (`FIT_FOV_Y`) or an orthographic projection, aim
  at the middle of the points' projection, and keep 5% clear on each side of the tighter image
  axis, where `aspect` is width over height as in `gluPerspective`
  (<https://registry.khronos.org/OpenGL-Refpages/gl2.1/xhtml/gluPerspective.xml>). For a box of zero
  size the fit takes a radius of 1 as the fallback for its calculations: the smallest distance
  and image height are 0.001 and an orthographic eye stands 2 from the target. The corners still
  coincide, so an orthographic image of a point is 0.001 high. `Camera::apply(&mut scene)` writes
  `Scene::view` (rows right, up and forward, with right = forward × up), `Scene::clip`,
  `Scene::eye`, `Scene::cam_fwd` and `Scene::ortho` for the scene's raster aspect ratio. A
  perspective camera's near plane is 1/10,000 of the eye-to-target distance and it has no far
  plane; an orthographic camera's depth range holds the scene's drawn vertices, so it is applied
  again after the drawn set changes (a moved vertex, a changed index or a material made visible).
  `apply` leaves the index order as it is, and the rasterizer blends the transparent range in that
  order, so a caller that sorts transparent triangles by depth sorts them again for a new view.
  A fit checks its points against the basis of the camera it returns, whose eye is rounded to
  `f64`: an orthographic camera that the rounding leaves short of a point is widened around the
  same target, and a perspective camera that leaves a point outside its view or short of its near
  plane is an error. A fit whose `f32` transform, as `apply` writes it for an image of the given
  aspect ratio, would clip a point is an error too; the check covers points and clip rows that fit
  `f32`, and a scene fit is an error if its transforms fail `apply`'s checks at the given aspect
  ratio, including an orthographic depth scale that is not normal in `f32`, or if the drawn points'
  projected extent on either image axis collapses in `f32` but differs in `f64`. An orthographic camera's depth row
  leaves out the eye's offset, so a distant eye keeps the depth order of nearby surfaces. Bounds that are not finite or whose minimum is above the maximum, an
  aspect ratio that is not positive and finite, a view direction that is zero or not finite, an
  up direction that is zero, not finite or parallel to the view
  (<https://registry.khronos.org/OpenGL-Refpages/gl2.1/xhtml/gluLookAt.xml>), a field of view
  outside 0 to 180 degrees, an orthographic height that is not positive and finite, a scene with
  no drawn vertex, and an eye, extent, transform or near plane outside `f64` or `f32` (or an eye
  that rounds onto its target in `f64`, an eye that leaves the target short of the near plane in
  the `f32` transforms, or an image axis whose clip row rounds to zero in `f32`) are a
  `RenderError::BadCamera`. `apply` leaves the scene as it was
  on an error.
- **Rendering.** `try_render(&scene, &limits)` returns a `Target` at the scene's raster size:
  premultiplied linear RGBA and the camera-space depth of the nearest opaque surface, infinity where
  no opaque surface is drawn. `Scene::clip` maps world to clip space with reversed depth (a larger
  normalized device z is nearer); `Scene::view` maps world to camera space, and its third row gives
  the depth. Rows are rasterized one band of 16 rows at a time, or on several threads with the
  `parallel` feature.
- **Clipping.** Triangles are clipped against the depth range `0 ≤ z ≤ w` before the perspective
  divide, the clip volume WebGPU uses
  (<https://www.w3.org/TR/webgpu/#coordinate-systems>), and against a guard band of
  `GUARD_BAND × w` (1024) in x and y. A triangle inside the band is not clipped in x or y. When the
  depth clip in `f32` overflows between far-apart corners, the triangle is clipped against every
  plane in `f64` instead.
- **Coverage.** One sample at each pixel center. A pixel on an edge shared by two triangles belongs
  to the triangle for which the edge is a top or left edge, the rule Direct3D documents
  (<https://learn.microsoft.com/en-us/windows/win32/direct3d11/d3d10-graphics-programming-guide-rasterizer-stage-rules>).
  Positions, normals, texture coordinates and tangents are interpolated with perspective-correct
  weights (<https://www.w3.org/TR/webgpu/#coordinate-systems>).
- **Passes.** The first `Scene::opaque_count` indices are opaque triangles. Visibility is resolved
  first and each pixel is shaded once; where the visible fragment is discarded (an alpha test or the
  back face of a single-sided material), the nearest surviving fragment under the pixel is shaded
  instead. The remaining indices are transparent triangles, which the caller sorts back to front.
  Each is shaded per fragment, depth-tested against the opaque surfaces and blended over them. A
  triangle whose material is shadows-only belongs in the transparent range; `try_render` returns an
  error for one in the opaque range unless its material's `visible` is false.
  Other visible materials for which `Material::transparent()` is true also belong in the
  transparent range; `try_render` returns `BadMaterial` for one in the opaque range.
- **Facing.** A triangle whose screen-space winding is negative with y down
  (counterclockwise on the screen) faces the camera. A material with `double_sided` false does not
  draw back faces; a double-sided material shades a back face with its normal reversed.
- **Shading.** Direct light uses the Cook-Torrance BRDF with the GGX distribution, the
  Smith-Schlick geometry term with `k = (roughness + 1)² / 8` and Schlick's Fresnel, with a Lambert
  diffuse lobe weighted by `(1 − F)(1 − metallic)`, as in Karis, *Real Shading in Unreal Engine 4*
  (SIGGRAPH 2013,
  <https://de45xmedrsdbp.cloudfront.net/Resources/files/2013SiggraphPresentationsNotes-26915738.pdf>).
  Roughness is shaded as at least 0.03. Light colors are the irradiance on a surface facing the
  light, so π is folded into the light intensity. Parallel, spot and point lights have no falloff,
  a smooth falloff or a clamped inverse-square falloff. The environment light reads an irradiance
  map for diffuse light and a chain of radiance levels by roughness for specular light, with
  Karis's analytic environment BRDF for mobile
  (<https://www.unrealengine.com/en-US/blog/physically-based-shading-on-mobile>). Materials take a
  base color, metallic-roughness, normal, occlusion and emissive texture, an alpha mode (opaque,
  mask or blend), and weights for the diffuse lobe, the dielectric reflectance and the ambient light.
  In mask mode a fragment whose material alpha (the base alpha times the base texture's) is below
  the cutoff is discarded, and a fragment that passes is drawn with the layer's opacity alone, so
  at an opacity of 1 it is fully opaque
  (<https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#alpha-coverage>). In blend mode the
  alpha is the material alpha times the opacity.
- **Textures.** `Scene::texels` holds linear straight RGBA, row-major from the top row, and each
  `TexInfo` gives a texture's offset, size and wrap modes (repeat, clamp or mirror). `sample` is a
  bilinear lookup with texel centers at +0.5.
- **Shadow maps.** `try_shadow_maps(&mut scene, draft, &limits)` renders the light-space depth of
  every triangle whose material casts shadows into one map per parallel light, one per spot light
  (six for a wide spot light, below), six per point light and one orthographic map for the environment light's dominant direction, for every
  light whose `shadow` is 0 or more. The shader compares each receiver with the nearest depth in the map
  (<https://developer.nvidia.com/gpugems/gpugems/part-ii-lighting-and-shadows/chapter-11-shadow-map-antialiasing>)
  over a jittered grid of 5 × 5 to 10 × 10 taps, each a bilinear comparison against the receiver's
  plane. A spot or point light's maps hold casters at a light-space depth of 0.001 or more, and a
  receiver at that depth or nearer is not shadowed. A spot light's map covers its outer cone's half
  angle plus 0.05 radians. A spot light whose half angle with that margin is over 1.45 radians
  (about 83°) gets six maps, as a point light does. A masked caster drops texels whose material alpha is below the
  material's cutoff, as shading does. A blended caster drops texels whose alpha times the opacity
  is below 0.5. A masked or blended caster without a base texture is tested the same way with its
  material's alpha. An opaque-mode or masked caster with an opacity below 0.5 casts no shadow.
  `shadow_map_size` gives one map texel per
  raster pixel (supersampled pixels when `ssaa` is above 1, as EffectCraft sizes them) to a power
  of two from 512 to 4096 (512 for a draft render), and
  `shadow_point_face_size` caps a cube face at 2048. `shadow_sizes` keeps a scene within
  `MAX_SHADOW_TEXELS` (26,000,000) by halving the largest map above its floor (512, or 128 for a
  cube face), the earliest light first on ties, and then dropping the last lights' maps.
  `try_env_shadow_map` builds the environment light's map. A second call of `try_shadow_maps`
  replaces the maps of the first, and gives the same maps and marks. Its depth tests (one per
  caster and map, plus each caster's bounding box in each map) are limited by `max_work`, and on
  an error it leaves the scene as it was. The bounding boxes of casters that are skipped for their
  material's alpha or opacity are not counted: a masked or blended caster without a base texture
  whose alpha fails its test, a masked or blended caster with a base texture whose base alpha
  times the opacity (the base alpha alone when masked) is 0 under a cutoff above 0, and an
  opaque-mode or masked caster with an opacity below 0.5.
- **Resolve and encoding.** `try_resolve(&target, k)` averages each `k × k` block of premultiplied
  pixels with equal weights, and takes the mean depth of the block's covered pixels, infinity where
  none is covered; a pixel whose `f32` sums overflow, and every pixel when a block holds more than
  256 subsamples (`k` over 16), is averaged in `f64`. `try_encode(&mut image)` divides each color by alpha, applies the sRGB transfer
  function of CSS Color 4 (<https://www.w3.org/TR/css-color-4/#color-conversion-code>), a linear
  segment up to a magnitude of 0.0031308 and a 1/2.4 power above it, with a negative color keeping
  its sign, multiplies by alpha again and leaves alpha linear. `srgb_to_linear` decodes a negative
  value the same way. Pixels with alpha of 1e-6 or less are left as they are. `try_render_cpu` renders and
  resolves by `Scene::ssaa`, and rejects a factor that does not divide the raster size before it
  renders. At a factor of 1 the renderer's color and depth buffers become the result, so the resolve
  allocates nothing.
- **Auxiliary outputs.** `try_render_with_aux`, `try_resolve_aux` and `try_render_cpu_with_aux`
  return the same color as `try_render`, `try_resolve` and `try_render_cpu`, bit for bit, and
  `AuxPlanes`: three planes at the color's size, row-major from the top row, that describe one
  surface per pixel. `depth` is the surface's camera depth (`f32`, the units of `Scene::view`),
  infinity where empty. `normal` is its unit normal in view space, `[0, 0, 0]` where empty: the
  vertex normal interpolated in `f64`, with exact expansion terms through the transform on cancellation
  (one of length 1e-20 or less is read as `[0, 0, −1]`),
  reversed on a back face, turned by the inverse transpose of the upper-left 3 × 3 of `Scene::view` and
  normalized, so it stays perpendicular to the surface when the view scales axes unequally or
  shears; normal textures are not applied. `part_id` is the `Scene::part_ids` entry of the
  surface's triangle (`u32`), or `NO_PART` (`u32::MAX`) where empty; a triangle cut by clipping keeps its ID. Only a fragment that
  adds alpha above 0 can be the surface: the nearest opaque surface drawn at the pixel, including
  the one found under a discarded fragment, or a nearer transparent fragment; of several such
  fragments the nearest is kept. Equal `f32` camera depths are compared in `f64` with a rounding
  bound and an exact expansion fallback. Normalized depths are compared by cross-multiplying
  their total original-vertex weights, without the view translation during rendering.
  Equal normalized depths keep the earlier surface.
  `depth` therefore differs from `Target::depth`, which holds opaque surfaces only. The
  resolve copies the depth, normal and part ID of one subsample of each block, the one with the
  smallest depth (the first in row-major order on ties), so it does not average depths across
  surfaces or mix IDs; a pixel holds one ID, not every surface that covers part of it. The auxiliary
  resolve does not allocate a mean-depth buffer.
  `try_render_with_aux` and `try_render_cpu_with_aux` need one part ID per triangle, none of them
  `NO_PART`, and, for a scene with a triangle, a view whose upper-left 3 × 3 is invertible.
  `try_resolve_aux` takes no scene: it needs a factor that divides both sides, as `try_resolve`
  does, and planes that each hold width × height values. The other functions do not read
  `Scene::part_ids` and do not allocate the planes.
- **Ray tracing.** With the `ray-trace` feature, `try_ray_trace(&scene, &options, &limits, &progress)`
  renders the same `Scene` into the same `Target` with rays in place of rasterization and shadow
  maps. `RayTraceOptions::samples` (1 to 4096, default 16) is the number of camera rays per pixel,
  and each pixel is their mean, so `Scene::ssaa` can stay at 1. At every surface a sample draws, it
  casts one ray to each light and to the environment light's dominant direction, for a light whose
  `shadow` is 0 or more, and, when `ambient_distance` is above 0, one ray over the hemisphere of the
  surface. A shadow caster within `ambient_distance` keeps the ambient and environment light of that
  ray from the surface. `light_radius` (world units, for point and spot lights) and `light_angle`
  (radians, for parallel lights and the environment) give the lights a size, and with it soft
  shadows that widen with the distance from the caster; both default to 0, which gives sharp
  shadows. They take the place of `shadow_diffusion`. Casters are the triangles whose material casts
  shadows, with the alpha tests of the shadow maps, and `shadow_darkness` applies as in the
  rasterizer. A shadows-only surface shows the strongest shadow of each sample. Facing, materials,
  textures, the alpha test and the direct and environment light are the rasterizer's own code. The
  transparent triangles can be in any order: a ray blends them by distance, and those that lie on one
  another in no set order. Surfaces reflect the
  environment image and do not reflect one another, light does not bounce between surfaces, and a
  smooth-shaded mesh that casts shadows shows its flat triangles where the light grazes it. There
  are no auxiliary outputs.
  `progress` receives the finished and the total number of camera rays, at least once per 256 pixels,
  and stops the render with `RenderError::Canceled` when it returns false. It is not called while the
  triangle tree is built. An option out of range is `BadRayTraceOption`, a clip transform that cannot
  be inverted is `BadTransform`, and `Limits::max_ray_work` (`MAX_RAY_WORK`, 2^38) bounds the rays,
  the boxes of the triangle tree they open and the triangles they are tested on.
  The memory for the tree (`craft-mesh-ops`' `Bvh`) is reserved fallibly. The same scene, options and
  platform give the same image with or without `parallel`. Rays start at `f32` positions, measured
  from the scene's center when it is far from the origin. A pixel smaller than an `f32` step of the
  scene's extent can sample a neighboring position, and a caster closer to a surface than such a step
  may not shadow it.
- **Limits.** `Limits` caps the raster pixels (`MAX_RENDER_PIXELS`, 2^24), the triangles of a
  scene (`MAX_RENDER_TRIANGLES`, 2^24), its vertices, used or not (`MAX_RENDER_VERTICES`, 2^24), the lights
  (1024) and the coverage tests of the visibility, transparent and fallback passes (`MAX_RENDER_WORK`, 2^31).
  `Limits::check` and `Limits::check_geometry` give the error for a raster size or a triangle and
  vertex count without allocating. A failed screen-triangle reservation returns `OutOfMemory`. Preparation
  counts every clipped triangle's bounding-box pixels plus one per triangle; fallback tests count
  during rendering. `try_render`, `try_render_cpu` and
  `try_shadow_maps` check the scene first and return a `RenderError` before they allocate a target
  or a map: a zero side, a size over the limits, a side over 2^30, a buffer over `isize::MAX` bytes, a light whose shadow map does not
  exist (`try_render`; a mark of −1 means no shadow), an index list that is not whole triangles, an index, material
  or texture that does not exist, an environment light with no radiance level or with a level or
  irradiance map that does not exist, a texture or shadow-map span past its array, a value that is
  not finite, a material or texel alpha, a material opacity, metallic, roughness or occlusion
  strength, a shadow darkness or an environment
  light's key outside 0 to 1, a negative shadow diffusion or shadow-map radius, a parallel or spot light direction or an environment light direction
  (other than zero) whose length differs from 1 by more than 0.001, a spot light whose inner cone
  cosine is below its outer one, a light kind or falloff mode
  or alpha mode other than 0 to 2, or a clip-space position past `f32`. `try_render` also returns
  `ShadowsOnlyOpaque` for a triangle in the opaque range whose material is shadows-only and
  visible, `BadMaterial` for any other visible transparent material in the opaque range, and
  `BadPixel` when a rendered color or depth overflows `f32` (finite inputs near the top of its
  range). `try_shadow_maps` also returns an error when a map's view or a caster's
  light-space corners would not fit `f32` (vertices far from the origin).
  `try_env_shadow_map` returns an error for inputs out of range and for a map that would hold a
  value that is not finite. `try_resolve` and `try_encode` take no `Scene` and check only their
  own inputs. `try_resolve` returns an error for a factor that is zero or does not divide both
  sides and for buffers of the wrong length; a target with a zero side resolves to an empty image.
  `try_encode` returns an error for an image whose buffer does not hold width × height pixels, a
  pixel that is not finite, an alpha below 0 or above 1 (beyond 1e-4 of rounding), or a color whose
  division by alpha overflows, and changes no pixel then; the error names the first such pixel. The renderer holds 40 bytes per raster
  pixel (color, depth and visibility) and up to seven clipped triangles of about 140 bytes per
  scene triangle. That is the baseline: while its opaque pixels are shaded, each active band of 16
  rows also holds a discard flag of 1 byte per pixel, and a band that has a discarded pixel holds a
  candidate fragment of 28 bytes per pixel. With auxiliary
  outputs, each active band holds `size_of::<Option<AuxSurface>>()` bytes per pixel for depth
  comparisons (currently 56) and another 16 bytes per pixel during fallback shading for triangle
  indices and weights. The auxiliary planes hold
  20 bytes more per raster pixel, and at a factor above 1 `try_render_cpu_with_aux` also holds 36
  bytes per output pixel for the resolve. The byte check is the same at every
  factor: it reserves the 72 band bytes for every raster pixel, for a total of 136 bytes per raster
  pixel plus 36 bytes per resolved output pixel. This sum must fit
  `isize::MAX` bytes, or the call returns `TooLarge` before it allocates. `try_render_with_aux`
  returns `BadPartIdCount`, `ReservedPartId` or `BadTransform` for the part IDs and view above, and
  `BadPixel` when an auxiliary depth overflows `f32`; `try_resolve_aux` returns `BadDataLength` for
  a plane of the wrong length. Targets, images, auxiliary planes, shadow maps and the working
  buffers that grow with the raster or the vertex or triangle count are reserved fallibly: when a
  reservation fails, the `try_` function returns `OutOfMemory`. A triangle's clipped polygon, at
  most nine corners, and the shadow pass's lists of lights and maps, a few entries per light, are
  allocated as usual. The search for a
  surviving fragment under discarded opaque pixels visits each opaque triangle's bounding box
  once more, so it runs no more coverage tests than the visibility pass. Its tests count toward
  `max_work`, and it can return `TooMuchWork` after the target is allocated.
- **wasm32.** `tests/it/headless.rs` renders a scene lit by an environment from `craft-pbr`, with
  shadow maps, an alpha-masked card and a blended card, natively and as a wasm32 module under
  Node.js. The shadow texels, the depth and the encoded image at 8 bits per channel hash to the
  same constants on x86_64 Linux and in the module; other targets run only its coverage and
  behavior checks. Natively, Rust's `acos`, `atan2`, `exp2`, `log2`, `powf`, `sin` and `cos` call
  the platform's math library, and on wasm32 they call Rust's own, so the encoded `f32` colors
  can differ by a few units in the last place. With
  `wasm-bindgen-test-runner` of the `wasm-bindgen` version in `Cargo.lock` on the path:

  ```sh
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    cargo test -p craft-raster3d --target wasm32-unknown-unknown --test it headless::
  ```

  The `headless_scene` example renders the same scene as a program. Built for wasm32, it is a
  module with no imports that exports `main` and its memory. An ignored
  test in `tests/it/headless.rs` checks its import list with `craft-wasm`, runs it in `wasmi`, and
  requires both hashes to match and the memory to stay at or under 128 pages (8 MiB). The module
  must be at least as new as every file in `src`, craft-pbr's sources in `../pbr/src` (except
  `convert_materialx.rs` and `convert_mesh.rs`, which the example does not build), the example,
  and `tests/it/headless/scene.rs`. Rebuild the example after changing any of those files. Run
  these commands from the workspace root:

  ```sh
  cargo build -p craft-raster3d --release --target wasm32-unknown-unknown --example headless_scene
  CRAFT_RASTER3D_HEADLESS_WASM="$PWD/target/wasm32-unknown-unknown/release/examples/headless_scene.wasm" \
    cargo test -p craft-raster3d --test it headless:: -- --ignored
  ```

  This path assumes the default target directory; with `CARGO_TARGET_DIR` set, the module is under that directory instead.
- **Features.** `parallel` rasterizes bands of rows, resolves and encodes rows and pixels, and
  renders shadow maps on several threads with rayon. The default build is serial and builds for
  `wasm32-unknown-unknown`. Every output is the same either way. When several bands of rows or
  shadow maps fail, the serial build returns the first one's error and the threaded build the
  error of one of them, and the `needed` count of `TooMuchWork` from the fallback search or the
  shadow maps can differ, since each thread stops counting at its own point. `ray-trace` adds
  `try_ray_trace` and the dependency on `craft-mesh-ops`; `parallel` runs it on several threads too.

## Origin

The renderer comes from EffectCraft's `crates/render/src/three_d/adv.rs` (`resolve`, `encode`,
`render_cpu`), `adv/raster.rs`, `adv/shade.rs` and the scene types of `adv/scene.rs`, at
`2f16feb12f`. `tests/it/differential.rs` runs a copy of EffectCraft's code with the alpha-mask
change of storytold/effectcraft#4075 applied on the scenes in that module, and for those scenes
every shadow texel, raster pixel, depth, resolved pixel and encoded pixel matches EffectCraft's bit
for bit, except colors lit by a spot light: the cone test normalizes the spot axis, so where its
`f32` length is not exactly 1 a spot-lit channel can differ by about 1e-6. In that module's lit
scenes, 17 to 155 raster pixels differ at 1× supersampling and 268 at 2×, by at most 1.32e-6,
and the tests allow 2e-6. Each test prints the
FNV-1a hashes of both sides' outputs. Other valid scenes can differ
through the changes listed below, for example where triangles leave the guard band or reach the
far plane, where depth-range crossings lie within 1/4096 of an edge from its inside corner, where
a corner's `1/w` overflows `f32`, where
texture coordinates times the texture's width or height reach 2^23 in magnitude, where normals'
squared lengths, squared distances from fragments to point and spot lights, or casters'
light-space coordinates times a map's focal length overflow `f32`, where shadow-casting spot
lights' outer cones are over 1.40 radians wide, where resolve blocks hold more than 256
subsamples, where shadows-only materials do not receive shadows, where fragments under discarded
opaque pixels leave the depth range, where blended casters have no base texture, where
opaque-mode and masked casters have an opacity below 0.5, where casters reach within 1 unit of
light-space depth of a spot or point light, where an inverse-square point or spot light's radius is
between 0 and 1, where an encoded color is negative, and where a
texture is sampled between large finite texels of opposite signs. Halfway between red values of
`3e38` and `−3e38`, for example, the sampler here returns red 0 and EffectCraft's interpolation
overflows `f32`.
Changes from those files:

- Scenes, resolve factors and pixels are checked. `Limits` bounds sizes, triangles, lights and
  coverage work. Scene and size checks precede target allocation. Preparation can allocate clipping
  and triangle buffers before a work-limit error. EffectCraft panicked on an index or a material
  reference that did not exist, an alpha-masked caster whose texture did not exist, an environment
  level range that overflowed, a zero raster width and a resolve factor of 0. It returned a cropped
  image for a factor that did not divide the size, NaN or infinite pixels for values that were not
  finite, and black environment light for levels that did not exist.
- Targets, images, shadow maps and the working buffers that grow with the raster or the vertex
  or triangle count are reserved fallibly, and a failed reservation gives `OutOfMemory`. EffectCraft's allocations
  stopped the process when memory ran out.
- Triangles are clipped against the guard band, and clipped in `f64` when the depth clip in `f32`
  overflows. EffectCraft clipped only the depth range, so a triangle with corners far past the
  viewport that crossed the depth range could be dropped. Triangles leaving the band can shade
  differently at their edges. A guard-band crossing is interpolated from the corner nearer the
  plane, and a depth-range or spot-map near-plane crossing within 1/4096 of an edge from its
  inside corner is interpolated from that corner. EffectCraft interpolated from the edge's first
  corner, which put the crossing on the inside corner when the other corner was far away, and
  dropped part of the triangle or the shadow caster.
- `try_shadow_maps` replaces the scene's maps and shadow texels, and reads any `shadow` of 0 or
  more as a request, so the indices one call writes request the same maps from the next.
  EffectCraft appended texels to those of an earlier call, which shifted every map's offset, and
  read only 0 as a request, so a second call kept maps only for the light whose first map was
  map 0.
- The search for a surviving fragment under a discarded opaque pixel visits the triangles in the
  same order over their bounding boxes. EffectCraft searched every triangle of the pixel's band of
  16 rows for each such pixel, which the work limit could not bound. The search takes only
  fragments inside the depth range, as the visibility pass does; EffectCraft also took a fragment
  whose interpolated depth rounded past 1.
- A shadows-only material that does not receive shadows draws nothing. EffectCraft drew the
  shadows on it.
- A triangle in the opaque range whose material is shadows-only and visible is an error.
  EffectCraft shaded it in the opaque pass, which wrote its shadow color and its depth and hid the
  surfaces behind it. Its scene builder puts shadows-only triangles in the transparent range, so its scenes pass.
- A texture coordinate whose value times the texture's width or height reaches 2^23 is scaled to
  texels in `f64`, after a repeated or mirrored axis reduces it by its period. EffectCraft scaled
  it in `f32`, which dropped the half-texel shift there, and from 2^24 saturated the texel index,
  which picked a texel off the wrap period. A shadow caster's texture coordinate whose
  perspective interpolation overflows `f32` (a large coordinate times a corner's 1/depth) is
  interpolated in `f64`; EffectCraft's was infinite, and its alpha test read a texel off the wrap
  period.
- A negative color is encoded on the sRGB curve with its magnitude choosing the segment and its
  sign kept, as CSS Color 4's conversion code does. EffectCraft put every negative value on the
  linear segment, so red −0.25 encoded to −3.23 instead of about −0.537.
- A normal whose squared length overflows `f32`, and the direction to a point or spot light whose
  coordinate difference or squared distance overflows `f32`, are normalized in `f64`. EffectCraft divided them by an
  infinite length, so the surface took no direct light.
- A caster corner or a receiver whose light-space coordinate times the map's focal length overflows
  `f32` is projected in `f64`. EffectCraft's map coordinates for it were infinite.
- A spot light whose outer cone's half angle plus 0.05 radians is over 1.45 radians gets six maps,
  as a point light does. EffectCraft gave it one map 1.45 radians wide, so receivers in the rest
  of the cone were not shadowed.
- An inverse-square point or spot light whose radius is between 0 and 1 takes a radius of 1 for both
  its full-strength plateau and its falloff, so its distance factor never exceeds 1. EffectCraft kept
  the plateau at the radius and divided 1 by the distance beyond it, so a fragment between the radius
  and 1 unit from the light took more than the light's full strength.
- A resolve block of more than 256 subsamples is averaged in `f64`. EffectCraft summed every block
  in `f32`, which dropped the low bits of each sample as the sum grew (a 1024 × 1024 block of 0.7
  resolved to 0.6927), and its `f32` count of covered subsamples stopped at 2^24, which raised the
  mean depth.
- A clipped corner whose `1/w` overflows `f32` (a clip transform scaled near `f32`'s smallest
  values) is projected in `f64` instead of dropping its triangle, and a drawn pixel whose camera
  depth overflows is an error.
- A texture lookup computes its texel offset in `i128`, so `sample` on a texture whose sides
  are near `u32::MAX` reads a missing texel as transparent black.
- A texture or shadow-map lookup at a coordinate past `i64` saturates instead of overflowing, and
  a texture coordinate that is not finite is taken as the largest finite one, so the sample stays
  finite. A channel whose bilinear interpolation between large finite
  texels overflows `f32` is interpolated in `f64`.
- A receiver more than its filter reach plus one texel outside a shadow map is unshadowed before
  the filter runs. EffectCraft's tap jitter scaled the map coordinate by 8, which overflowed past
  `f32::MAX / 8` and made the pixel NaN.
- A masked fragment that passes its cutoff is drawn with the layer's opacity alone and writes its
  depth in the opaque pass, and the cutoff tests the material's alpha without the opacity. In the
  transparent pass such a fragment changes the color only and does not write camera depth. EffectCraft at
  `2f16feb12f` kept the fragment's alpha below 1, so the clear color showed through a masked
  surface in the opaque pass; storytold/effectcraft#4075 makes the same change there, and the copy
  in `tests/it/reference/` carries it.
- A masked or blended caster without a base texture tests its material's alpha as a textured
  caster tests a texel's, and an opaque-mode or masked caster with an opacity below 0.5 casts no
  shadow. EffectCraft at `2f16feb12f` tested every textured caster against 0.5 and drew
  untextured and opaque-mode casters whole, so a shadow could differ from the visible surface.
  With storytold/effectcraft#4075, EffectCraft's masked casters use the material's cutoff, and
  textured casters and untextured masked casters cast the same shadows as here. Two kinds of
  caster still differ: an opaque-mode or masked caster with an opacity below 0.5, and an
  untextured blended caster whose alpha times the opacity is below 0.5. EffectCraft draws both,
  and here they cast no shadow.
- A spot light whose inner cone cosine is below its outer one is `BadLight`. EffectCraft's lights
  always have the inner cosine at or above the outer one.
- A material whose metallic, roughness or occlusion strength is outside 0 to 1 is `BadMaterial`.
  EffectCraft clamps these for its own materials and passes a glTF model's factors as the file
  gives them, and the shader extrapolated past either end.
- A spot or point light's shadow maps clip casters at a light-space depth of 0.001, the depth
  below which the shader does not shadow a receiver. EffectCraft clipped them at 1, so a caster
  within 1 unit of the light cast no shadow and the receivers behind it were lit. A caster's
  crossing with that plane takes the plane's depth exactly, so a caster crossing it with
  far-apart corners stays in front of the light.
- A parallel or spot light's direction, and the environment light's direction when it is not
  zero, must be unit length within 0.001. EffectCraft shaded with the direction as given and
  normalized it for the shadow map, so a direction of another length scaled the light and changed
  a spot light's cone without changing its shadow. The cone test here uses the spot axis
  normalized, as the shadow map does.
- A triangle on the far end of the depth range (normalized device z of 0) is drawn. EffectCraft
  read a depth of 0 as an empty pixel and dropped it.
- `try_render` returns an error for a shadow mark that names a map that does not exist.
  EffectCraft drew that light unshadowed. Its scene builder runs the shadow maps or sets every
  mark to −1, so its scenes pass.
- A raster side over 2^30 is an error whatever the limits.
- A vertex that names a material that does not exist is an error. EffectCraft skipped its
  triangle in the raster and panicked on it in the shadow pass.
- The environment light's map is built by `try_env_shadow_map`, which returns an error for inputs
  that are out of range.
- A negative shadow diffusion on a light or the environment light is an error. EffectCraft
  subtracted it from the penumbra, so a shadow edge could be narrower than its minimum width or
  fall back to a reach of 2 texels.
- `render`, `setup`, `shadow_raster` and `shadow_maps` are split into smaller functions with the
  same order of operations.
- The camera basis of the shadow maps is computed in this crate from the same operations as
  EffectCraft's `camera::basis_view`.
- Bands, rows, pixels and shadow maps run on several threads only with the `parallel` feature.

The camera fit comes from PdfCraft's `crates/prc-render/src/render.rs` (`Camera::fit`,
`Camera::fit_meshes`, `Bounds`) and `src/vec3.rs`, at `4f23ee1c1`, and the render ceilings from
its `MAX_RENDER_PIXELS` and `MAX_RENDER_WORK` and its 2^24 triangle and vertex ceilings. On
the fixtures in `tests/it/camera.rs`, which runs a copy of PdfCraft's code on the same inputs, every
fitted camera's eye, target, up direction and projection match PdfCraft's bit for bit. Other inputs
can differ, for example an up direction small enough that PdfCraft's cross product rounds (see the
list below). Changes from those files:

- `Camera::fit_scene` frames the vertices of a `Scene`'s drawn triangles in place of PdfCraft's
  meshes, and `Camera::apply` writes the camera into the scene's `f32` transforms. PdfCraft
  projects in `f64` inside its own rasterizer and does not clip an orthographic view in depth.
- `Bounds::radius` halves each side before taking the diagonal. PdfCraft took the whole diagonal,
  which overflowed for a box wider than `f64`'s largest value, and then framed it as a box of
  radius 1, with the eye inside the box. A box whose half-diagonal still overflows is an error.
- Bounds that are not finite or whose minimum is above the maximum are errors, and so is an up
  direction that is not finite. An up direction whose cross product with the view overflows is
  normalized first; PdfCraft refused it. An up direction whose largest component is below 1e-150
  is also normalized first, so the cross product's terms do not round in the subnormal range.
- A fit checks its points against the basis of the camera it returns. PdfCraft checked only that
  the camera has a basis, so far from the origin, where rounding the eye turns the view, its camera
  could miss points it was fitted to: for a box from `[1e16, -1, 0]` to `[1e16, 1, 0]` seen
  orthographically along `[1, 1, 0]` with +z up in a square image, its view leaves two corners
  out. Here such an orthographic camera is widened around the same target and such a perspective
  camera is an error; either is an error when its `f32` transform would clip a point.
- `Camera::apply` refuses an image axis whose clip row rounds to zero in `f32`.
- Each error is a `CameraError` variant inside `RenderError::BadCamera` in place of PdfCraft's
  message string.

The ray tracer in `src/ray.rs` is adapted from MaterialCraft's `crates/render/src/preview.rs`, at
`90845e4bcf`: the sample positions in a pixel (`sample_offset`), the rays to a disc around a light
(`light_open`), the cosine-weighted occlusion rays (`ambient_occlusion`) and the walk through
transparent surfaces. The triangle tree is the one already in `craft-mesh-ops`. Changes from that
file:

- It renders a `Scene` with this crate's shading. MaterialCraft's renderer shades one mesh with its
  own material models.
- Each camera ray casts one ray per light and one ambient ray, spread over the pixel's samples with a
  low-discrepancy sequence. MaterialCraft casts a fixed number per camera ray, by default 4 per light.
- The size of the lights and the reach of the ambient rays are options in world units, in place of
  fixed fractions of the scene's radius.
- A ray blends every transparent surface it meets. MaterialCraft stops after 8.
- A ray exactly through an edge that two triangles share meets one of them, by the rasterizer's
  top-left rule.
- Shadow and ambient rays start at the hit point rounded to `f32` away from the triangle, in place of
  a lift by a fixed fraction of the scene's radius.

## Migration

EffectCraft replaces `adv::raster::render` with `try_render`, `adv::resolve` with `try_resolve`,
`adv::encode` with `try_encode`, `adv::render_cpu` with `try_render_cpu`, and
`raster::shadow_maps` with `try_shadow_maps`, and maps a `RenderError` to a render failure. Its
scene builder fills `craft_raster3d::Scene`, whose fields are those of its `adv::scene::Scene`
plus `part_ids`. A struct literal for the baseline renderers sets `part_ids: Vec::new()`; a caller
of the auxiliary renderers supplies one ID per triangle.
The BRDF and the environment BRDF stay as they are here until a separate change moves them to
`craft-pbr`, whose results differ (a roughness floor of 0.032 and a clamped environment BRDF).

//! Shadow maps: per-light sizing within a scene-wide texel budget, the light-space depth
//! rasterizer and the environment light's orthographic map.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::raster::f32_crossing;
use crate::scene::{EnvInfo, Light, Material, Scene, ShadowMap, TexInfo, unit, validate};
use crate::shade::sample;
use crate::{Limits, RenderError, filled, for_each_item, try_map_collect, try_with_capacity};

/// Hard cap on the shadow depth texels (`f32`) of one scene, about 104 MB. It holds one point
/// light's full 2048-texel cube (6 × 2048² ≈ 25.2 M texels).
pub const MAX_SHADOW_TEXELS: u64 = 26_000_000;

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Whether the plane through the finite `f32` corners `p` passes exactly through the origin.
/// Every product of two `f32` values is exact in `f64`, and `two_product` splits each
/// three-factor term into an exact pair, so the expansion sum gives the determinant's exact sign.
fn passes_through_origin(p: [[f32; 3]; 3]) -> bool {
    let [a, b, c] = p.map(|v| v.map(f64::from));
    let fast = dot3(a, cross3(b, c));
    let permanent = [(0, 1, 2), (1, 2, 0), (2, 0, 1)].iter().map(|&(i, j, k)| a[i].abs() * ((b[j] * c[k]).abs() + (b[k] * c[j]).abs())).sum::<f64>();
    if fast.abs() > 8.0 * f64::EPSILON * permanent {
        return false;
    }
    let two_product = |x: f64, y: f64| {
        let p = x * y;
        (p, x.mul_add(y, -p))
    };
    // Twelve exact parts; the expansion never holds more components than parts added.
    let mut expansion = [0.0_f64; 12];
    let mut len = 0;
    for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        for (s, bc) in [(1.0, b[j] * c[k]), (-1.0, b[k] * c[j])] {
            let (hi, lo) = two_product(s * a[i], bc);
            for x in [lo, hi] {
                let mut q = x;
                let mut kept = 0;
                for n in 0..len {
                    let h = expansion[n];
                    let sum = q + h;
                    let bv = sum - q;
                    let err = (q - (sum - bv)) + (h - bv);
                    if err != 0.0 {
                        expansion[kept] = err;
                        kept += 1;
                    }
                    q = sum;
                }
                if q != 0.0 {
                    expansion[kept] = q;
                    kept += 1;
                }
                len = kept;
            }
        }
    }
    len == 0
}

fn len3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

/// `a / |a|`, or `a` unchanged when its length is 0.
fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let l = len3(a);
    if l > 0.0 { a.map(|v| v / l) } else { a }
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f64; 3], k: f64) -> [f64; 3] {
    a.map(|v| v * k)
}

/// The first three rows of the world → light transform looking from `eye` along `fwd`, with
/// `down` as the +y axis's hint: rows right, down and forward (orthonormal), applied after a
/// translation by −`eye`. A zero `fwd` looks along +z; a `down` along `fwd` is replaced by +y,
/// or by −z when `fwd` is near vertical.
fn basis(eye: [f64; 3], fwd: [f64; 3], down: [f64; 3]) -> [[f32; 4]; 3] {
    let f = normalize3(fwd);
    let f = if len3(f) == 0.0 { [0.0, 0.0, 1.0] } else { f };
    let mut d = sub3(down, scale3(f, dot3(down, f)));
    if len3(d) < 1e-9 {
        d = if f[1].abs() < 0.99 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, -1.0] };
        d = sub3(d, scale3(f, dot3(d, f)));
    }
    let d = normalize3(d);
    let r = normalize3(cross3(d, f));
    let rot = [[r[0], r[1], r[2], 0.0], [d[0], d[1], d[2], 0.0], [f[0], f[1], f[2], 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut tr = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    tr[0][3] = -eye[0];
    tr[1][3] = -eye[1];
    tr[2][3] = -eye[2];
    let mut m = [[0.0f64; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = (0..4).map(|k| rot[i][k] * tr[k][j]).sum();
        }
    }
    [0, 1, 2].map(|r| m[r].map(|v| v as f32))
}

/// Light-space near plane of a perspective shadow map. Casters are clipped against it, and the
/// shader does not shadow a receiver at this depth or nearer.
pub(crate) const NEAR: f32 = 1e-3;

/// A caster's corner in light space with its texture coordinates.
type LightCorner = ([f32; 3], [f32; 2]);

/// A corner on the map: (x, y), 1/z (1 for an orthographic map), depth and texture coordinates.
type MapCorner = ([f64; 2], f32, f32, [f32; 2]);

/// Triangle `t`'s corners in `m`'s light space, clipped against the near plane for a
/// perspective map.
fn light_poly(s: &Scene, m: &ShadowMap, ids: [usize; 3]) -> Vec<LightCorner> {
    let q: Vec<LightCorner> = ids
        .iter()
        .map(|&i| {
            let p = s.vertices[i].pos;
            let v = &m.view;
            ([0, 1, 2].map(|r| v[r][0] * p[0] + v[r][1] * p[1] + v[r][2] * p[2] + v[r][3]), s.vertices[i].uv)
        })
        .collect();
    let mut poly = q;
    if !m.ortho {
        // A caster edge-on to the light covers no texels. Its clipped corners can still come
        // apart when a position difference overflows, so it is dropped before clipping.
        let corners = [0, 1, 2].map(|i| poly[i].0);
        if corners.iter().all(|c| c[2] < NEAR) {
            return vec![];
        }
        if corners.iter().flatten().all(|c| c.is_finite()) && passes_through_origin(corners) {
            return vec![];
        }
        let mut out = vec![];
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (da, db) = (a.0[2] - NEAR, b.0[2] - NEAR);
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let (from_b, k) = f32_crossing(da, db);
                let (p, q) = if from_b { (b, a) } else { (a, b) };
                // `y - x` can overflow f32 between far-apart finite corners. An overflowing x or y
                // position difference selects a symmetric f64 crossing for both position and UVs. Otherwise each component whose own difference overflows is
                // taken in f64 with the f32 fraction.
                let overflows = |x: f32, y: f32| x.is_finite() && y.is_finite() && !(y - x).is_finite();
                let (pa, pb) = ((p.0[0], q.0[0]), (p.0[1], q.0[1]));
                let (ua, ub) = ((p.1[0], q.1[0]), (p.1[1], q.1[1]));
                let wide_pos = overflows(pa.0, pa.1) || overflows(pb.0, pb.1);
                let (pz, qz) = (f64::from(p.0[2]), f64::from(q.0[2]));
                let distance = |z: f64| {
                    let plane = f64::from(NEAR);
                    let high = z - plane;
                    let borrowed = z - high;
                    (high, (z - (high + borrowed)) + (borrowed - plane))
                };
                let lerp = |x: f32, y: f32| {
                    if wide_pos && x.is_finite() && y.is_finite() {
                        let (x, y) = (f64::from(x), f64::from(y));
                        // Weight each value by the other endpoint's distance. Keep the rounding
                        // remainders of both distances and products for cancellation on wide edges.
                        // An endpoint on the plane has exactly zero distance. Reversing the edge
                        // flips both signs, giving the same crossing in either direction.
                        let ((ph, pl), (qh, ql)) = (distance(pz), distance(qz));
                        let (a, b) = (x * qh, y * ph);
                        let products = x.mul_add(qh, -a) - y.mul_add(ph, -b);
                        let distances = x * ql - y * pl;
                        ((a - b + (products + distances)) / (qz - pz)) as f32
                    } else if overflows(x, y) {
                        (f64::from(x) + (f64::from(y) - f64::from(x)) * f64::from(k)) as f32
                    } else {
                        x + (y - x) * k
                    }
                };
                // The crossing lies on the near plane; its depth is set to it, since the lerp of
                // far-apart depths can round to 0 or below.
                out.push(([lerp(pa.0, pa.1), lerp(pb.0, pb.1), NEAR], [lerp(ua.0, ua.1), lerp(ub.0, ub.1)]));
            }
        }
        poly = out;
    }
    poly
}

/// The light-space polygon on `m`'s texels.
fn map_corners(m: &ShadowMap, poly: &[LightCorner]) -> Vec<MapCorner> {
    let c = m.size as f32 * 0.5;
    // A finite coordinate whose product with the focal length overflows f32 is projected in f64.
    let at = |x: f32, z: f32, fast: f32| {
        if fast.is_finite() || !x.is_finite() { f64::from(fast) } else { f64::from(x) * f64::from(m.focal) / f64::from(z) + f64::from(c) }
    };
    poly.iter()
        .map(|(p, uv)| {
            if m.ortho {
                ([at(p[0], 1.0, p[0] * m.focal + c), at(p[1], 1.0, p[1] * m.focal + c)], 1.0, p[2], *uv)
            } else {
                let iz = 1.0 / p[2];
                ([at(p[0], p[2], p[0] * m.focal * iz + c), at(p[1], p[2], p[1] * m.focal * iz + c)], iz, p[2], *uv)
            }
        })
        .collect()
}

/// A caster's alpha test: the base texture and the factor its alpha is multiplied by (the
/// material's base alpha times the opacity, or the base alpha alone for a masked caster). A texel
/// is skipped when its alpha is below `cutoff`.
struct AlphaTest<'a> {
    tex: &'a TexInfo,
    factor: f32,
    cutoff: f32,
}

/// The opacity a caster's material alpha is multiplied by and the cutoff it is tested against: a
/// masked caster tests the material's alpha against its cutoff, as shading does; a blended one
/// tests its alpha times the opacity against 0.5.
fn caster_alpha(mat: &Material) -> (f32, f32) {
    if mat.alpha_mode == 1 { (1.0, mat.alpha_cutoff) } else { (mat.opacity, 0.5) }
}

/// Whether a caster of material `mat` casts nothing whatever its texels: a masked or blended
/// caster without a base texture has one alpha, tested as a texel's alpha is; a masked or blended
/// caster with a base texture and a factor of 0 fails a cutoff above 0 at every texel; and an
/// opaque-mode or masked caster draws with its opacity alone, tested as a blended caster's alpha
/// is.
fn casts_nothing(mat: &Material) -> bool {
    let (opacity, cutoff) = caster_alpha(mat);
    let factor = mat.base[3] * opacity;
    let alpha_fails = if mat.tex_base < 0 { factor < cutoff } else { factor == 0.0 && cutoff > 0.0 };
    (mat.alpha_mode != 0 && alpha_fails) || (mat.alpha_mode != 2 && mat.opacity < 0.5)
}

/// Texture coordinate `i` at the barycentric weights `l` of map triangle `tri`, perspective
/// correct with depth `z` on a perspective map. A sum that overflows `f32` (a large coordinate
/// times a corner's 1/depth) is taken in `f64` and kept within `f32`'s range, so the sample
/// reduces it by its wrap period.
fn caster_uv(tri: &[MapCorner; 3], l: [f32; 3], z: f32, i: usize, ortho: bool) -> f32 {
    let u = if ortho {
        l[0] * tri[0].3[i] + l[1] * tri[1].3[i] + l[2] * tri[2].3[i]
    } else {
        (l[0] * tri[0].3[i] * tri[0].1 + l[1] * tri[1].3[i] * tri[1].1 + l[2] * tri[2].3[i] * tri[2].1) * z
    };
    if u.is_finite() {
        return u;
    }
    let (iz, z) = if ortho { ([1.0; 3], 1.0) } else { ([tri[0].1, tri[1].1, tri[2].1].map(f64::from), f64::from(z)) };
    let sum: f64 = (0..3).map(|k| f64::from(l[k]) * f64::from(tri[k].3[i]) * iz[k]).sum();
    (sum * z).clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32
}

impl<'a> AlphaTest<'a> {
    /// The test of a caster of material `mat`, or `None` when no texel decides whether it casts.
    fn new(s: &'a Scene, mat: &Material) -> Option<Self> {
        let (opacity, cutoff) = caster_alpha(mat);
        (mat.alpha_mode != 0 && mat.tex_base >= 0).then(|| AlphaTest {
            tex: &s.textures[mat.tex_base as usize],
            factor: mat.base[3] * opacity,
            cutoff,
        })
    }

    /// Whether the caster has a hole at a texture coordinate.
    fn discards(&self, s: &Scene, uv: [f32; 2]) -> bool {
        sample(self.tex, &s.texels, uv[0], uv[1])[3] * self.factor < self.cutoff
    }
}

/// Whether material `mat` casts shadows at some texel at least.
#[cfg(feature = "ray-trace")]
pub(crate) fn casts(mat: &Material) -> bool {
    mat.casts_shadows && !casts_nothing(mat)
}

/// Whether a caster of material `mat`, for which [`casts`] holds, blocks light at a texture
/// coordinate: the test its shadow map applies to each texel.
#[cfg(feature = "ray-trace")]
pub(crate) fn blocks_light(s: &Scene, mat: &Material, uv: impl FnOnce() -> [f32; 2]) -> bool {
    AlphaTest::new(s, mat).is_none_or(|t| !t.discards(s, uv()))
}

/// A map triangle's signed area and the texels of `m` inside its bounding box (`x0..x1`,
/// `y0..y1`), or `None` when its area is too small to rasterize.
fn texel_bounds(m: &ShadowMap, tri: &[MapCorner; 3]) -> Option<(f64, [usize; 4])> {
    let n = m.size as usize;
    let (a, b, cc) = (tri[0].0, tri[1].0, tri[2].0);
    let area = (b[0] - a[0]) * (cc[1] - a[1]) - (b[1] - a[1]) * (cc[0] - a[0]);
    if area.abs() < 1e-12 {
        return None;
    }
    let x0 = a[0].min(b[0]).min(cc[0]).floor().max(0.0) as usize;
    let x1 = (a[0].max(b[0]).max(cc[0]).ceil().max(0.0) as usize).min(n);
    let y0 = a[1].min(b[1]).min(cc[1]).floor().max(0.0) as usize;
    let y1 = (a[1].max(b[1]).max(cc[1]).ceil().max(0.0) as usize).min(n);
    Some((area, [x0, x1, y0, y1]))
}

/// Rasterize one map triangle's nearest depth into `d` (`n × n` texels).
fn raster_triangle(s: &Scene, m: &ShadowMap, tri: [MapCorner; 3], alpha: Option<&AlphaTest>, d: &mut [f32]) {
    let n = m.size as usize;
    let (a, b, cc) = (tri[0].0, tri[1].0, tri[2].0);
    let Some((area, [x0, x1, y0, y1])) = texel_bounds(m, &tri) else { return };
    let wide_depth = !m.ortho && tri.iter().any(|c| c.1.is_subnormal());
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let e0 = ((cc[0] - b[0]) * (py - b[1]) - (cc[1] - b[1]) * (px - b[0])) / area;
            let e1 = ((a[0] - cc[0]) * (py - cc[1]) - (a[1] - cc[1]) * (px - cc[0])) / area;
            let e2 = 1.0 - e0 - e1;
            if e0 < 0.0 || e1 < 0.0 || e2 < 0.0 {
                continue;
            }
            let l = [e0 as f32, e1 as f32, e2 as f32];
            let z = if m.ortho {
                l[0] * tri[0].2 + l[1] * tri[1].2 + l[2] * tri[2].2
            } else if wide_depth {
                (1.0 / (e0 / f64::from(tri[0].2) + e1 / f64::from(tri[1].2) + e2 / f64::from(tri[2].2))) as f32
            } else {
                1.0 / (l[0] * tri[0].1 + l[1] * tri[1].1 + l[2] * tri[2].1)
            };
            let px = &mut d[y * n + x];
            if z >= *px {
                continue;
            }
            let uv = [0, 1].map(|i| caster_uv(&tri, l, z, i, m.ortho));
            if let Some(t) = alpha
                && t.discards(s, uv)
            {
                continue;
            }
            *px = z;
        }
    }
}

/// The texels of `m` inside a map triangle's bounding box, as [`raster_triangle`] visits them.
fn triangle_texels(m: &ShadowMap, tri: [MapCorner; 3]) -> u64 {
    let Some((_, [x0, x1, y0, y1])) = texel_bounds(m, &tri) else { return 0 };
    (x1.saturating_sub(x0) as u64).saturating_mul(y1.saturating_sub(y0) as u64)
}

/// The depth tests rendering `maps` takes: one per caster and map, plus each map triangle's
/// bounding-box texels. When the casters times the maps already exceed `limit`, that product.
/// The maps are counted into one total, on several threads with the `parallel` feature, and each
/// stops at the first caster after the total passes `limit`. Returns
/// [`RenderError::BadShadowInputs`] when the total stays within `limit` and a caster's corners in
/// a map are not finite, since the rasterizer would skip that caster.
fn shadow_work(s: &Scene, maps: &[ShadowMap], casters: &[usize], limit: u64) -> Result<u64, RenderError> {
    let pairs = (maps.len() as u64).saturating_mul(casters.len() as u64);
    if pairs > limit {
        return Ok(pairs);
    }
    let finite = |c: &MapCorner| c.0.iter().all(|v| v.is_finite()) && c.1.is_finite() && c.2.is_finite();
    let total = AtomicU64::new(0);
    let not_finite = AtomicBool::new(false);
    for_each_item(maps, |m| {
        for &t in casters {
            if total.load(Ordering::Relaxed) > limit {
                return;
            }
            let ids = [s.indices[3 * t] as usize, s.indices[3 * t + 1] as usize, s.indices[3 * t + 2] as usize];
            // A caster that casts nothing is not projected, as the rasterizer skips it.
            let poly = if casts_nothing(&s.materials[s.vertices[ids[0]].material as usize]) { Vec::new() } else { light_poly(s, m, ids) };
            let mut cost = 1u64;
            if poly.len() >= 3 {
                let scr = map_corners(m, &poly);
                if scr.iter().all(finite) {
                    cost = (1..scr.len() - 1).fold(cost, |acc, k| acc.saturating_add(triangle_texels(m, [scr[0], scr[k], scr[k + 1]])));
                } else {
                    not_finite.store(true, Ordering::Relaxed);
                }
            }
            let mut seen = total.load(Ordering::Relaxed);
            while let Err(now) = total.compare_exchange_weak(seen, seen.saturating_add(cost), Ordering::Relaxed, Ordering::Relaxed) {
                seen = now;
            }
        }
    });
    let total = total.into_inner();
    if total <= limit && not_finite.into_inner() { Err(RenderError::BadShadowInputs) } else { Ok(total) }
}

/// Rasterize the shadow-casting triangles' light-space depth into `m`'s texels.
fn shadow_raster(s: &Scene, m: &ShadowMap, casters: &[usize]) -> Result<Vec<f32>, RenderError> {
    let n = m.size as usize;
    let mut d = filled(n * n, f32::INFINITY)?;
    for &t in casters {
        let ids = [s.indices[3 * t] as usize, s.indices[3 * t + 1] as usize, s.indices[3 * t + 2] as usize];
        let mat = &s.materials[s.vertices[ids[0]].material as usize];
        if casts_nothing(mat) {
            continue;
        }
        let alpha = AlphaTest::new(s, mat);
        let poly = light_poly(s, m, ids);
        if poly.len() < 3 {
            continue;
        }
        let scr = map_corners(m, &poly);
        for k in 1..scr.len() - 1 {
            raster_triangle(s, m, [scr[0], scr[k], scr[k + 1]], alpha.as_ref(), &mut d);
        }
    }
    Ok(d)
}

/// Long side of a quality shadow map: one map texel per pixel of the `width × height` raster
/// (the supersampled size when the scene is supersampled), to a power of two,
/// clamped to 512..4096. Draft renders keep a flat 512.
pub fn shadow_map_size(width: u32, height: u32, draft: bool) -> u32 {
    if draft {
        return 512;
    }
    let side = width.max(height).clamp(512, 4096);
    let mut size = 512u32;
    while size < side {
        size *= 2;
    }
    size
}

/// Per-face size of a point light's cube map: the full map size, capped at 2048 so one cube fits
/// [`MAX_SHADOW_TEXELS`]. Draft renders take half the map size.
pub fn shadow_point_face_size(size: u32, draft: bool) -> u32 {
    if draft { (size / 2).max(1) } else { size.min(2048) }
}

/// Per-light map sizes (`None` = this light gets no shadow map). `kinds`: 0 = no shadows (costs
/// nothing), 1 = single map (spot or parallel), 2 = cube (a point light, or a spot light wider
/// than one map; budgeted as its six faces).
/// Lights start at their full size; while the scene exceeds [`MAX_SHADOW_TEXELS`] the largest
/// map above its floor (512, or 128 for a cube face) is halved, the earliest light first on
/// ties, and once every light is at its floor the last lights lose their shadows. Deterministic,
/// and O(n log n) in the light count.
pub fn shadow_sizes(width: u32, height: u32, draft: bool, kinds: &[u32]) -> Vec<Option<u32>> {
    let base = shadow_map_size(width, height, draft);
    let faces = |k: u32| -> u64 { if k == 2 { 6 } else { 1 } };
    let floor = |k: u32| -> u32 { if k == 2 { 128 } else { 512 } };
    let mut sizes: Vec<u32> = kinds
        .iter()
        .map(|&k| match k {
            0 => 0,
            2 => shadow_point_face_size(base, draft),
            _ => base,
        })
        .collect();
    let cost = |z: u32, k: u32| -> u64 { (z as u64) * (z as u64) * faces(k) };
    let mut total: u64 = sizes.iter().zip(kinds).map(|(&z, &k)| cost(z, k)).sum();
    // Largest size first, then the lowest index.
    let mut heap: BinaryHeap<(u32, Reverse<usize>)> =
        sizes.iter().zip(kinds).enumerate().filter(|(_, (z, k))| **z > floor(**k)).map(|(i, (&z, _))| (z, Reverse(i))).collect();
    while total > MAX_SHADOW_TEXELS {
        let Some((z, Reverse(i))) = heap.pop() else { break };
        let k = kinds[i];
        total -= cost(z, k) - cost(z / 2, k);
        sizes[i] = z / 2;
        if z / 2 > floor(k) {
            heap.push((z / 2, Reverse(i)));
        }
    }
    for i in (0..sizes.len()).rev() {
        if total <= MAX_SHADOW_TEXELS {
            break;
        }
        total -= cost(sizes[i], kinds[i]);
        sizes[i] = 0;
    }
    sizes.into_iter().map(|z| (z > 0).then_some(z)).collect()
}

/// The environment light's shadow map: one orthographic map of `size` texels over the sphere at
/// `centre` with `radius`, seen from the environment's dominant direction `e.sun` (the light
/// travels from the bright region into the scene). Its penumbra is at least eight output
/// pixels, or four map texels where those are coarser, plus half the light's shadow diffusion
/// up to 24 pixels.
///
/// Returns [`RenderError::BadShadowInputs`] for a zero size, a radius that is not positive and
/// finite, a center that is not finite, a direction whose length differs from 1 by more than
/// 0.001, a shadow diffusion that is negative or not finite, or inputs whose map would hold a
/// value that is not finite in `f32`.
pub fn try_env_shadow_map(e: EnvInfo, centre: [f64; 3], radius: f64, size: u32) -> Result<ShadowMap, RenderError> {
    let ok = size > 0
        && radius.is_finite()
        && radius > 0.0
        && centre.iter().all(|v| v.is_finite())
        && unit(&e.sun)
        && e.shadow_diffusion.is_finite()
        && e.shadow_diffusion >= 0.0;
    if !ok {
        return Err(RenderError::BadShadowInputs);
    }
    let m = env_shadow_map(e, centre, radius, size);
    if !(m.focal.is_finite() && m.focal > 0.0 && m.radius.is_finite() && m.view.iter().flatten().all(|v| v.is_finite())) {
        return Err(RenderError::BadShadowInputs);
    }
    Ok(m)
}

fn env_shadow_map(e: EnvInfo, centre: [f64; 3], radius: f64, size: u32) -> ShadowMap {
    let texel = 2.0 * radius / size as f64;
    let soft = (4.0 * texel).max(8.0) + (e.shadow_diffusion as f64 * 0.5).min(24.0);
    let sun = e.sun.map(|v| v as f64);
    let dir = [-sun[0], -sun[1], -sun[2]];
    let eye = [centre[0] + sun[0] * radius * 2.0, centre[1] + sun[1] * radius * 2.0, centre[2] + sun[2] * radius * 2.0];
    let hint = if dir[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let focal = (size as f64 * 0.5 / radius) as f32;
    ShadowMap { view: basis(eye, dir, hint), focal, ortho: true, size, offset: 0, bias: 1.5, radius: soft as f32 }
}

/// The triangles whose material casts shadows.
fn caster_list(s: &Scene) -> Result<Vec<usize>, RenderError> {
    let mut out = vec![];
    for t in 0..s.indices.len() / 3 {
        if s.materials.get(s.vertices[s.indices[3 * t] as usize].material as usize).is_some_and(|m| m.casts_shadows) {
            out.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
            out.push(t);
        }
    }
    Ok(out)
}

/// The bounding sphere of the scene's vertices: (center, radius + 1).
fn bounding_sphere(s: &Scene) -> ([f64; 3], f64) {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in &s.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v.pos[k] as f64);
            hi[k] = hi[k].max(v.pos[k] as f64);
        }
    }
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    let radius = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() * 0.5 + 1.0;
    (centre, radius)
}

/// The widest half angle, in radians, that one spot light map covers (about 83°).
const MAX_SPOT_HALF_ANGLE: f64 = 1.45;

/// The half angle a spot light's map covers: the outer cone's half angle plus 0.05 radians.
fn spot_half_angle(l: &Light) -> f64 {
    l.cos_outer.clamp(-1.0, 1.0).acos() as f64 + 0.05
}

/// Whether light `l` has a cube of six maps instead of one map: a point light, or a spot light
/// whose cone with its margin is wider than one map covers.
pub(crate) fn cube_maps(l: &Light) -> bool {
    l.kind == 2 || (l.kind == 1 && spot_half_angle(l) > MAX_SPOT_HALF_ANGLE)
}

/// The maps of light `li` at `size`, appended to `maps`.
fn light_maps(s: &Scene, li: usize, size: u32, sphere: ([f64; 3], f64), maps: &mut Vec<ShadowMap>) {
    let (centre, radius) = sphere;
    let l = s.lights[li];
    // Penumbra width in output pixels; the sampling bias is independent of it.
    let soft = 1.0 + (l.shadow_diffusion * 0.5).min(24.0);
    let pos = l.pos.map(|v| v as f64);
    let dir = l.dir.map(|v| v as f64);
    let hint = if dir[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    match l.kind {
        0 => {
            let eye = [centre[0] - dir[0] * radius * 2.0, centre[1] - dir[1] * radius * 2.0, centre[2] - dir[2] * radius * 2.0];
            let focal = (size as f64 * 0.5 / radius) as f32;
            maps.push(ShadowMap { view: basis(eye, dir, hint), focal, ortho: true, size, offset: 0, bias: 1.5, radius: soft });
        }
        1 if !cube_maps(&l) => {
            let half = spot_half_angle(&l);
            let focal = (size as f64 * 0.5 / half.tan()) as f32;
            maps.push(ShadowMap { view: basis(pos, dir, hint), focal, ortho: false, size, offset: 0, bias: 1.5, radius: soft });
        }
        _ => {
            let fs = size;
            for (f, d) in [
                ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
                ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
                ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            ] {
                maps.push(ShadowMap { view: basis(pos, f, d), focal: fs as f32 * 0.5, ortho: false, size: fs, offset: 0, bias: 1.5, radius: soft });
            }
        }
    }
}

/// Render the shadow maps of every shadow-casting light (lights whose `shadow` is 0 or more),
/// and of the environment light when it casts shadows and has a dominant direction
/// (`env.shadow` 0 or more, `env.sun != [0; 3]`): one orthographic map from that direction over
/// the scene's bounding sphere, after the lights' maps. Map sizes come from [`shadow_sizes`] at
/// the scene's raster size. Each light's `shadow` becomes the index of its first map, or −1 when
/// it gets none; with no shadow-casting triangle, every mark is cleared.
///
/// [`Scene::shadows`] and [`Scene::shadow_texels`] are replaced, and the indices a call writes
/// request the same maps again, so a second call gives the same maps and marks. The scene is
/// checked first, as for [`crate::try_render`], and the depth tests the maps take (one per
/// caster and map, plus each caster's bounding box in each map) are limited by
/// [`Limits::max_work`]. On an error the scene is left as it was.
pub fn try_shadow_maps(s: &mut Scene, draft: bool, limits: &Limits) -> Result<(), RenderError> {
    validate(s, limits)?;
    let marks = (s.lights.clone(), s.env);
    let result = shadow_maps_checked(s, draft, limits);
    if result.is_err() {
        (s.lights, s.env) = marks;
    }
    result
}

fn shadow_maps_checked(s: &mut Scene, draft: bool, limits: &Limits) -> Result<(), RenderError> {
    let casters = caster_list(s)?;
    // The environment light casts a shadow when marked and its image has a dominant direction;
    // with nothing to cast one, its mark is cleared either way.
    let env_shadow = !casters.is_empty() && s.env.is_some_and(|e| e.shadow >= 0 && e.sun != [0.0; 3]);
    if !env_shadow && let Some(e) = &mut s.env {
        e.shadow = -1;
    }
    if casters.is_empty() {
        for l in &mut s.lights {
            l.shadow = -1;
        }
        s.shadows.clear();
        s.shadow_texels.clear();
        return Ok(());
    }
    let sphere = bounding_sphere(s);
    let kinds: Vec<u32> = s
        .lights
        .iter()
        .map(|l| {
            if l.shadow < 0 {
                0
            } else if cube_maps(l) {
                2
            } else {
                1
            }
        })
        // The environment light's map is a single orthographic one.
        .chain(std::iter::once(if env_shadow { 1 } else { 0 }))
        .collect();
    let sizes = shadow_sizes(s.width, s.height, draft, &kinds);
    let mut maps: Vec<ShadowMap> = vec![];
    for li in 0..s.lights.len() {
        let Some(size) = sizes.get(li).copied().flatten() else {
            s.lights[li].shadow = -1;
            continue;
        };
        if s.lights[li].shadow < 0 {
            s.lights[li].shadow = -1;
            continue;
        }
        let first = maps.len() as i32;
        light_maps(s, li, size, sphere, &mut maps);
        s.lights[li].shadow = first;
    }
    if env_shadow && let Some(e) = s.env {
        match sizes.get(s.lights.len()).copied().flatten() {
            Some(size) => {
                let first = maps.len() as i32;
                maps.push(env_shadow_map(e, sphere.0, sphere.1, size));
                if let Some(e) = &mut s.env {
                    e.shadow = first;
                }
            }
            // The texel budget dropped it.
            None => {
                if let Some(e) = &mut s.env {
                    e.shadow = -1;
                }
            }
        }
    }
    // Finite vertices far from the origin can still give a view that does not fit f32.
    let usable = |m: &ShadowMap| m.focal.is_finite() && m.focal > 0.0 && m.radius.is_finite() && m.view.iter().flatten().all(|v| v.is_finite());
    if !maps.iter().all(usable) {
        return Err(RenderError::BadShadowInputs);
    }
    let needed = shadow_work(s, &maps, &casters, limits.max_work)?;
    if needed > limits.max_work {
        return Err(RenderError::TooMuchWork { needed, limit: limits.max_work });
    }
    let texels = try_map_collect(&maps, |m| shadow_raster(s, m, &casters))?;
    let total = texels.iter().map(Vec::len).fold(0, usize::saturating_add);
    let mut all = try_with_capacity(total)?;
    for (m, t) in maps.iter_mut().zip(texels) {
        m.offset = u32::try_from(all.len()).map_err(|_| RenderError::TooManyShadowTexels)?;
        all.extend(t);
    }
    s.shadows = maps;
    s.shadow_texels = all;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{NEAR, light_poly, shadow_raster};
    use crate::{Material, RenderError, Scene, ShadowMap, TexInfo, Vertex};

    fn perspective_map() -> ShadowMap {
        ShadowMap {
            view: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
            focal: 4.0,
            ortho: false,
            size: 8,
            offset: 0,
            bias: 0.0,
            radius: 0.0,
        }
    }

    #[test]
    fn edge_on_perspective_casters_with_overflowing_differences_write_no_texels() -> Result<(), RenderError> {
        let a = 2.0_f32.powi(127);
        for indices in [vec![0, 1, 2], vec![0, 2, 1]] {
            let s = Scene {
                vertices: [[-a, -0.75 * a, -32768.0], [a, 0.75 * a, 32768.0], [0.0, 0.0, NEAR]]
                    .map(|pos| Vertex { pos, ..Vertex::default() })
                    .to_vec(),
                indices,
                materials: vec![Material::default()],
                ..Scene::default()
            };
            let depths = shadow_raster(&s, &perspective_map(), &[0])?;
            assert!(depths.iter().all(|&depth| depth == f32::INFINITY));
        }
        Ok(())
    }

    #[test]
    fn the_edge_on_test_keeps_the_rounding_residual_of_each_product() {
        // Each three-factor term needs more than 53 bits; the rounded terms sum to -2048.
        let (a, b) = ([1_000_008.0, 2_000_007.0, 3_000_002.0], [3_000_005.0, 2_000_007.0, 1_000_004.0]);
        let c = [0, 1, 2].map(|i| a[i] + b[i]);
        assert!(super::passes_through_origin([a, b, c]));
        assert!(!super::passes_through_origin([a, b, [c[0], c[1], c[2] + 1.0]]));
    }

    #[test]
    fn casters_whose_rounded_determinant_is_zero_are_kept_in_every_corner_order() {
        let x = 2.0_f32.powi(48);
        let v = |pos: [f32; 3]| Vertex { pos, ..Vertex::default() };
        let s = Scene { vertices: vec![v([-x, -NEAR, -x]), v([x, -NEAR, x]), v([0.0, NEAR, NEAR])], ..Scene::default() };
        for ids in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1]] {
            assert!(!light_poly(&s, &identity_map(), ids).is_empty(), "{ids:?}");
        }
    }

    #[test]
    fn perspective_casters_with_subnormal_reciprocals_keep_finite_depth() -> Result<(), RenderError> {
        for z in [1e38, f32::MAX] {
            let s = Scene {
                vertices: [[-0.25 * z, -0.25 * z, z], [0.25 * z, -0.25 * z, z], [0.0, 0.25 * z, z]]
                    .map(|pos| Vertex { pos, ..Vertex::default() })
                    .to_vec(),
                indices: vec![0, 1, 2],
                materials: vec![Material::default()],
                ..Scene::default()
            };
            let depths = shadow_raster(&s, &perspective_map(), &[0])?;
            assert!(depths[3 * 8 + 3].is_finite(), "caster depth {z}");
            assert!(depths.iter().filter(|d| d.is_finite()).all(|&d| d == z));
        }
        Ok(())
    }

    #[test]
    fn clipped_caster_uvs_with_overflowing_differences_keep_the_alpha_test() -> Result<(), RenderError> {
        let covered = |u: f32, alphas: [f32; 2], indices: Vec<u32>| {
            let s = Scene {
                vertices: [([-NEAR, 0.0, 0.0], u), ([NEAR, -NEAR, 2.0 * NEAR], -u), ([NEAR, NEAR, 2.0 * NEAR], -u)]
                    .map(|(pos, u)| Vertex { pos, uv: [u, 0.5], ..Vertex::default() })
                    .to_vec(),
                indices,
                materials: vec![Material { alpha_mode: 1, tex_base: 0, ..Material::default() }],
                textures: vec![TexInfo { width: 2, height: 1, wrap_u: 1, wrap_v: 1, ..TexInfo::default() }],
                texels: alphas.map(|a| [1.0, 1.0, 1.0, a]).to_vec(),
                ..Scene::default()
            };
            let map = perspective_map();
            let ids = [s.indices[0] as usize, s.indices[1] as usize, s.indices[2] as usize];
            assert!(light_poly(&s, &map, ids).iter().all(|(_, uv)| uv.iter().all(|u| u.is_finite())));
            shadow_raster(&s, &map, &[0]).map(|d| d.iter().filter(|d| d.is_finite()).count())
        };
        for indices in [vec![0, 1, 2], vec![0, 2, 1]] {
            assert!(covered(f32::MAX, [1.0; 2], indices.clone())? > 0);
            assert_eq!(covered(1e20, [0.0, 1.0], indices.clone())?, 0);
            assert_eq!(covered(f32::MAX, [0.0, 1.0], indices)?, 0);
        }
        Ok(())
    }

    #[test]
    fn a_near_plane_crossing_with_one_overflowing_uv_axis_preserves_the_other_axis() {
        let clipped = |u: f32, ids| {
            let s = Scene {
                vertices: [
                    ([-1.0, 0.0, 0.0], [-u, -16_777_216.0]),
                    ([1.0, 0.0, 3.0 * NEAR], [u, 33_554_432.0]),
                    ([0.0, 1.0, 3.0 * NEAR], [0.0, 0.0]),
                ]
                .map(|(pos, uv)| Vertex { pos, uv, ..Vertex::default() })
                .to_vec(),
                ..Scene::default()
            };
            light_poly(&s, &identity_map(), ids)
        };
        for ids in [[0, 1, 2], [1, 0, 2]] {
            let ordinary = clipped(1.0, ids);
            let overflowing = clipped(f32::MAX, ids);
            assert!(overflowing.iter().any(|(p, _)| p[2] == NEAR));
            assert!(overflowing.iter().all(|(_, uv)| uv.iter().all(|v| v.is_finite())));
            let unaffected = |poly: Vec<super::LightCorner>| poly.into_iter().map(|(p, uv)| (p, uv[1])).collect::<Vec<_>>();
            assert_eq!(unaffected(overflowing), unaffected(ordinary));
        }
    }

    #[test]
    fn a_near_plane_crossing_whose_difference_overflows_f32_takes_its_fraction_in_f64() {
        // 3e38 − (−3e38) overflows f32; the edge crosses the near plane near x = 3e35. An `f32`
        // fraction puts the crossing about 1.4e31 off the edge's own crossing.
        let v = |pos: [f32; 3]| Vertex { pos, ..Vertex::default() };
        let (a, b) = ([-3e38_f32, 0.0, -1.0], [3e38_f32, 1.0, 1.0]);
        let s = Scene { vertices: vec![v(a), v(b), v([0.0, 0.1, 1.0])], ..Scene::default() };
        let poly = light_poly(&s, &identity_map(), [0, 1, 2]);
        assert!(!poly.is_empty());
        for (p, uv) in &poly {
            assert!(p.iter().chain(uv.iter()).all(|c| c.is_finite()), "{poly:?}");
        }
        let t = (f64::from(NEAR) - f64::from(a[2])) / (f64::from(b[2]) - f64::from(a[2]));
        let x = f64::from(a[0]) + (f64::from(b[0]) - f64::from(a[0])) * t;
        assert!(poly.iter().any(|(p, _)| (f64::from(p[0]) - x).abs() <= x.abs() * 1e-6 && p[2] == NEAR), "{poly:?}");
    }

    #[test]
    fn an_extremely_wide_crossing_keeps_the_same_coverage_in_both_windings() {
        let span = 3e38_f32;
        let depth = (1_u64 << 44) as f32;
        let v = |pos| Vertex { pos, ..Vertex::default() };
        let s =
            Scene { vertices: vec![v([-span, NEAR / 2.0, -depth]), v([span, NEAR / 2.0, depth]), v([0.0, 3.0 * NEAR, NEAR])], ..Scene::default() };
        let crossing = |winding| {
            light_poly(&s, &identity_map(), winding)
                .into_iter()
                .find(|(p, _)| p[2] == NEAR && p[1] == NEAR / 2.0)
                .expect("the wide edge crosses the plane")
                .0
        };
        let forward = crossing([0, 1, 2]);
        let back = crossing([1, 0, 2]);
        assert_eq!(forward, back, "reversing the winding preserves the clipping boundary");
        let expected = f64::from(span) * f64::from(NEAR) / f64::from(depth);
        assert!((f64::from(forward[0]) - expected).abs() <= expected.abs() * 1e-6, "{forward:?} should cross at {expected}");
    }

    #[test]
    fn a_wide_edge_on_the_near_plane_keeps_its_endpoint() {
        let on = [-3e38, 1.0, NEAR];
        let v = |pos| Vertex { pos, ..Vertex::default() };
        let s = Scene { vertices: vec![v(on), v([3e38, 3e38, 0.0]), v([3e38, 1.0, 2.0 * NEAR])], ..Scene::default() };
        for winding in [[0, 1, 2], [1, 0, 2]] {
            let poly = light_poly(&s, &identity_map(), winding);
            let endpoint: Vec<_> = poly.iter().map(|(p, _)| *p).filter(|p| p[0] == on[0]).collect();
            assert_eq!(endpoint, [on, on], "the clipped edge lands on the original endpoint");
        }
    }

    #[test]
    fn a_wide_near_plane_crossing_stays_on_its_edge() {
        // The wide edge has y = x / 2; x's difference overflows f32 and y's does not.
        // Both components of its near-plane crossing take the same fraction.
        let v = |pos: [f32; 3]| Vertex { pos, ..Vertex::default() };
        let s = Scene { vertices: vec![v([3e38, 1.5e38, -1.0]), v([-3e38, -1.5e38, 1.0 + f32::EPSILON]), v([0.0, 1.0, NEAR])], ..Scene::default() };
        let poly = light_poly(&s, &identity_map(), [0, 1, 2]);
        assert!(poly.iter().any(|(p, _)| p[2] == NEAR && p[0] != 0.0), "{poly:?}");
        for (p, _) in &poly {
            let (x, y) = (f64::from(p[0]), f64::from(p[1]));
            if x == 0.0 {
                continue;
            }
            assert!(x.is_finite() && (y - x / 2.0).abs() <= x.abs() * 1e-6, "{poly:?}");
        }
    }

    #[test]
    fn a_wide_near_plane_crossing_keeps_uvs_on_its_edge() {
        let v = |pos: [f32; 3], u: f32| Vertex { pos, uv: [u, 0.0], ..Vertex::default() };
        let s = Scene {
            vertices: vec![v([-3e38, 0.0, -32768.0], -32768000.0), v([3e38, 1.0, 32768.0], 32768000.0), v([0.0, 1.0, NEAR], 0.0)],
            ..Scene::default()
        };
        for ids in [[0, 1, 2], [1, 0, 2]] {
            let poly = light_poly(&s, &identity_map(), ids);
            assert!(poly.iter().any(|(p, _)| p[2] == NEAR && p[0] != 0.0), "{poly:?}");
            for (p, uv) in &poly {
                let implied_u = f64::from(p[0]) / f64::from(s.vertices[0].pos[0]) * f64::from(s.vertices[0].uv[0]);
                assert!((f64::from(uv[0]) - implied_u).abs() <= implied_u.abs() * 1e-6, "{poly:?}");
            }
        }
    }

    fn identity_map() -> ShadowMap {
        let view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        ShadowMap { view, focal: 1.0, ortho: false, size: 8, offset: 0, bias: 0.0, radius: 0.0 }
    }
}

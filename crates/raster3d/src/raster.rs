//! The triangle rasterizer.
//!
//! Triangles are clipped against the depth range (`0 ≤ z ≤ w`) and a guard band in x and y,
//! set up in screen space and scanned per band of rows in parallel with edge
//! functions (pixel centers, top-left fill rule) and perspective-correct barycentrics. Opaque
//! triangles resolve visibility first (reversed depth: larger ndc z is nearer) and each pixel is
//! shaded once; transparent triangles (already sorted back to front) are then shaded per
//! fragment and blended over, depth-tested against the opaque surfaces.

use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;

use crate::scene::{NO_PART, Scene, Vertex, validate, validate_aux, validate_passes, validate_shadow_refs};
use crate::shade::{Frag, shade};
use crate::{Limits, RenderError};

/// Half-width of the clip guard band in units of clip w: a triangle reaching past
/// `|x| > GUARD_BAND × w` or `|y| > GUARD_BAND × w` is clipped there before the perspective
/// divide, so screen coordinates stay within about 512 viewports of the raster. A triangle
/// inside the band is not clipped in x or y.
pub const GUARD_BAND: f64 = 1024.0;

/// A rendered target at raster size.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub width: u32,
    pub height: u32,
    /// Premultiplied linear RGBA, row-major from the top row.
    pub color: Vec<[f32; 4]>,
    /// Camera-space depth of the nearest opaque surface (∞ where empty).
    pub depth: Vec<f32>,
}

/// The auxiliary outputs of one surface per pixel, each row-major from the top row at the size
/// of the color they come with.
///
/// The surface of a pixel is the nearest opaque surface drawn there (after an alpha test or a
/// single-sided back face hands the pixel to the next surface), or a transparent fragment that
/// adds alpha above 0 and is nearer in camera depth than the surface before it. Equal `f32`
/// depths are compared in `f64` without the view translation. All three planes name the same surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuxPlanes {
    /// Camera-space depth of the surface (the third row of [`Scene::view`]), ∞ where empty. For
    /// a transparent surface this differs from [`Target::depth`], which holds opaque surfaces only.
    pub depth: Vec<f32>,
    /// Unit normal of the surface in view space, `[0, 0, 0]` where empty: the vertex normal
    /// interpolated in `f64`, with exact sums for cancellation (a vector of length 1e-20 or less is
    /// read as `[0, 0, −1]`), reversed on a back face,
    /// turned by the inverse transpose of the upper-left 3 × 3 of [`Scene::view`] and normalized,
    /// so it stays perpendicular to the surface under a non-uniform scale or a shear. Normal
    /// textures are not applied.
    pub normal: Vec<[f32; 3]>,
    /// [`Scene::part_ids`] of the surface's triangle, [`NO_PART`] where empty.
    pub part_id: Vec<u32>,
}

/// A rendered target with its auxiliary outputs at raster size.
#[derive(Clone, Debug, PartialEq)]
pub struct AuxTarget {
    pub target: Target,
    pub aux: AuxPlanes,
}

/// One band's rows of the auxiliary planes.
struct AuxRow<'a> {
    depth: &'a mut [f32],
    precise_depth: Vec<f64>,
    normal: &'a mut [[f32; 3]],
    part: &'a mut [u32],
}

impl AuxRow<'_> {
    /// Make (camera depth `z`, normal `n` and `part`) the surface of pixel `i`.
    fn set(&mut self, i: usize, z: f32, precise_z: f64, n: [f32; 3], part: u32) {
        self.depth[i] = z;
        self.precise_depth[i] = precise_z;
        self.normal[i] = n;
        self.part[i] = part;
    }

    /// Make the surface of pixel `i` the given one when its camera depth `z` is nearer than the
    /// pixel's, using `precise_z` to break `f32` ties. A NaN depth always replaces it and is never replaced.
    fn offer(&mut self, i: usize, z: f32, precise_z: f64, n: impl FnOnce() -> [f32; 3], part: u32) {
        if !self.depth[i].is_nan() && (z.is_nan() || z < self.depth[i] || (z == self.depth[i] && precise_z < self.precise_depth[i])) {
            self.set(i, z, precise_z, n(), part);
        }
    }
}

/// A clipped triangle in screen space; `w` holds, per corner, its weights over the original
/// triangle's three vertices.
#[derive(Clone, Copy)]
struct STri {
    p: [[f64; 2]; 3],
    z: [f32; 3],
    inv_w: [f64; 3],
    wide: bool,
    w: [[f32; 3]; 3],
    tri: u32,
    front: bool,
    bbox: [i32; 4],
}

/// A polygon corner: clip coordinates and weights over the original triangle's vertices.
type Corner = ([f32; 4], [f32; 3]);

/// A screen-space corner: position, ndc z, 1/w and weights.
type ScreenCorner = ([f64; 2], f32, f64, [f32; 3]);

#[inline]
fn mat_mul(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 4] {
    let mut o = [0.0; 4];
    for r in 0..4 {
        o[r] = m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3];
    }
    o
}

/// The signed distance of a clip-space point inside clip plane `plane`: 0 and 1 are the depth
/// range `0 ≤ z ≤ w`, 2 to 5 the guard band `|x| ≤ GUARD_BAND × w` and `|y| ≤ GUARD_BAND × w`.
fn plane_distance(c: &[f64; 4], plane: usize) -> f64 {
    let g = GUARD_BAND * c[3];
    match plane {
        0 => c[2],
        1 => c[3] - c[2],
        2 => g + c[0],
        3 => g - c[0],
        4 => g + c[1],
        _ => g - c[1],
    }
}

/// The depth-range planes followed by the guard-band planes.
const ALL_PLANES: [usize; 6] = [0, 1, 2, 3, 4, 5];

/// The guard-band planes.
const GUARD_PLANES: [usize; 4] = [2, 3, 4, 5];

/// Clip a polygon against the guard band. A polygon inside the band is returned unchanged;
/// any other is clipped in `f64`.
fn clip_guard(poly: Vec<Corner>) -> Vec<Corner> {
    if poly.iter().all(|(c, _)| GUARD_PLANES.iter().all(|&plane| plane_distance(&c.map(f64::from), plane) >= 0.0)) {
        return poly;
    }
    clip_f64(&poly, &GUARD_PLANES)
}

/// The share of an edge's length within which an `f32` crossing is interpolated from the inside
/// corner instead of from the edge's first corner.
const NEAR_CORNER: f32 = 1.0 / 4096.0;

/// Where the edge from a corner at plane distance `da` to one at `db` crosses the plane, for an
/// `f32` clip: `(false, t)` for `a + (b − a) × t`, or `(true, t)` for `b + (a − b) × t` when the
/// crossing lies within [`NEAR_CORNER`] of the edge's length from `b` and `da` is finite. A
/// distance that overflowed keeps the first form, whose corner is then not finite. A difference
/// of finite distances that overflows `f32` is taken in `f64`.
pub(crate) fn f32_crossing(da: f32, db: f32) -> (bool, f32) {
    let share = |p: f32, q: f32| {
        let d = p - q;
        if d.is_finite() || !p.is_finite() || !q.is_finite() { p / d } else { (f64::from(p) / (f64::from(p) - f64::from(q))) as f32 }
    };
    if da.is_finite() && db.abs() < da.abs() * NEAR_CORNER { (true, share(db, da)) } else { (false, share(da, db)) }
}

/// Clip a polygon against `planes` (see [`plane_distance`]), interpolating in `f64` from the
/// corner nearer the plane.
fn clip_f64(poly: &[Corner], planes: &[usize]) -> Vec<Corner> {
    let mut p: Vec<([f64; 4], [f64; 3])> = poly.iter().map(|(c, w)| (c.map(f64::from), w.map(f64::from))).collect();
    for &plane in planes {
        if p.is_empty() {
            break;
        }
        let d = |c: &[f64; 4]| plane_distance(c, plane);
        let mut out = Vec::with_capacity(p.len() + 2);
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (da, db) = (d(&a.0), d(&b.0));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let (p, q, t) = if da.abs() <= db.abs() { (a, b, da / (da - db)) } else { (b, a, db / (db - da)) };
                let c: [f64; 4] = std::array::from_fn(|k| p.0[k] + (q.0[k] - p.0[k]) * t);
                let w: [f64; 3] = std::array::from_fn(|k| p.1[k] + (q.1[k] - p.1[k]) * t);
                out.push((c, w));
            }
        }
        p = out;
    }
    p.iter().map(|(c, w)| (c.map(|v| v as f32), w.map(|v| v as f32))).collect()
}

/// Clip a polygon (clip coords + original weights) against `0 ≤ z ≤ w`.
fn clip_poly(poly: Vec<Corner>) -> Vec<Corner> {
    let mut p = poly;
    for plane in 0..2 {
        if p.is_empty() {
            break;
        }
        let d = |c: &[f32; 4]| if plane == 0 { c[2] } else { c[3] - c[2] };
        let mut out = Vec::with_capacity(p.len() + 2);
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (da, db) = (d(&a.0), d(&b.0));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let (from_b, t) = f32_crossing(da, db);
                let (p, q) = if from_b { (b, a) } else { (a, b) };
                let mut c = [0.0; 4];
                let mut w = [0.0; 3];
                for k in 0..4 {
                    c[k] = p.0[k] + (q.0[k] - p.0[k]) * t;
                }
                for k in 0..3 {
                    w[k] = p.1[k] + (q.1[k] - p.1[k]) * t;
                }
                out.push((c, w));
            }
        }
        p = out;
    }
    p
}

/// The ndc depth of a corner clipped to `0 ≤ z ≤ w`, moved back to the end of the range when the
/// division by `w` rounds past it by a few ulps (a corner on the near plane can give 1 + 2^-23). A
/// depth further out is kept, and the depth test rejects it.
#[inline]
fn ndc_z(z: f32) -> f32 {
    const ROUNDING: f32 = 4.0 * f32::EPSILON;
    if (1.0..=1.0 + ROUNDING).contains(&z) {
        1.0
    } else if (-ROUNDING..0.0).contains(&z) {
        0.0
    } else {
        z
    }
}

/// The clipped polygon of triangle `t` (the index of its first index) projected to the screen,
/// or `None` when nothing of it is left or a corner is not finite.
fn project(s: &Scene, clip: &[[f32; 4]], t: usize) -> Option<(Vec<ScreenCorner>, bool)> {
    let (w, h) = (s.width as f64, s.height as f64);
    let ids = [s.indices[t] as usize, s.indices[t + 1] as usize, s.indices[t + 2] as usize];
    let tri = vec![(clip[ids[0]], [1.0, 0.0, 0.0]), (clip[ids[1]], [0.0, 1.0, 0.0]), (clip[ids[2]], [0.0, 0.0, 1.0])];
    let finite = |p: &[Corner]| p.iter().all(|(c, wt)| c.iter().chain(wt).all(|v| v.is_finite()));
    // The depth range in f32; when that overflows between far-apart corners, every plane in f64.
    let poly = clip_poly(tri.clone());
    let poly = if finite(&poly) { clip_guard(poly) } else { clip_f64(&tri, &ALL_PLANES) };
    if poly.len() < 3 || !finite(&poly) {
        return None;
    }
    let scr: Vec<ScreenCorner> = poly
        .iter()
        .map(|(c, wt)| {
            let iw = 1.0 / c[3];
            let (nx, ny) = (c[0] * iw, c[1] * iw);
            // A corner on the near plane keeps a depth of 1 even when `w * (1 / w)` rounds below 1.
            let z = if c[2] == c[3] { 1.0 } else { ndc_z(c[2] * iw) };
            ([(nx as f64 + 1.0) * 0.5 * w, (1.0 - ny as f64) * 0.5 * h], z, f64::from(iw), *wt)
        })
        .collect();
    let ok = |s: &ScreenCorner| s.0.iter().all(|v| v.is_finite()) && s.1.is_finite() && s.2.is_finite();
    if scr.iter().all(ok) {
        return Some((scr, false));
    }
    // A tiny w overflows 1/w in f32: project in f64, with 1/w scaled by a common factor so the
    // largest is 1 (the interpolation weights use only their ratios). The scaled values stay in
    // f64, since a ratio below the f32 range would round to 0 and drop the corner's weight.
    let iw: Vec<f64> = poly.iter().map(|(c, _)| 1.0 / f64::from(c[3])).collect();
    let top = iw.iter().fold(0.0f64, |a, &b| a.max(b));
    let scr: Vec<ScreenCorner> = poly
        .iter()
        .zip(&iw)
        .map(|((c, wt), &iw)| {
            let (nx, ny) = (f64::from(c[0]) * iw, f64::from(c[1]) * iw);
            ([(nx + 1.0) * 0.5 * w, (1.0 - ny) * 0.5 * h], ndc_z((f64::from(c[2]) * iw) as f32), iw / top, *wt)
        })
        .collect();
    scr.iter().all(ok).then_some((scr, true))
}

/// The screen triangles of a projected polygon, fanned from its first corner and clamped to the
/// viewport, appended to `out`.
fn fan(s: &Scene, scr: &[ScreenCorner], wide: bool, tri: u32, out: &mut Vec<STri>) {
    // Facing from the polygon's screen-space winding (y down: negative = front).
    let mut area = 0.0;
    for i in 0..scr.len() {
        let (a, b) = (scr[i].0, scr[(i + 1) % scr.len()].0);
        area += a[0] * b[1] - b[0] * a[1];
    }
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let front = area < 0.0;
    for k in 1..scr.len() - 1 {
        let c = [scr[0], scr[k], scr[k + 1]];
        let mut x0 = f64::INFINITY;
        let mut y0 = f64::INFINITY;
        let mut x1 = f64::NEG_INFINITY;
        let mut y1 = f64::NEG_INFINITY;
        for v in &c {
            x0 = x0.min(v.0[0]);
            y0 = y0.min(v.0[1]);
            x1 = x1.max(v.0[0]);
            y1 = y1.max(v.0[1]);
        }
        // Clamped on both sides to the viewport before narrowing to i32.
        let (w, h) = (i64::from(s.width.min(i32::MAX as u32)), i64::from(s.height.min(i32::MAX as u32)));
        let bbox = [
            (x0.floor() as i64).clamp(0, w) as i32,
            (y0.floor() as i64).clamp(0, h) as i32,
            (x1.ceil() as i64).clamp(0, w) as i32,
            (y1.ceil() as i64).clamp(0, h) as i32,
        ];
        if bbox[0] >= bbox[2] || bbox[1] >= bbox[3] {
            continue;
        }
        out.push(STri {
            p: [c[0].0, c[1].0, c[2].0],
            z: [c[0].1, c[1].1, c[2].1],
            inv_w: [c[0].2, c[1].2, c[2].2],
            wide,
            w: [c[0].3, c[1].3, c[2].3],
            tri,
            front,
            bbox,
        });
    }
}

/// Set up the screen triangles of index range `range`, adding each one's coverage tests (its
/// bounding-box pixels, plus one) to `work`. Stops with [`RenderError::TooMuchWork`] as soon as
/// `work` passes `limit`, before more triangles are kept.
fn setup(s: &Scene, clip: &[[f32; 4]], range: std::ops::Range<usize>, work: &mut u64, limit: u64) -> Result<Vec<STri>, RenderError> {
    let mut out = vec![];
    for t in range.step_by(3) {
        let mat = s.vertices[s.indices[t] as usize].material as usize;
        if !s.materials.get(mat).is_some_and(|m| m.visible) {
            continue;
        }
        if let Some((scr, wide)) = project(s, clip, t) {
            let first = out.len();
            fan(s, &scr, wide, (t / 3) as u32, &mut out);
            for st in &out[first..] {
                let area = (st.bbox[2] - st.bbox[0]) as u64 * (st.bbox[3] - st.bbox[1]) as u64;
                *work = work.saturating_add(area + 1);
            }
            if *work > limit {
                return Err(RenderError::TooMuchWork { needed: *work, limit });
            }
        }
    }
    Ok(out)
}

/// Coverage of a pixel center: (ndc z, perspective-correct weights over the screen corners).
#[inline]
fn cover(t: &STri, px: f64, py: f64) -> Option<(f32, [f32; 3])> {
    let [a, b, c] = t.p;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    // Orient so the area is positive.
    let (b, c, swap) = if area < 0.0 { (c, b, true) } else { (b, c, false) };
    let area = area.abs();
    let edge = |p: [f64; 2], q: [f64; 2]| -> f64 { (q[0] - p[0]) * (py - p[1]) - (q[1] - p[1]) * (px - p[0]) };
    let top_left = |p: [f64; 2], q: [f64; 2]| -> bool {
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        dy < 0.0 || (dy == 0.0 && dx > 0.0)
    };
    let e0 = edge(b, c); // opposite a
    let e1 = edge(c, a); // opposite b
    let e2 = edge(a, b); // opposite c
    let inside = |e: f64, p: [f64; 2], q: [f64; 2]| e > 0.0 || (e == 0.0 && top_left(p, q));
    if !(inside(e0, b, c) && inside(e1, c, a) && inside(e2, a, b)) {
        return None;
    }
    let (l0, l1, l2) = (e0 / area, e1 / area, e2 / area);
    // Back to the stored corner order.
    let l = if swap { [l0, l2, l1] } else { [l0, l1, l2] };
    let lf = l.map(|v| v as f32);
    // The depth stays inside the corners' depth range, where rounding of the weights could carry
    // it past (three corners at 1 can give 1 + 2^-23).
    let (zlo, zhi) = (t.z[0].min(t.z[1]).min(t.z[2]), t.z[0].max(t.z[1]).max(t.z[2]));
    let z = (lf[0] * t.z[0] + lf[1] * t.z[1] + lf[2] * t.z[2]).clamp(zlo, zhi);
    if !t.wide {
        let q = [0, 1, 2].map(|k| lf[k] * t.inv_w[k] as f32);
        let sum = q[0] + q[1] + q[2];
        if sum > 0.0 && sum.is_finite() {
            return Some((z, [q[0] / sum, q[1] / sum, q[2] / sum]));
        }
    }
    // A 1/w ratio below the f32 range rounds to 0: the weights are taken in f64.
    let q = [0, 1, 2].map(|k| l[k] * t.inv_w[k]);
    let sum = q[0] + q[1] + q[2];
    if sum.is_nan() || sum <= 0.0 {
        return None;
    }
    Some((z, [(q[0] / sum) as f32, (q[1] / sum) as f32, (q[2] / sum) as f32]))
}

/// Interpolate the original triangle's vertex attributes at screen-corner weights `l`.
fn frag(s: &Scene, t: &STri, l: [f32; 3]) -> Frag {
    let base = t.tri as usize * 3;
    let v: [&Vertex; 3] = [0, 1, 2].map(|k| &s.vertices[s.indices[base + k] as usize]);
    // Weights over the original vertices.
    let mut wv = [0.0f32; 3];
    for c in 0..3 {
        for k in 0..3 {
            wv[k] += l[c] * t.w[c][k];
        }
    }
    let mut f = Frag { pos: [0.0; 3], normal: [0.0; 3], uv: [0.0; 2], tangent: [0.0; 4], material: v[0].material, front: t.front };
    for k in 0..3 {
        let x = wv[k];
        for i in 0..3 {
            f.pos[i] += v[k].pos[i] * x;
            f.normal[i] += v[k].normal[i] * x;
        }
        for i in 0..2 {
            f.uv[i] += v[k].uv[i] * x;
        }
        for i in 0..4 {
            f.tangent[i] += v[k].tangent[i] * x;
        }
    }
    f.tangent[3] = v[0].tangent[3];
    f
}

const BAND: i32 = 16;

/// The clip coordinates of every vertex, or the first vertex whose clip position is not finite.
fn clip_positions(s: &Scene) -> Result<Vec<[f32; 4]>, RenderError> {
    s.vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let c = mat_mul(&s.clip, v.pos);
            if c.iter().all(|x| x.is_finite()) { Ok(c) } else { Err(RenderError::BadClipPosition(i)) }
        })
        .collect()
}

/// The screen triangles of each band of `BAND` rows, by index into `ts`.
fn bin(ts: &[STri], bands: i32) -> Vec<Vec<u32>> {
    let mut b = vec![vec![]; bands.max(0) as usize];
    for (i, t) in ts.iter().enumerate() {
        for band in (t.bbox[1] / BAND)..((t.bbox[3] + BAND - 1) / BAND).min(bands) {
            b[band as usize].push(i as u32);
        }
    }
    b
}

/// One band of rows being rendered: its first row, its row count and the raster width.
struct Band<'a> {
    s: &'a Scene,
    y0: i32,
    rows: usize,
    w: usize,
    spent: &'a AtomicU64,
    limit: u64,
    /// The sign of the determinant of the view's upper-left 3 × 3, which keeps an auxiliary
    /// normal on its side.
    view_sign: f64,
}

/// The screen triangles of one pass and the indices of those in the current band.
#[derive(Clone, Copy)]
struct Pass<'a> {
    tris: &'a [STri],
    bins: &'a [u32],
}

/// Per pixel: (screen triangle, ndc z, weights); `u32::MAX` and [`EMPTY`] where no triangle
/// covers it.
type Visibility = Vec<(u32, f32, [f32; 3])>;

/// The surviving opaque fragment that [`Band::fallback`] finds for a discarded pixel.
#[derive(Clone, Copy)]
struct FallbackFragment {
    ndc_z: f32,
    color: [f32; 4],
    camera_depth: f32,
}

/// The fallback fragments and, for auxiliary renders, their screen triangles and weights.
struct Fallback {
    fragments: Vec<Option<FallbackFragment>>,
    aux: Option<Vec<(u32, [f32; 3])>>,
}

/// The visibility depth of a pixel with no opaque surface: below the far plane's 0, so a
/// fragment on the far plane is drawn.
const EMPTY: f32 = -1.0;

/// The rounding error, relative to the largest component, below which an auxiliary normal's
/// component is used without an exact expansion: under half an `f32` step of a unit normal.
const NORMAL_ERROR: f64 = 1.0 / (1u64 << 26) as f64;

/// Whether ndc depth `z` is inside the depth range and nearer than `than`.
#[inline]
fn nearer(z: f32, than: f32) -> bool {
    z > than && (0.0..=1.0).contains(&z)
}

impl Band<'_> {
    /// Camera-space depth of a world point, NaN when it overflows `f32` (infinity marks an
    /// empty pixel, and [`try_render`] rejects NaN).
    fn cam_z(&self, p: [f32; 3]) -> f32 {
        let view = self.s.view;
        let z = view[2][0] * p[0] + view[2][1] * p[1] + view[2][2] * p[2] + view[2][3];
        if z.is_finite() { z } else { f32::NAN }
    }

    /// The untranslated camera-depth dot product in `f64` for auxiliary surface comparisons.
    fn depth_tie_key(&self, p: [f32; 3]) -> f64 {
        let row = self.s.view[2].map(f64::from);
        row[0] * f64::from(p[0]) + row[1] * f64::from(p[1]) + row[2] * f64::from(p[2])
    }

    /// The unit view-space normal for [`AuxPlanes::normal`] of screen triangle `t` at
    /// screen-corner weights `l`. The vertex normals are interpolated, normalized and turned in
    /// `f64`, so finite normals near the top of the `f32` range do not overflow.
    /// [`crate::scene::validate_aux`] has checked that the view's 3 × 3 is invertible, so the
    /// turned vector has a length above 0.
    fn view_normal(&self, t: &STri, l: [f32; 3]) -> [f32; 3] {
        let unit = |v: [f64; 3], floor: f64| {
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            (len > floor && len.is_finite()).then(|| v.map(|x| x / len))
        };
        let s = self.s;
        let base = t.tri as usize * 3;
        // The weights over the original vertices, as `frag` computes them.
        let mut wv = [0.0f32; 3];
        for c in 0..3 {
            for k in 0..3 {
                wv[k] += l[c] * t.w[c][k];
            }
        }
        let interpolation: [[(f64, f64); 3]; 3] =
            std::array::from_fn(|i| std::array::from_fn(|k| (f64::from(s.vertices[s.indices[base + k] as usize].normal[i]), f64::from(wv[k]))));
        let sum = interpolation.map(crate::scene::sum_of_products);
        // The interpolated normal is turned as it is and normalized after, so its components keep
        // their exact ratios through the transform.
        let mut n = if unit(sum, 1e-20).is_some() { sum } else { [0.0, 0.0, -1.0] };
        if !t.front {
            n = n.map(|x| -x);
        }
        // Transform the normal by the cofactor matrix and the determinant's sign.
        // A row takes an exact expansion when its rounding bound is not negligible next to the
        // largest row, which sets the normalized result's scale.
        let row = |r: usize| -> [f64; 3] { std::array::from_fn(|c| f64::from(self.s.view[r][c])) };
        let (a, b, c) = (row(0), row(1), row(2));
        let pairs = [(b, c), (c, a), (a, b)];
        let terms: [[(f64, f64); 6]; 3] = std::array::from_fn(|i| {
            let (p, q) = pairs[i];
            [(p[1] * q[2], n[0]), (-(p[2] * q[1]), n[0]), (p[2] * q[0], n[1]), (-(p[0] * q[2]), n[1]), (p[0] * q[1], n[2]), (-(p[1] * q[0]), n[2])]
        });
        let fast: [(f64, f64); 3] = terms.map(|t| {
            let (dot, magnitude) = t.iter().fold((0.0f64, 0.0f64), |(dot, magnitude), &(x, y)| {
                let product = x * y;
                (dot + product, magnitude + product.abs())
            });
            (dot, magnitude * (8.0 * f64::EPSILON))
        });
        let big = fast.iter().fold(0.0f64, |m, &(dot, _)| m.max(dot.abs()));
        let r: [f64; 3] = std::array::from_fn(|i| {
            let (dot, bound) = fast[i];
            let dot = if bound <= big * NORMAL_ERROR { dot } else { crate::scene::sum_of_products(terms[i]) };
            self.view_sign * dot
        });
        unit(r, 0.0).map_or([f32::NAN; 3], |r| r.map(|x| x as f32))
    }

    /// The part ID of screen triangle `t`.
    fn part(&self, t: &STri) -> u32 {
        self.s.part_ids.get(t.tri as usize).copied().unwrap_or(NO_PART)
    }

    /// The nearest opaque triangle covering each pixel of the band.
    fn visibility(&self, opaque: Pass) -> Visibility {
        let (w, y0, rows) = (self.w, self.y0, self.rows);
        let mut vis: Visibility = vec![(u32::MAX, EMPTY, [0.0; 3]); rows * w];
        for &ti in opaque.bins {
            let t = &opaque.tris[ti as usize];
            for y in t.bbox[1].max(y0)..t.bbox[3].min(y0 + rows as i32) {
                let r = (y - y0) as usize * w;
                for x in t.bbox[0]..t.bbox[2] {
                    if let Some((z, l)) = cover(t, x as f64 + 0.5, y as f64 + 0.5) {
                        let v = &mut vis[r + x as usize];
                        if nearer(z, v.1) {
                            *v = (ti, z, l);
                        }
                    }
                }
            }
        }
        vis
    }

    /// Shade each pixel's visible opaque fragment. A discarded fragment (alpha test, back face)
    /// gives way to the nearest surviving fragment under the pixel, and the pixel's visibility
    /// depth becomes that fragment's ([`EMPTY`] when none survives).
    /// When `aux` is given, each shaded pixel's fragment with alpha above 0 becomes its auxiliary
    /// surface.
    fn shade_opaque(
        &self,
        opaque: Pass,
        vis: &mut Visibility,
        crow: &mut [[f32; 4]],
        drow: &mut [f32],
        aux: &mut Option<AuxRow>,
    ) -> Result<(), RenderError> {
        let s = self.s;
        let mut discarded = vec![false; self.rows * self.w];
        for i in 0..self.rows * self.w {
            let (ti, _, l) = vis[i];
            if ti == u32::MAX {
                continue;
            }
            let t = &opaque.tris[ti as usize];
            let f = frag(s, t, l);
            match shade(s, &f) {
                Some(c) => {
                    crow[i] = c;
                    drow[i] = self.cam_z(f.pos);
                    if let Some(a) = aux
                        && c[3] > 0.0
                    {
                        a.set(i, drow[i], self.depth_tie_key(f.pos), self.view_normal(t, l), self.part(t));
                    }
                }
                None => discarded[i] = true,
            }
        }
        if !discarded.contains(&true) {
            return Ok(());
        }
        let fallback = self.fallback(opaque, vis, &discarded, aux.is_some())?;
        for (i, best) in fallback.fragments.into_iter().enumerate() {
            if !discarded[i] {
                continue;
            }
            match best {
                Some(f) => {
                    crow[i] = f.color;
                    drow[i] = f.camera_depth;
                    vis[i].1 = f.ndc_z;
                    if let Some(a) = aux
                        && f.color[3] > 0.0
                        && let Some(surface) = &fallback.aux
                    {
                        let (ti, l) = surface[i];
                        let t = &opaque.tris[ti as usize];
                        a.set(i, f.camera_depth, self.depth_tie_key(frag(s, t, l).pos), self.view_normal(t, l), self.part(t));
                    }
                }
                None => vis[i].1 = EMPTY,
            }
        }
        Ok(())
    }

    /// For each discarded pixel of the band, the nearest surviving opaque fragment of a screen
    /// triangle other than the pixel's visible one, inside the depth range as in
    /// [`Band::visibility`]. Triangles are
    /// visited in index order over their bounding boxes, and among fragments at equal depth the
    /// first triangle's is kept. Triangle indices and weights are stored only when `aux` is true.
    /// Coverage tests count toward [`Limits::max_work`].
    fn fallback(&self, opaque: Pass, vis: &Visibility, discarded: &[bool], aux: bool) -> Result<Fallback, RenderError> {
        let (s, w, y0, rows) = (self.s, self.w, self.y0, self.rows);
        let mut best: Vec<Option<FallbackFragment>> = vec![None; rows * w];
        let mut surface = aux.then(|| vec![(u32::MAX, [0.0; 3]); rows * w]);
        for &tj in opaque.bins {
            let t2 = &opaque.tris[tj as usize];
            let mut tests = 0u64;
            for y in t2.bbox[1].max(y0)..t2.bbox[3].min(y0 + rows as i32) {
                let r = (y - y0) as usize * w;
                for x in t2.bbox[0]..t2.bbox[2] {
                    let i = r + x as usize;
                    if !discarded[i] || vis[i].0 == tj {
                        continue;
                    }
                    tests += 1;
                    if let Some((z, l2)) = cover(t2, x as f64 + 0.5, y as f64 + 0.5)
                        && nearer(z, best[i].map_or(EMPTY, |b| b.ndc_z))
                    {
                        let f2 = frag(s, t2, l2);
                        if let Some(c) = shade(s, &f2) {
                            best[i] = Some(FallbackFragment { ndc_z: z, color: c, camera_depth: self.cam_z(f2.pos) });
                            if let Some(surface) = &mut surface {
                                surface[i] = (tj, l2);
                            }
                        }
                    }
                }
            }
            let needed = self.spent.fetch_add(tests, Ordering::Relaxed).saturating_add(tests);
            if needed > self.limit {
                return Err(RenderError::TooMuchWork { needed, limit: self.limit });
            }
        }
        Ok(Fallback { fragments: best, aux: surface })
    }

    /// Transparent fragments in order, blended over the opaque result where they are nearer.
    /// When `aux` is given, a fragment with alpha above 0 is offered as the pixel's auxiliary
    /// surface.
    fn blend_transparent(&self, trans: Pass, vis: &Visibility, crow: &mut [[f32; 4]], aux: &mut Option<AuxRow>) {
        let (s, w, y0, rows) = (self.s, self.w, self.y0, self.rows);
        for &ti in trans.bins {
            let t = &trans.tris[ti as usize];
            for y in t.bbox[1].max(y0)..t.bbox[3].min(y0 + rows as i32) {
                let r = (y - y0) as usize * w;
                for x in t.bbox[0]..t.bbox[2] {
                    let i = r + x as usize;
                    if let Some((z, l)) = cover(t, x as f64 + 0.5, y as f64 + 0.5)
                        && nearer(z, vis[i].1)
                    {
                        let f = frag(s, t, l);
                        let Some(c) = shade(s, &f) else { continue };
                        let d = crow[i];
                        let k = 1.0 - c[3];
                        crow[i] = [c[0] + d[0] * k, c[1] + d[1] * k, c[2] + d[2] * k, c[3] + d[3] * k];
                        if let Some(a) = aux
                            && c[3] > 0.0
                        {
                            a.offer(i, self.cam_z(f.pos), self.depth_tie_key(f.pos), || self.view_normal(t, l), self.part(t));
                        }
                    }
                }
            }
        }
    }
}

/// Rasterize and shade set-up screen triangles into a target of `pixels` pixels, with the
/// auxiliary planes when `aux` is true (empty planes otherwise).
fn raster(s: &Scene, opaque: &[STri], trans: &[STri], pixels: usize, aux: bool, work: u64, limit: u64) -> Result<(Target, AuxPlanes), RenderError> {
    let (w, h) = (s.width as usize, s.height as usize);
    let bands = (h as i32 + BAND - 1) / BAND;
    let ob = bin(opaque, bands);
    let tb = bin(trans, bands);
    let mut color = vec![[0.0f32; 4]; pixels];
    let mut depth = vec![f32::INFINITY; pixels];
    let spent = AtomicU64::new(work);
    let band_rows = w * BAND as usize;
    let view_sign = crate::scene::det_sign3(&s.view).unwrap_or(1.0);
    let render = |band: usize, crow: &mut [[f32; 4]], drow: &mut [f32], mut arow: Option<AuxRow>| -> Result<(), RenderError> {
        let b = Band { s, y0: band as i32 * BAND, rows: crow.len() / w, w, spent: &spent, limit, view_sign };
        let (op, tp) = (Pass { tris: opaque, bins: &ob[band] }, Pass { tris: trans, bins: &tb[band] });
        let mut vis = b.visibility(op);
        b.shade_opaque(op, &mut vis, crow, drow, &mut arow)?;
        b.blend_transparent(tp, &vis, crow, &mut arow);
        Ok(())
    };
    let mut planes = if aux {
        AuxPlanes { depth: vec![f32::INFINITY; pixels], normal: vec![[0.0; 3]; pixels], part_id: vec![NO_PART; pixels] }
    } else {
        AuxPlanes::default()
    };
    if aux {
        color
            .par_chunks_mut(band_rows)
            .zip(depth.par_chunks_mut(band_rows))
            .zip(planes.depth.par_chunks_mut(band_rows))
            .zip(planes.normal.par_chunks_mut(band_rows))
            .zip(planes.part_id.par_chunks_mut(band_rows))
            .enumerate()
            .try_for_each(|(band, ((((crow, drow), depth), normal), part))| {
                let precise_depth = vec![f64::INFINITY; depth.len()];
                render(band, crow, drow, Some(AuxRow { depth, precise_depth, normal, part }))
            })?;
    } else {
        color
            .par_chunks_mut(band_rows)
            .zip(depth.par_chunks_mut(band_rows))
            .enumerate()
            .try_for_each(|(band, (crow, drow))| render(band, crow, drow, None))?;
    }
    Ok((Target { width: s.width, height: s.height, color, depth }, planes))
}

/// Checks the scene (with the checks of the auxiliary outputs when `aux` is true) and sets up
/// its screen triangles: (pixel count, opaque, transparent, preparation work).
fn prepare(s: &Scene, limits: &Limits, aux: bool) -> Result<(usize, Vec<STri>, Vec<STri>, u64), RenderError> {
    if aux {
        limits.check_aux(s.width, s.height, None)?;
    }
    let pixels = validate(s, limits)?;
    validate_passes(s)?;
    if aux {
        validate_aux(s)?;
    }
    validate_shadow_refs(s)?;
    let clip = clip_positions(s)?;
    let mut work = 0;
    let opaque = setup(s, &clip, 0..s.opaque_count as usize, &mut work, limits.max_work)?;
    let trans = setup(s, &clip, s.opaque_count as usize..s.indices.len(), &mut work, limits.max_work)?;
    Ok((pixels, opaque, trans, work))
}

/// The first pixel whose color is not finite or whose depth is NaN: finite inputs near the top
/// of the `f32` range can still overflow in shading.
fn bad_pixel(t: &Target) -> Option<usize> {
    t.color.iter().zip(&t.depth).position(|(c, d)| !c.iter().all(|v| v.is_finite()) || d.is_nan())
}

/// Rasterize and shade the scene at its raster size.
///
/// The scene is checked first (see [`Limits`]); an empty scene gives a transparent target with
/// infinite depth. A triangle whose clipped polygon has zero area draws nothing.
pub fn try_render(s: &Scene, limits: &Limits) -> Result<Target, RenderError> {
    let (pixels, opaque, trans, work) = prepare(s, limits, false)?;
    let (t, _) = raster(s, &opaque, &trans, pixels, false, work, limits.max_work)?;
    match bad_pixel(&t) {
        Some(i) => Err(RenderError::BadPixel(i)),
        None => Ok(t),
    }
}

/// [`try_render`] with the auxiliary outputs ([`AuxPlanes`]): the same target, bit for bit, and
/// the camera depth, view-space normal and part ID of each pixel's surface.
///
/// Besides the checks of [`try_render`], [`Scene::part_ids`] must hold one ID per triangle and
/// none may be [`NO_PART`], and, when the scene has a triangle, the upper-left 3 × 3 of
/// [`Scene::view`] must be invertible. The
/// output holds 20 more bytes per raster pixel than [`try_render`]. Each active band also holds
/// 8 bytes per pixel for depth comparisons and, during fallback shading, 16 bytes per pixel for
/// triangle indices and weights. The byte check reserves all 24 band bytes per raster pixel,
/// for a total of 84 bytes per raster pixel that must fit `isize::MAX` bytes.
pub fn try_render_with_aux(s: &Scene, limits: &Limits) -> Result<AuxTarget, RenderError> {
    let (pixels, opaque, trans, work) = prepare(s, limits, true)?;
    let (target, aux) = raster(s, &opaque, &trans, pixels, true, work, limits.max_work)?;
    let bad_aux = || aux.depth.iter().zip(&aux.normal).position(|(d, n)| d.is_nan() || !n.iter().all(|v| v.is_finite()));
    match bad_pixel(&target).or_else(bad_aux) {
        Some(i) => Err(RenderError::BadPixel(i)),
        None => Ok(AuxTarget { target, aux }),
    }
}

#[cfg(test)]
mod tests {
    use super::{AtomicU64, AuxRow, Band, FallbackFragment, Pass, STri, cover, f32_crossing, fan, project};
    use crate::scene::{Scene, Vertex};

    #[test]
    fn equal_large_clip_depth_and_w_project_to_one() {
        let s = Scene { width: 1, height: 1, indices: vec![0, 1, 2], ..Scene::default() };
        let rounded_below_one = (1..=100).map(|w| w as f32).find(|&w| w * (1.0 / w) < 1.0);
        assert!(rounded_below_one.is_some());
        for scale in [1.000005e38, rounded_below_one.unwrap_or_default()] {
            let clip = [[-0.5 * scale, -0.5 * scale, scale, scale], [0.5 * scale, -0.5 * scale, scale, scale], [0.0, 0.5 * scale, scale, scale]];
            let (scr, _) = project(&s, &clip, 0).unwrap_or_default();
            assert_eq!(scr.len(), 3);
            for (_, z, _, _) in scr {
                assert_eq!(z.to_bits(), 1.0f32.to_bits());
            }
        }
    }

    #[test]
    fn a_covered_fragment_on_the_near_plane_keeps_a_depth_of_one() {
        // The rounded f32 weights here sum to just above 1, which put the depth past the range.
        let d = 17.0 * 2f64.powi(-29);
        let t = STri {
            p: [[0.375, 0.5 - d], [0.875, 0.5 - d], [0.655, 1.0]],
            z: [1.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0, 0, 1, 1],
        };
        let (z, _) = cover(&t, 0.5, 0.5).unwrap_or((f32::NAN, [0.0; 3]));
        assert_eq!(z, 1.0);
    }

    #[test]
    fn wide_projection_preserves_subnormal_weights_on_an_included_edge() {
        let s = Scene { width: 8, height: 8, indices: vec![0, 1, 2], ..Scene::default() };
        for (small, large) in [(1.0, 1.0), (f32::from_bits(1 << 21), 2097152.0)] {
            let clip = [
                [-0.875 * small, -0.125 * small, 0.5 * small, small],
                [-0.875 * large, 0.875 * large, 0.5 * large, large],
                [0.125 * large, 0.875 * large, 0.5 * large, large],
            ];
            let (scr, wide) = project(&s, &clip, 0).unwrap();
            let mut tris = Vec::new();
            fan(&s, &scr, wide, 0, &mut tris);
            assert_eq!(tris.len(), 1);
            let (_, weights) = cover(&tris[0], 1.5, 0.5).unwrap();
            assert_eq!(weights, [0.0, 0.75, 0.25]);
        }
    }

    #[test]
    fn a_crossing_whose_distance_difference_overflows_is_taken_in_f64() {
        // −3e38 − 1e38 overflows f32; the plane lies three quarters of the way along the edge.
        assert_eq!(f32_crossing(-3e38, 1e38), (false, 0.75));
        assert_eq!(f32_crossing(1e38, -3e38), (false, 0.25));
    }

    #[test]
    fn an_auxiliary_normal_near_the_top_of_f32_is_interpolated_in_f64() {
        // Three normals of `[f32::MAX, 0, 0]` at weights whose sum is just above 1: the weighted
        // sum overflows `f32` and must still give the normal's direction.
        let v = Vertex { normal: [f32::MAX, 0.0, 0.0], ..Vertex::default() };
        let id = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let s = Scene { vertices: vec![v; 3], indices: vec![0, 1, 2], view: id, ..Scene::default() };
        let t = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        let l = [0.5, 0.25, 0.25 + 2f32.powi(-22)];
        assert_eq!(b.view_normal(&t, l), [1.0, 0.0, 0.0]);
        let back = STri { front: false, ..t };
        assert_eq!(b.view_normal(&back, l), [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn an_interpolated_auxiliary_normal_preserves_small_components_after_cancellation() {
        let view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let vertices = [2f32.powi(99), 1.0, -2f32.powi(100)].map(|x| Vertex { normal: [x, 0.0, 0.0], ..Vertex::default() });
        let s = Scene { vertices: vertices.to_vec(), indices: vec![0, 1, 2], view, ..Scene::default() };
        let t = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        assert_eq!(b.view_normal(&t, [0.5, 0.25, 0.25]), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_view_scale_preserves_a_small_interpolated_normal_component_after_cancellation() {
        let view = [[2f32.powi(-61), 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let vertices = [2f32.powi(62), 1.0, -2f32.powi(62)].map(|x| Vertex { normal: [x, 2f32.powi(60), 0.0], ..Vertex::default() });
        let s = Scene { vertices: vertices.to_vec(), indices: vec![0, 1, 2], view, ..Scene::default() };
        let t = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        let n = b.view_normal(&t, [0.25, 0.5, 0.25]);
        assert!(n.iter().all(|x| x.is_finite()));
        assert!(n[0] > 0.0);
        assert_eq!(n[0], n[1]);
        assert_eq!(n[2], 0.0);
        assert!((n[0] * n[0] + n[1] * n[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_non_auxiliary_fallback_keeps_only_the_baseline_fragment_buffer() {
        type BaselineFragment = (f32, [f32; 4], f32);
        assert_eq!(std::mem::size_of::<FallbackFragment>(), std::mem::size_of::<BaselineFragment>());
        assert_eq!(std::mem::size_of::<Option<FallbackFragment>>(), std::mem::size_of::<Option<BaselineFragment>>());
        let s = Scene::default();
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 2, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        let pass = Pass { tris: &[], bins: &[] };
        let vis = vec![(u32::MAX, super::EMPTY, [0.0; 3]); 2];
        let baseline = b.fallback(pass, &vis, &[true; 2], false).unwrap();
        assert_eq!(baseline.fragments.len(), 2);
        assert!(baseline.aux.is_none());
        let auxiliary = b.fallback(pass, &vis, &[true; 2], true).unwrap();
        assert_eq!(auxiliary.aux.unwrap().len(), 2);
    }

    #[test]
    fn auxiliary_depth_ties_keep_the_nearer_surface_in_f64() {
        let mut s = Scene::default();
        s.view[2] = [1.0, 0.0, 1.0, 0.0];
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        let (far, near) = ([2f32.powi(-25), 0.0, 1.0], [0.0, 0.0, 1.0]);
        assert_eq!(b.cam_z(far), b.cam_z(near));
        assert!(b.depth_tie_key(near) < b.depth_tie_key(far));
        let mut depth = [f32::INFINITY];
        let mut normal = [[0.0; 3]];
        let mut part = [super::NO_PART];
        let mut row = AuxRow { depth: &mut depth, precise_depth: vec![f64::INFINITY], normal: &mut normal, part: &mut part };
        let n = [1.0, 0.0, 0.0];
        row.offer(0, b.cam_z(far), b.depth_tie_key(far), || n, 10);
        row.offer(0, b.cam_z(near), b.depth_tie_key(near), || n, 20);
        assert_eq!(row.part[0], 20);
        row.offer(0, b.cam_z(far), b.depth_tie_key(far), || panic!("farther surface replaced the nearer one"), 10);
        assert_eq!(row.part[0], 20);
        row.set(0, b.cam_z(far), b.depth_tie_key(far), n, 30);
        row.offer(0, b.cam_z(near), b.depth_tie_key(near), || n, 20);
        assert_eq!(row.part[0], 20);
        row.offer(0, f32::NAN, f64::NAN, || n, 40);
        row.offer(0, b.cam_z(near), b.depth_tie_key(near), || panic!("NaN surface was replaced"), 20);
        assert_eq!(row.part[0], 40);
        assert!(row.depth[0].is_nan());
    }

    #[test]
    fn auxiliary_depth_ties_ignore_large_camera_translations() {
        let mut s = Scene::default();
        s.view[2] = [0.0, 0.0, 1.0, 2f32.powi(60)];
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0 };
        let (near, far) = ([0.0, 0.0, 0.25], [0.0, 0.0, 0.5]);
        assert_eq!(b.cam_z(near), b.cam_z(far));
        let mut depth = [f32::INFINITY];
        let mut normal = [[0.0; 3]];
        let mut part = [super::NO_PART];
        let mut row = AuxRow { depth: &mut depth, precise_depth: vec![f64::INFINITY], normal: &mut normal, part: &mut part };
        let n = [1.0, 0.0, 0.0];
        row.set(0, b.cam_z(far), b.depth_tie_key(far), n, 10);
        row.offer(0, b.cam_z(near), b.depth_tie_key(near), || n, 20);
        assert_eq!(row.part[0], 20);
        assert_eq!(row.depth[0], b.cam_z(near));
        row.offer(0, b.cam_z(far), b.depth_tie_key(far), || panic!("farther surface replaced the nearer one"), 10);
        assert_eq!(row.part[0], 20);
        row.offer(0, b.cam_z(near), b.depth_tie_key(near), || panic!("equal depth replaced the surface"), 30);
        assert_eq!(row.part[0], 20);
    }

    #[test]
    fn a_view_whose_cofactors_nearly_cancel_still_turns_the_normal() {
        // The view's determinant is −2^-60, and the rounded cofactors give the normal [1, 1, 0] a
        // dot product of 0 with every row; the exact ones turn it to [1, 0, 0].
        let e = 2f32.powi(-30);
        let view = [[1.0, 1.0, 0.0, 0.0], [1.0, 1.0, e, 0.0], [0.0, e, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let v = Vertex { normal: [1.0, 1.0, 0.0], ..Vertex::default() };
        let s = Scene { vertices: vec![v; 3], indices: vec![0, 1, 2], view, ..Scene::default() };
        let t = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let spent = AtomicU64::new(0);
        let view_sign = crate::scene::det_sign3(&s.view).unwrap_or(f64::NAN);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign };
        assert_eq!(b.view_normal(&t, [1.0 / 3.0; 3]), [1.0, 0.0, 0.0]);
        // A normal whose normalized components round by different amounts still turns exactly.
        let view = [[1.0, 3.0, 0.0, 0.0], [1.0, 3.0, e, 0.0], [0.0, e, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let v = Vertex { normal: [1.0, 3.0, 0.0], ..Vertex::default() };
        let s = Scene { vertices: vec![v; 3], indices: vec![0, 1, 2], view, ..Scene::default() };
        let view_sign = crate::scene::det_sign3(&s.view).unwrap_or(f64::NAN);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign };
        assert_eq!(b.view_normal(&t, [1.0 / 3.0; 3]), [1.0, 0.0, 0.0]);
    }
}

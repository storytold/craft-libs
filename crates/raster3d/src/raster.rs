//! The triangle rasterizer.
//!
//! Triangles are clipped against the depth range (`0 ≤ z ≤ w`) and a guard band in x and y,
//! set up in screen space and scanned per band of rows (in parallel with the `parallel`
//! feature) with edge functions (pixel centers, top-left fill rule) and perspective-correct
//! barycentrics. Opaque triangles resolve visibility first (reversed depth: larger ndc z is
//! nearer) and each pixel is shaded once; transparent triangles (already sorted back to front)
//! are then shaded per fragment and blended over, depth-tested against the opaque surfaces.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::scene::{NO_PART, Scene, Vertex, validate, validate_aux, validate_passes, validate_shadow_refs};
use crate::shade::{Frag, MapShadows, shade};
use crate::{Limits, RenderError, filled, for_each_chunk_five, for_each_chunk_pair};

#[cfg(test)]
std::thread_local! {
    static DEPTH_TIE_KEY_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DEPTH_TIE_EXPANSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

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
/// adds alpha above 0 and is nearer in camera depth than the surface before it. Surface
/// comparisons use `f64` with a rounding bound and an exact expansion fallback. Normalized
/// depths are compared by cross-multiplying their total original-vertex weights, without the view
/// translation. Equal depths keep the earlier surface. All three planes name the same surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuxPlanes {
    /// Camera-space depth of the surface (the third row of [`Scene::view`]), ∞ where empty. For
    /// a transparent surface this differs from [`Target::depth`], which holds opaque surfaces only.
    pub depth: Vec<f32>,
    /// Unit normal of the surface in view space, `[0, 0, 0]` where empty: the vertex normal
    /// interpolated in `f64`, with exact expansion terms through the transform on cancellation
    /// (a vector of length 1e-20 or less is read as `[0, 0, −1]`), reversed on a back face,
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
    surface: Vec<Option<AuxSurface>>,
    normal: &'a mut [[f32; 3]],
    part: &'a mut [u32],
}

#[derive(Clone, Copy)]
pub(crate) struct AuxSurface {
    tri: u32,
    w: [[f32; 3]; 3],
    l: [f32; 3],
}

struct DepthEstimate {
    numerator: f64,
    total: f64,
    magnitude: f64,
    weight_magnitude: f64,
}

impl DepthEstimate {
    fn is_nearer_than(&self, other: &Self) -> Option<bool> {
        let difference = self.numerator * other.total - other.numerator * self.total;
        // Even the 27-term fallback has at most 38 rounding steps on either cross-product path.
        // With u = EPSILON / 2, gamma(38) < 20 * EPSILON. The computed absolute sums have at most
        // 38 steps too. The factor below bounds both paths, their subtraction and their absolute sums.
        let bound = (self.magnitude * other.weight_magnitude + other.magnitude * self.weight_magnitude) * (128.0 * f64::EPSILON);
        let positive_totals =
            self.total > self.weight_magnitude * (16.0 * f64::EPSILON) && other.total > other.weight_magnitude * (16.0 * f64::EPSILON);
        (positive_totals && difference.abs() > bound).then_some(difference < 0.0)
    }
}

struct DepthTieKey {
    terms: [(f64, f64); 27],
    weights: [f64; 9],
    estimate: DepthEstimate,
}

impl DepthTieKey {
    fn is_nearer_than(&self, other: &Self) -> bool {
        if let Some(nearer) = self.estimate.is_nearer_than(&other.estimate) {
            return nearer;
        }
        #[cfg(test)]
        DEPTH_TIE_EXPANSIONS.with(|calls| calls.set(calls.get() + 1));
        let numerator = crate::scene::product_expansion(self.terms);
        let other_numerator = crate::scene::product_expansion(other.terms);
        let total = crate::scene::product_expansion(self.weights.map(|w| (w, 1.0)));
        let other_total = crate::scene::product_expansion(other.weights.map(|w| (w, 1.0)));
        let left = numerator.terms().iter().flat_map(|&x| other_total.terms().iter().map(move |&y| (x, y)));
        let right = other_numerator.terms().iter().flat_map(|&x| total.terms().iter().map(move |&y| (-x, y)));
        let sign = crate::scene::product_expansion_sign(left.chain(right));
        let total_sign = total.terms().last().map_or(0.0, |x| x.signum());
        let other_total_sign = other_total.terms().last().map_or(0.0, |x| x.signum());
        sign * total_sign * other_total_sign < 0.0
    }
}

impl AuxRow<'_> {
    /// Make (camera depth `z`, normal `n` and `part`) the surface of pixel `i`.
    fn set(&mut self, i: usize, z: f32, surface: (&STri, [f32; 3]), n: [f32; 3], part: u32) {
        self.depth[i] = z;
        self.surface[i] = Some(AuxSurface { tri: surface.0.tri, w: surface.0.w, l: surface.1 });
        self.normal[i] = n;
        self.part[i] = part;
    }

    /// Make the surface of pixel `i` the given one when its normalized camera depth is nearer.
    /// A NaN depth always replaces it and is never replaced.
    fn offer(&mut self, i: usize, z: f32, surface: (&STri, [f32; 3]), band: &Band<'_>, n: impl FnOnce() -> [f32; 3], part: u32) {
        if !self.depth[i].is_nan()
            && (z.is_nan()
                || self.surface[i].map_or(z < self.depth[i], |current| {
                    let candidate = AuxSurface { tri: surface.0.tri, w: surface.0.w, l: surface.1 };
                    band.fragment_depth_estimate(&candidate).is_nearer_than(&band.fragment_depth_estimate(&current)).unwrap_or_else(|| {
                        band.fragment_depth_tie_key(candidate.tri, &candidate.w, candidate.l).is_nearer_than(&band.fragment_depth_tie_key(
                            current.tri,
                            &current.w,
                            current.l,
                        ))
                    })
                }))
        {
            self.set(i, z, surface, n(), part);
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

/// A [`Corner`] held in `f64`.
type WideCorner = ([f64; 4], [f64; 3]);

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
    clip_wide(poly, planes).iter().map(|(c, w)| (c.map(|v| v as f32), w.map(|v| v as f32))).collect()
}

/// [`clip_f64`] without narrowing the result to `f32`.
fn clip_wide(poly: &[Corner], planes: &[usize]) -> Vec<WideCorner> {
    let mut p: Vec<WideCorner> = poly.iter().map(|(c, w)| (c.map(f64::from), w.map(f64::from))).collect();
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
                out.push(crossing_f64(a, b, da, db));
            }
        }
        p = out;
    }
    p
}

/// Where the edge from `a` (plane distance `da`) to `b` (`db`) crosses the plane, interpolated in
/// `f64` from the corner nearer the plane, so both directions of an edge give the same corner.
/// When both corners are equally near, the interpolation starts from the corner that sorts first
/// by its coordinates and then its weights.
fn crossing_f64(a: ([f64; 4], [f64; 3]), b: ([f64; 4], [f64; 3]), da: f64, db: f64) -> ([f64; 4], [f64; 3]) {
    let a_first = if da.abs() == db.abs() {
        let order = a.0.iter().chain(&a.1).zip(b.0.iter().chain(&b.1)).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne());
        order.is_none_or(std::cmp::Ordering::is_lt)
    } else {
        da.abs() < db.abs()
    };
    let (p, q, t) = if a_first { (a, b, da / (da - db)) } else { (b, a, db / (db - da)) };
    let c: [f64; 4] = std::array::from_fn(|k| p.0[k] + (q.0[k] - p.0[k]) * t);
    let w: [f64; 3] = std::array::from_fn(|k| p.1[k] + (q.1[k] - p.1[k]) * t);
    (c, w)
}

/// Where the edge from `a` (plane distance `da`) to `b` (`db`) crosses the plane, in `f32` (see
/// [`f32_crossing`]).
fn f32_corner(a: Corner, b: Corner, da: f32, db: f32) -> Corner {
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
    (c, w)
}

/// Whether a finite clip corner's ndc depth lies further outside `0..=1` than [`ndc_z`] moves back.
fn off_plane(c: &[f32; 4]) -> bool {
    c.iter().all(|v| v.is_finite()) && !(-NDC_ROUNDING..=1.0 + NDC_ROUNDING).contains(&(f64::from(c[2]) / f64::from(c[3])))
}

/// Clip a polygon (clip coords + original weights) against `0 ≤ z ≤ w`.
fn clip_poly(poly: Vec<Corner>) -> Option<Vec<Corner>> {
    if poly.iter().all(|(c, _)| c[2] >= 0.0 && c[2] <= c[3]) {
        return Some(poly);
    }
    // Each corner carries whether it was clipped in f64.
    let mut p: Vec<(Corner, bool)> = poly.into_iter().map(|c| (c, false)).collect();
    for plane in 0..2 {
        if p.is_empty() {
            break;
        }
        let d = |c: &[f32; 4]| if plane == 0 { c[2] } else { c[3] - c[2] };
        let mut out = Vec::with_capacity(p.len() + 2);
        for i in 0..p.len() {
            let ((a, a_wide), (b, b_wide)) = (p[i], p[(i + 1) % p.len()]);
            let (da, db) = (d(&a.0), d(&b.0));
            if da >= 0.0 {
                out.push((a, a_wide));
            }
            if (da >= 0.0) != (db >= 0.0) {
                // A finite crossing whose depth lands further off the plane than `ndc_z` moves
                // back, in either direction of the edge, is clipped again in f64, and so is an
                // edge from a corner clipped in f64. The f64 crossing does not depend on the
                // direction, so the triangles on both sides of the edge get the same corner.
                let corner = f32_corner(a, b, da, db);
                if a_wide || b_wide || off_plane(&corner.0) || off_plane(&f32_corner(b, a, db, da).0) {
                    let wide = |x: &Corner| (x.0.map(f64::from), x.1.map(f64::from));
                    let (a, b) = (wide(&a), wide(&b));
                    let dist = |c: &[f64; 4]| plane_distance(c, plane);
                    let (c, w) = crossing_f64(a, b, dist(&a.0), dist(&b.0));
                    if c.iter().any(|v| *v != 0.0 && v.abs() < f64::from(f32::MIN_POSITIVE)) {
                        return None;
                    }
                    out.push(((c.map(|v| v as f32), w.map(|v| v as f32)), true));
                } else {
                    out.push((corner, false));
                }
            }
        }
        p = out;
    }
    Some(p.into_iter().map(|(c, _)| c).collect())
}

/// How far past 0 or 1 [`ndc_z`] moves an ndc depth back to the end of the range.
const NDC_ROUNDING: f64 = 4.0 * f32::EPSILON as f64;

/// The ndc depth of a corner clipped to `0 ≤ z ≤ w`, moved back to the end of the range when the
/// division by `w` rounds past it by a few ulps (a corner on the near plane can give 1 + 2^-23). A
/// depth further out is kept, and the depth test rejects it.
#[inline]
fn ndc_z(z: f32) -> f32 {
    const ROUNDING: f32 = NDC_ROUNDING as f32;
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
    let Some(poly) = clip_poly(tri.clone()) else {
        return project_wide(s, &clip_wide(&tri, &ALL_PLANES));
    };
    let poly = if finite(&poly) { clip_guard(poly) } else { clip_f64(&tri, &ALL_PLANES) };
    if poly.len() < 3 || !finite(&poly) {
        return None;
    }
    let scr: Vec<ScreenCorner> = poly
        .iter()
        .map(|(c, wt)| {
            let (p, z) = narrow_screen(c, w, h);
            (p, z, f64::from(1.0 / c[3]), *wt)
        })
        .collect();
    let ok = |s: &ScreenCorner| s.0.iter().all(|v| v.is_finite()) && s.1.is_finite() && s.2.is_finite();
    if scr.iter().all(ok) {
        return Some((scr, false));
    }
    // A tiny w overflows 1/w in f32: project in f64, with 1/w scaled by a common factor so the
    // largest is 1 (the interpolation weights use only their ratios). The scaled values stay in
    // f64, since a ratio below the f32 range would round to 0 and drop the corner's weight.
    let poly: Vec<WideCorner> = poly.iter().map(|(c, wt)| (c.map(f64::from), wt.map(f64::from))).collect();
    project_wide(s, &poly)
}

/// The screen corners of a clipped polygon projected in `f64`, or `None` when fewer than three
/// corners are left or one is not finite.
fn project_wide(s: &Scene, poly: &[WideCorner]) -> Option<(Vec<ScreenCorner>, bool)> {
    if poly.len() < 3 || !poly.iter().all(|(c, wt)| c.iter().chain(wt).all(|v| v.is_finite())) {
        return None;
    }
    let (w, h) = (s.width as f64, s.height as f64);
    let iw: Vec<f64> = poly.iter().map(|(c, _)| 1.0 / c[3]).collect();
    let top = iw.iter().fold(0.0f64, |a, &b| a.max(b));
    let scr: Vec<ScreenCorner> = poly
        .iter()
        .zip(&iw)
        .map(|((c, wt), &iw)| {
            // A corner that `project` could have projected from f32 clip coordinates is projected
            // the same way here, so a corner shared with a triangle projected there lands on the
            // same screen point and depth. The screen point depends on the corner alone, never on
            // the rest of the polygon, so neighboring triangles always meet.
            let narrow = c.map(|v| v as f32);
            let (p, z) = match narrow_screen(&narrow, w, h) {
                (p, z) if narrow.map(f64::from) == *c && p.iter().all(|v| v.is_finite()) && z.is_finite() => (p, z),
                _ => {
                    let (nx, ny) = (c[0] * iw, c[1] * iw);
                    ([(nx + 1.0) * 0.5 * w, (1.0 - ny) * 0.5 * h], ndc_z((c[2] * iw) as f32))
                }
            };
            (p, z, iw / top, wt.map(|v| v as f32))
        })
        .collect();
    let ok = |s: &ScreenCorner| s.0.iter().all(|v| v.is_finite()) && s.1.is_finite() && s.2.is_finite();
    scr.iter().all(ok).then_some((scr, true))
}

/// The screen position and ndc depth of a clip corner divided by its `w` in `f32`, as
/// [`project`] takes them; not finite when `1/w` overflows.
#[inline]
fn narrow_screen(c: &[f32; 4], w: f64, h: f64) -> ([f64; 2], f32) {
    let iw = 1.0 / c[3];
    let (nx, ny) = (c[0] * iw, c[1] * iw);
    ([(f64::from(nx) + 1.0) * 0.5 * w, (1.0 - f64::from(ny)) * 0.5 * h], ndc_z(c[2] * iw))
}

/// The screen triangles of a projected polygon, fanned from its first corner and clamped to the
/// viewport, appended to `out`. Returns [`RenderError::OutOfMemory`] when `out` cannot grow.
fn fan(
    s: &Scene,
    scr: &[ScreenCorner],
    wide: bool,
    tri: u32,
    out: &mut Vec<STri>,
    reserve: &mut impl FnMut(&mut Vec<STri>, usize) -> Result<(), RenderError>,
) -> Result<(), RenderError> {
    // Facing from the polygon's screen-space winding (y down: negative = front).
    let mut area = 0.0;
    for i in 0..scr.len() {
        let (first, a, b) = (scr[0].0, scr[i].0, scr[(i + 1) % scr.len()].0);
        area += (a[0] - first[0]) * (b[1] - first[1]) - (b[0] - first[0]) * (a[1] - first[1]);
    }
    if area == 0.0 || !area.is_finite() {
        return Ok(());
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
        reserve(out, 1)?;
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
    Ok(())
}

/// Set up the screen triangles of index range `range`, adding each one's coverage tests (its
/// bounding-box pixels, plus one) to `work`. Stops with [`RenderError::TooMuchWork`] as soon as
/// `work` passes `limit`, before more triangles are kept.
fn setup(s: &Scene, clip: &[[f32; 4]], range: std::ops::Range<usize>, work: &mut u64, limit: u64) -> Result<Vec<STri>, RenderError> {
    setup_with_reserve(s, clip, range, work, limit, reserve_screen_triangles)
}

fn reserve_screen_triangles(out: &mut Vec<STri>, additional: usize) -> Result<(), RenderError> {
    out.try_reserve(additional).map_err(|_| RenderError::OutOfMemory)
}

fn setup_with_reserve(
    s: &Scene,
    clip: &[[f32; 4]],
    range: std::ops::Range<usize>,
    work: &mut u64,
    limit: u64,
    mut reserve: impl FnMut(&mut Vec<STri>, usize) -> Result<(), RenderError>,
) -> Result<Vec<STri>, RenderError> {
    let mut out = vec![];
    for t in range.step_by(3) {
        let mat = s.vertices[s.indices[t] as usize].material as usize;
        if !s.materials.get(mat).is_some_and(|m| m.visible) {
            continue;
        }
        if let Some((scr, wide)) = project(s, clip, t) {
            let first = out.len();
            fan(s, &scr, wide, (t / 3) as u32, &mut out, &mut reserve)?;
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
    // Weights over the original vertices.
    let mut wv = [0.0f32; 3];
    for c in 0..3 {
        for k in 0..3 {
            wv[k] += l[c] * t.w[c][k];
        }
    }
    fragment(s, t.tri as usize, wv, t.front)
}

/// The fragment of triangle `tri` at the weights `wv` of its three vertices.
pub(crate) fn fragment(s: &Scene, tri: usize, wv: [f32; 3], front: bool) -> Frag {
    let v: [&Vertex; 3] = [0, 1, 2].map(|k| &s.vertices[s.indices[tri * 3 + k] as usize]);
    let mut f = Frag { pos: [0.0; 3], normal: [0.0; 3], uv: [0.0; 2], tangent: [0.0; 4], material: v[0].material, front };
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

/// The clip coordinates of every vertex a drawn triangle uses (zero for any other vertex), or the
/// first such vertex whose clip position is not finite. A triangle is drawn when its first
/// vertex's material is visible, as in [`setup`].
pub(crate) fn clip_positions(s: &Scene) -> Result<Vec<[f32; 4]>, RenderError> {
    let mut used = crate::filled(s.vertices.len(), false)?;
    for t in s.indices.as_chunks::<3>().0 {
        let visible = s.vertices.get(t[0] as usize).and_then(|v| s.materials.get(v.material as usize)).is_some_and(|m| m.visible);
        if !visible {
            continue;
        }
        for &i in t {
            if let Some(u) = used.get_mut(i as usize) {
                *u = true;
            }
        }
    }
    let mut out = vec![];
    for (i, v) in s.vertices.iter().enumerate() {
        let c = if used[i] { mat_mul(&s.clip, v.pos) } else { [0.0; 4] };
        if !c.iter().all(|x| x.is_finite()) {
            return Err(RenderError::BadClipPosition(i));
        }
        out.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
        out.push(c);
    }
    Ok(out)
}

/// The screen triangles of each band of `BAND` rows, by index into `ts`.
fn bin(ts: &[STri], bands: i32) -> Result<Vec<Vec<u32>>, RenderError> {
    let mut b: Vec<Vec<u32>> = filled(bands.max(0) as usize, vec![])?;
    for (i, t) in ts.iter().enumerate() {
        for band in (t.bbox[1] / BAND)..((t.bbox[3] + BAND - 1) / BAND).min(bands) {
            let list = &mut b[band as usize];
            list.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
            list.push(i as u32);
        }
    }
    Ok(b)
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
    /// The coverage tests [`Band::fallback`] has run in this render.
    #[cfg(test)]
    fallback_tests: &'a AtomicU64,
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

/// Camera-space depth of a world point, NaN when it overflows `f32` (infinity marks an empty pixel,
/// and [`try_render`] rejects NaN).
pub(crate) fn camera_depth(s: &Scene, p: [f32; 3]) -> f32 {
    let row = s.view[2];
    let z = row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
    if z.is_finite() {
        return z;
    }
    if !p.iter().all(|value| value.is_finite()) {
        return f32::NAN;
    }
    // An intermediate product may overflow even when the completed dot product fits.
    let [x, y, z, translation] = row.map(f64::from);
    let [px, py, pz] = p.map(f64::from);
    let wide = crate::scene::sum_of_products([(x, px), (y, py), (z, pz), (translation, 1.0)]) as f32;
    if wide.is_finite() { wide } else { f32::NAN }
}

impl Band<'_> {
    /// [`camera_depth`] in the band's scene.
    fn cam_z(&self, p: [f32; 3]) -> f32 {
        camera_depth(self.s, p)
    }

    /// The untranslated camera-depth dot product in `f64` for auxiliary surface comparisons.
    #[cfg(test)]
    fn depth_tie_key(&self, p: [f32; 3]) -> f64 {
        let row = self.s.view[2].map(f64::from);
        row[0] * f64::from(p[0]) + row[1] * f64::from(p[1]) + row[2] * f64::from(p[2])
    }

    /// Project the three original vertices, then apply the combined f64 weights.
    /// Keep absolute sums before combining either set of terms to bound cancellation.
    fn fragment_depth_estimate(&self, surface: &AuxSurface) -> DepthEstimate {
        let base = surface.tri as usize * 3;
        let row = self.s.view[2].map(f64::from);
        let mut estimate = DepthEstimate { numerator: 0.0, total: 0.0, magnitude: 0.0, weight_magnitude: 0.0 };
        for k in 0..3 {
            let p = self.s.vertices[self.s.indices[base + k] as usize].pos.map(f64::from);
            let z = [row[0] * p[0], row[1] * p[1], row[2] * p[2]];
            let clip = [0, 1, 2].map(|c| f64::from(surface.l[c]) * f64::from(surface.w[c][k]));
            let weight = clip.into_iter().sum::<f64>();
            let abs_weight = clip.into_iter().map(f64::abs).sum::<f64>();
            estimate.numerator += weight * z.into_iter().sum::<f64>();
            estimate.total += weight;
            estimate.magnitude += abs_weight * z.into_iter().map(f64::abs).sum::<f64>();
            estimate.weight_magnitude += abs_weight;
        }
        estimate
    }

    /// The auxiliary comparison numerator and total original-vertex weight, without the view translation.
    fn fragment_depth_tie_key(&self, tri: u32, w: &[[f32; 3]; 3], l: [f32; 3]) -> DepthTieKey {
        #[cfg(test)]
        DEPTH_TIE_KEY_CALLS.with(|calls| calls.set(calls.get() + 1));
        let base = tri as usize * 3;
        let positions = [0, 1, 2].map(|k| self.s.vertices[self.s.indices[base + k] as usize].pos);
        // Each pair of f32 factors has an exact f64 product.
        let weights: [f64; 9] = std::array::from_fn(|i| f64::from(l[i / 3]) * f64::from(w[i / 3][i % 3]));
        let terms: [(f64, f64); 27] = std::array::from_fn(|i| {
            let axis = i / 9;
            (f64::from(self.s.view[2][axis]) * f64::from(positions[i % 3][axis]), weights[i % 9])
        });
        let (numerator, magnitude) = terms.iter().fold((0.0, 0.0), |(sum, magnitude), &(x, y)| {
            let product = x * y;
            (sum + product, magnitude + product.abs())
        });
        let total = weights.iter().sum();
        let weight_magnitude = weights.iter().map(|w| w.abs()).sum();
        DepthTieKey { terms, weights, estimate: DepthEstimate { numerator, total, magnitude, weight_magnitude } }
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
        // Keep each clipped-corner contribution through interpolation. Summing
        // these weights before multiplying by a normal can discard a contribution
        // that becomes visible when large normal components cancel.
        let normals = [0, 1, 2].map(|k| s.vertices[s.indices[base + k] as usize].normal.map(f64::from));
        let weights: [f64; 9] = std::array::from_fn(|k| f64::from(l[k / 3]) * f64::from(t.w[k / 3][k % 3]));
        let interpolation: [[(f64, f64); 9]; 3] = std::array::from_fn(|axis| std::array::from_fn(|k| (normals[k % 3][axis], weights[k])));
        let expansion = interpolation.map(crate::scene::product_expansion);
        let sum = expansion.map(|e| e.sum());
        let mut expansion = if unit(sum, 1e-20).is_some() {
            expansion
        } else {
            [0.0, 0.0, -1.0].map(|x| {
                let mut fallback = [(0.0, 0.0); 9];
                fallback[0] = (x, 1.0);
                crate::scene::product_expansion(fallback)
            })
        };
        if !t.front {
            expansion = expansion.map(|e| e.negated());
        }
        let n = expansion.map(|e| e.sum());
        let magnitude = expansion.map(|e| e.terms().iter().fold(0.0, |sum, x| sum + x.abs()));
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
            let (dot, magnitude) = t.iter().enumerate().fold((0.0f64, 0.0f64), |(dot, total), (k, &(x, y))| {
                let product = x * y;
                (dot + product, total + x.abs() * magnitude[k / 2])
            });
            (dot, magnitude * (16.0 * f64::EPSILON))
        });
        let big = fast.iter().fold(0.0f64, |m, &(dot, _)| m.max(dot.abs()));
        let r: [f64; 3] = std::array::from_fn(|i| {
            let (dot, bound) = fast[i];
            let dot = if bound <= big * NORMAL_ERROR {
                dot
            } else {
                let exact: [(f64, f64); 108] = std::array::from_fn(|k| {
                    let (cofactor, _) = terms[i][k / 18];
                    let component = expansion[k / 36].terms().get(k % 18).copied().unwrap_or(0.0);
                    (cofactor, component)
                });
                crate::scene::sum_of_products(exact)
            };
            self.view_sign * dot
        });
        unit(r, 0.0).map_or([f32::NAN; 3], |r| r.map(|x| x as f32))
    }

    /// The part ID of screen triangle `t`.
    fn part(&self, t: &STri) -> u32 {
        self.s.part_ids.get(t.tri as usize).copied().unwrap_or(NO_PART)
    }

    /// The nearest opaque triangle covering each pixel of the band.
    fn visibility(&self, opaque: Pass) -> Result<Visibility, RenderError> {
        let (w, y0, rows) = (self.w, self.y0, self.rows);
        let mut vis: Visibility = filled(rows * w, (u32::MAX, EMPTY, [0.0; 3]))?;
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
        Ok(vis)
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
        aux: &mut Option<AuxRow<'_>>,
    ) -> Result<(), RenderError> {
        let s = self.s;
        let mut discarded = filled(self.rows * self.w, false)?;
        for i in 0..self.rows * self.w {
            let (ti, _, l) = vis[i];
            if ti == u32::MAX {
                continue;
            }
            let t = &opaque.tris[ti as usize];
            let f = frag(s, t, l);
            match shade(s, &f, &MapShadows(s)) {
                Some(c) => {
                    crow[i] = c;
                    drow[i] = self.cam_z(f.pos);
                    if let Some(a) = aux
                        && c[3] > 0.0
                    {
                        a.set(i, drow[i], (t, l), self.view_normal(t, l), self.part(t));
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
                        a.set(i, f.camera_depth, (t, l), self.view_normal(t, l), self.part(t));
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
    /// Each coverage test counts toward [`Limits::max_work`] next to the
    /// work `setup` charged. A triangle's candidate pixels are gathered in batches of 256, and each
    /// batch is charged before its tests run, so a band stops with [`RenderError::TooMuchWork`]
    /// without testing a batch that passes the limit. A band also stops after any triangle once the
    /// total of all bands is over the limit. The error reports `needed` as `limit + 1`, so it does
    /// not depend on the order the bands run in.
    fn fallback(&self, opaque: Pass, vis: &Visibility, discarded: &[bool], aux: bool) -> Result<Fallback, RenderError> {
        let (s, w, y0, rows) = (self.s, self.w, self.y0, self.rows);
        let over = || RenderError::TooMuchWork { needed: self.limit.saturating_add(1), limit: self.limit };
        let mut best: Vec<Option<FallbackFragment>> = filled(rows * w, None)?;
        let mut surface = if aux { Some(filled(rows * w, (u32::MAX, [0.0; 3]))?) } else { None };
        let mut batch = [(0usize, 0i32, 0i32); 256];
        for &tj in opaque.bins {
            let t2 = &opaque.tris[tj as usize];
            let mut test = |entries: &[(usize, i32, i32)]| -> Result<(), RenderError> {
                let tests = entries.len() as u64;
                if self.spent.fetch_add(tests, Ordering::Relaxed).saturating_add(tests) > self.limit {
                    return Err(over());
                }
                #[cfg(test)]
                self.fallback_tests.fetch_add(tests, Ordering::Relaxed);
                for &(i, x, y) in entries {
                    if let Some((z, l2)) = cover(t2, x as f64 + 0.5, y as f64 + 0.5)
                        && nearer(z, best[i].map_or(EMPTY, |b| b.ndc_z))
                    {
                        let f2 = frag(s, t2, l2);
                        if let Some(c) = shade(s, &f2, &MapShadows(s)) {
                            best[i] = Some(FallbackFragment { ndc_z: z, color: c, camera_depth: self.cam_z(f2.pos) });
                            if let Some(surface) = &mut surface {
                                surface[i] = (tj, l2);
                            }
                        }
                    }
                }
                Ok(())
            };
            let mut len = 0;
            for y in t2.bbox[1].max(y0)..t2.bbox[3].min(y0 + rows as i32) {
                let r = (y - y0) as usize * w;
                for x in t2.bbox[0]..t2.bbox[2] {
                    let i = r + x as usize;
                    if !discarded[i] || vis[i].0 == tj {
                        continue;
                    }
                    batch[len] = (i, x, y);
                    len += 1;
                    if len == batch.len() {
                        test(&batch)?;
                        len = 0;
                    }
                }
            }
            if len != 0 {
                test(&batch[..len])?;
            }
            if self.spent.load(Ordering::Relaxed) > self.limit {
                return Err(over());
            }
        }
        Ok(Fallback { fragments: best, aux: surface })
    }

    /// Transparent fragments in order, blended over the opaque result where they are nearer.
    /// When `aux` is given, a fragment with alpha above 0 is offered as the pixel's auxiliary
    /// surface.
    fn blend_transparent(&self, trans: Pass, vis: &Visibility, crow: &mut [[f32; 4]], aux: &mut Option<AuxRow<'_>>) {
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
                        let Some(c) = shade(s, &f, &MapShadows(s)) else { continue };
                        let d = crow[i];
                        let k = 1.0 - c[3];
                        crow[i] = [c[0] + d[0] * k, c[1] + d[1] * k, c[2] + d[2] * k, c[3] + d[3] * k];
                        if let Some(a) = aux
                            && c[3] > 0.0
                        {
                            a.offer(i, self.cam_z(f.pos), (t, l), self, || self.view_normal(t, l), self.part(t));
                        }
                    }
                }
            }
        }
    }
}

/// Rasterize and shade set-up screen triangles into a target of `pixels` pixels, with the
/// auxiliary planes when `aux` is true (empty planes otherwise). `budget` is the work already
/// charged and [`Limits::max_work`].
fn raster(
    s: &Scene,
    opaque: &[STri],
    trans: &[STri],
    pixels: usize,
    aux: bool,
    budget: (u64, u64),
    #[cfg(test)] fallback_tests: &AtomicU64,
) -> Result<(Target, AuxPlanes), RenderError> {
    let (work, limit) = budget;
    let (w, h) = (s.width as usize, s.height as usize);
    let bands = (h as i32 + BAND - 1) / BAND;
    let ob = bin(opaque, bands)?;
    let tb = bin(trans, bands)?;
    let mut color = filled(pixels, [0.0f32; 4])?;
    let mut depth = filled(pixels, f32::INFINITY)?;
    let spent = AtomicU64::new(work);
    let band_rows = w * BAND as usize;
    let view_sign = crate::scene::det_sign3(&s.view).unwrap_or(1.0);
    let render = |band: usize, crow: &mut [[f32; 4]], drow: &mut [f32], mut arow: Option<AuxRow>| -> Result<(), RenderError> {
        let b = Band {
            s,
            y0: band as i32 * BAND,
            rows: crow.len() / w,
            w,
            spent: &spent,
            limit,
            view_sign,
            #[cfg(test)]
            fallback_tests,
        };
        let (op, tp) = (Pass { tris: opaque, bins: &ob[band] }, Pass { tris: trans, bins: &tb[band] });
        let mut vis = b.visibility(op)?;
        b.shade_opaque(op, &mut vis, crow, drow, &mut arow)?;
        b.blend_transparent(tp, &vis, crow, &mut arow);
        Ok(())
    };
    let mut planes = if aux {
        AuxPlanes { depth: filled(pixels, f32::INFINITY)?, normal: filled(pixels, [0.0; 3])?, part_id: filled(pixels, NO_PART)? }
    } else {
        AuxPlanes::default()
    };
    if aux {
        let slices = (&mut color[..], &mut depth[..], &mut planes.depth[..], &mut planes.normal[..], &mut planes.part_id[..]);
        for_each_chunk_five(slices, band_rows, |band, (crow, drow, depth, normal, part)| {
            let surface = filled(depth.len(), None)?;
            render(band, crow, drow, Some(AuxRow { depth, surface, normal, part }))
        })?;
    } else {
        for_each_chunk_pair(&mut color, &mut depth, band_rows, |band, crow, drow| render(band, crow, drow, None))?;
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
pub(crate) fn bad_pixel(t: &Target) -> Option<usize> {
    t.color.iter().zip(&t.depth).position(|(c, d)| !c.iter().all(|v| v.is_finite()) || d.is_nan())
}

/// Rasterize and shade the scene at its raster size.
///
/// The scene is checked first (see [`Limits`]); an empty scene gives a transparent target with
/// infinite depth. A triangle whose clipped polygon has zero area draws nothing.
/// Screen-triangle reservation failures return [`RenderError::OutOfMemory`].
pub fn try_render(s: &Scene, limits: &Limits) -> Result<Target, RenderError> {
    render(
        s,
        limits,
        #[cfg(test)]
        &AtomicU64::new(0),
    )
}

/// [`try_render`], adding the coverage tests of the search under discarded pixels to
/// `fallback_tests` in test builds.
fn render(s: &Scene, limits: &Limits, #[cfg(test)] fallback_tests: &AtomicU64) -> Result<Target, RenderError> {
    let (pixels, opaque, trans, work) = prepare(s, limits, false)?;
    let (t, _) = raster(
        s,
        &opaque,
        &trans,
        pixels,
        false,
        (work, limits.max_work),
        #[cfg(test)]
        fallback_tests,
    )?;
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
/// `size_of::<Option<AuxSurface>>()` bytes per pixel for depth comparisons (currently 56) and,
/// during fallback shading, 16 bytes per pixel for triangle indices and weights. The byte check
/// reserves all 72 band bytes per raster pixel, for a total of 136 bytes per raster pixel that
/// must fit `isize::MAX` bytes.
pub fn try_render_with_aux(s: &Scene, limits: &Limits) -> Result<AuxTarget, RenderError> {
    let (pixels, opaque, trans, work) = prepare(s, limits, true)?;
    let (target, aux) = raster(
        s,
        &opaque,
        &trans,
        pixels,
        true,
        (work, limits.max_work),
        #[cfg(test)]
        &AtomicU64::new(0),
    )?;
    let bad_aux = || aux.depth.iter().zip(&aux.normal).position(|(d, n)| d.is_nan() || !n.iter().all(|v| v.is_finite()));
    match bad_pixel(&target).or_else(bad_aux) {
        Some(i) => Err(RenderError::BadPixel(i)),
        None => Ok(AuxTarget { target, aux }),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        AuxRow, Band, FallbackFragment, Pass, STri, cover, crossing_f64, f32_crossing, fan, project, render, reserve_screen_triangles, setup,
        setup_with_reserve, try_render,
    };
    use crate::scene::{Material, Scene, Vertex};
    use crate::{Limits, RenderError};

    /// The coverage-test counter of the bands these tests build by hand.
    static FALLBACK_TESTS: AtomicU64 = AtomicU64::new(0);

    fn point_triangle(tri: u32) -> STri {
        STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri,
            front: true,
            bbox: [0; 4],
        }
    }

    #[test]
    fn auxiliary_surface_order_survives_reversed_rounded_depths() {
        let near = 1.0f32;
        let far = f32::from_bits(near.to_bits() + 1);
        let vertices = [near, far].into_iter().flat_map(|z| [Vertex { pos: [0.0, 0.0, z], ..Vertex::default() }; 3]);
        let mut scene = Scene { vertices: vertices.collect(), indices: (0..6).collect(), ..Scene::default() };
        scene.view[2] = [0.0, 0.0, 1.0, 0.0];
        let spent = AtomicU64::new(0);
        let band = Band { s: &scene, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let triangles = [0, 1].map(point_triangle);
        let weights = [[0.5 + 2f32.powi(-24), 0.25 + 2f32.powi(-25), 0.25], [0.5 - 2f32.powi(-25), 0.25 - 2f32.powi(-26), 0.25]];
        let depths = [0, 1].map(|i| band.cam_z(super::frag(&scene, &triangles[i], weights[i]).pos));
        assert!(depths[0] > depths[1], "interpolated rounding reverses the surfaces: {depths:?}");
        for order in [[0, 1], [1, 0]] {
            let mut depth = [f32::INFINITY];
            let mut normal = [[0.0; 3]];
            let mut part = [super::NO_PART];
            let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
            for i in order {
                row.offer(0, depths[i], (&triangles[i], weights[i]), &band, || [i as f32, 0.0, 1.0 - i as f32], i as u32);
            }
            assert_eq!(part[0], 0, "the exact nearer surface owns the auxiliary outputs");
            assert_eq!(depth[0], depths[0]);
            assert_eq!(normal[0], [0.0, 0.0, 1.0]);
        }
    }

    #[test]
    fn clipped_normal_keeps_weights_lost_by_f32_accumulation() {
        let mut scene = Scene {
            vertices: [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|normal| Vertex { normal, ..Vertex::default() }).to_vec(),
            indices: vec![0, 1, 2],
            ..Scene::default()
        };
        scene.view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let spent = AtomicU64::new(0);
        let band = Band { s: &scene, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let triangle = STri { w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.5, 0.0, 0.5]], ..point_triangle(0) };
        let normal = band.view_normal(&triangle, [0.5, 0.5, 2f32.powi(-26)]);
        let expected = std::f32::consts::FRAC_1_SQRT_2;
        assert!((normal[0] - expected).abs() < 1e-6 && (normal[1] - expected).abs() < 1e-6, "{normal:?}");
    }

    #[test]
    fn auxiliary_exact_depth_keys_are_computed_only_for_uncertain_estimates() {
        let vertices = [3.0, 2.0, 1.0].into_iter().flat_map(|z| [Vertex { pos: [0.0, 0.0, z], ..Vertex::default() }; 3]);
        let mut s = Scene { vertices: vertices.collect(), indices: (0..9).collect(), ..Scene::default() };
        s.view[2] = [0.0, 0.0, 1.0, 0.0];
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let triangles = [0, 1, 2].map(point_triangle);
        let surface = |i: usize| (&triangles[i], [1.0, 0.0, 0.0]);
        let mut depth = [f32::INFINITY];
        let mut normal = [[0.0; 3]];
        let mut part = [super::NO_PART];
        let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
        let n = [0.0, 0.0, 1.0];
        super::DEPTH_TIE_KEY_CALLS.with(|calls| calls.set(0));
        super::DEPTH_TIE_EXPANSIONS.with(|calls| calls.set(0));
        row.offer(0, 3.0, surface(0), &b, || n, 10);
        row.offer(0, 2.0, surface(1), &b, || n, 20);
        row.offer(0, 3.0, surface(0), &b, || panic!("farther surface replaced the nearer one"), 10);
        assert_eq!(row.part[0], 20);
        row.set(0, 3.0, surface(0), n, 10);
        row.offer(0, 2.0, surface(1), &b, || n, 20);
        assert_eq!(row.part[0], 20);
        row.offer(0, 2.0, surface(2), &b, || n, 30);
        assert_eq!(row.part[0], 30);
        row.offer(0, 2.0, surface(1), &b, || panic!("the previous surface was compared after replacement"), 20);
        assert_eq!(row.part[0], 30);
        super::DEPTH_TIE_KEY_CALLS.with(|calls| assert_eq!(calls.get(), 0, "separated estimates computed exact keys"));
        super::DEPTH_TIE_EXPANSIONS.with(|calls| assert_eq!(calls.get(), 0, "separated estimates computed exact expansions"));
        row.offer(0, 2.0, surface(2), &b, || panic!("equal depth replaced the surface"), 40);
        super::DEPTH_TIE_KEY_CALLS.with(|calls| assert_eq!(calls.get(), 2, "a tie must compare both exact keys"));
        super::DEPTH_TIE_EXPANSIONS.with(|calls| assert_eq!(calls.get(), 1, "equal estimates must use exact expansions"));
    }

    #[test]
    fn a_camera_depth_stays_finite_when_translation_cancels_an_overflowing_product() {
        let mut scene = Scene {
            width: 4,
            height: 4,
            vertices: [[2e38, -0.75, -0.75], [2e38, 0.75, -0.75], [2e38, 0.0, 0.75]].map(|pos| Vertex { pos, ..Vertex::default() }).to_vec(),
            materials: vec![Material { unlit: true, double_sided: true, ..Material::default() }],
            indices: vec![0, 1, 2],
            opaque_count: 3,
            part_ids: vec![7],
            ..Scene::default()
        };
        scene.clip = [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 0.5], [0.0, 0.0, 0.0, 1.0]];
        scene.view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [2.0, 0.0, 1.0, -2e38], [0.0, 0.0, 0.0, 1.0]];
        let limits = Limits::default();
        let color = try_render(&scene, &limits).expect("the final camera depth is representable in an ordinary render");
        let auxiliary = super::try_render_with_aux(&scene, &limits).expect("the final camera depth is representable in an auxiliary render");
        assert_eq!(auxiliary.target.color, color.color);
        let mut surfaces = 0;
        for depth in auxiliary.aux.depth {
            if depth != f32::INFINITY {
                assert!((depth / 2e38 - 1.0).abs() < 0.0001, "camera depth was {depth}");
                surfaces += 1;
            }
        }
        assert!(surfaces > 0, "the triangle covers pixels");

        scene.view[2][3] = 0.0;
        assert!(matches!(try_render(&scene, &limits), Err(RenderError::BadPixel(_))));
        assert!(matches!(super::try_render_with_aux(&scene, &limits), Err(RenderError::BadPixel(_))));
    }

    #[test]
    fn unused_vertices_with_overflowing_clip_positions_do_not_fail_rendering() {
        let mut scene = Scene {
            width: 4,
            height: 4,
            vertices: [[-0.5, -0.5, 0.5], [0.5, -0.5, 0.5], [0.0, 0.5, 0.5], [f32::MAX, 0.0, 0.5]]
                .map(|pos| Vertex { pos, ..Vertex::default() })
                .to_vec(),
            materials: vec![Material { unlit: true, double_sided: true, ..Material::default() }],
            indices: vec![0, 1, 2],
            opaque_count: 3,
            ..Scene::default()
        };
        scene.clip[0][0] = 2.0;
        let target = super::try_render(&scene, &crate::Limits::default()).unwrap();
        scene.vertices.pop();
        assert_eq!(super::try_render(&scene, &crate::Limits::default()).unwrap(), target);
        scene.vertices.push(Vertex { pos: [f32::MAX, 0.0, 0.5], ..Vertex::default() });
        scene.indices[2] = 3;
        assert_eq!(super::try_render(&scene, &crate::Limits::default()), Err(RenderError::BadClipPosition(3)));
        scene.indices.clear();
        scene.opaque_count = 0;
        assert!(super::try_render(&scene, &crate::Limits::default()).is_ok());
    }

    #[test]
    fn screen_triangle_reservation_failure_is_returned() {
        let scene = Scene {
            width: 1,
            height: 1,
            vertices: vec![Vertex::default(); 3],
            materials: vec![Material { double_sided: true, ..Material::default() }],
            indices: vec![0, 1, 2],
            opaque_count: 3,
            ..Scene::default()
        };
        let clip = [[-1.0, -1.0, 0.5, 1.0], [1.0, -1.0, 0.5, 1.0], [0.0, 1.0, 0.5, 1.0]];
        let mut work = 0;
        let failed = setup_with_reserve(&scene, &clip, 0..3, &mut work, u64::MAX, |out, _| reserve_screen_triangles(out, usize::MAX));
        assert_eq!(failed.err(), Some(RenderError::OutOfMemory));
        assert_eq!(work, 0);
        let normal = setup(&scene, &clip, 0..3, &mut work, u64::MAX);
        assert!(normal.is_ok_and(|triangles| !triangles.is_empty()));
        assert!(work > 0);
        // A triangle wholly right of the viewport is rejected before any reservation.
        let right = [[2.0, -1.0, 0.5, 1.0], [3.0, -1.0, 0.5, 1.0], [2.5, 1.0, 0.5, 1.0]];
        let mut work = 0;
        let skipped = setup_with_reserve(&scene, &right, 0..3, &mut work, u64::MAX, |out, _| reserve_screen_triangles(out, usize::MAX));
        assert!(skipped.is_ok_and(|triangles| triangles.is_empty()));
    }

    #[test]
    fn the_search_under_discarded_pixels_runs_no_batch_past_the_work_limit() {
        // One band of 32 × 16 pixels covered by a far quad and, nearer, a masked quad whose every
        // fragment is discarded. Setup charges 4 × (512 + 1); the search tests each pixel three
        // times (once for each far triangle and once for the near triangle that does not hold it).
        let (w, h) = (32u32, 16u32);
        let mut s = Scene { width: w, height: h, ssaa: 1, linear_io: true, ortho: true, cam_fwd: [0.0, 0.0, 1.0], ..Scene::default() };
        s.clip = [[2.0 / w as f32, 0.0, 0.0, -1.0], [0.0, -2.0 / h as f32, 0.0, 1.0], [0.0, 0.0, -0.001, 1.0], [0.0, 0.0, 0.0, 1.0]];
        s.view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        s.materials = vec![
            Material { unlit: true, double_sided: true, ..Material::default() },
            Material { base: [1.0, 1.0, 1.0, 0.0], alpha_mode: 1, unlit: true, double_sided: true, ..Material::default() },
        ];
        for (m, z) in [(0, 100.0), (1, 50.0)] {
            let b = s.vertices.len() as u32;
            for (x, y) in [(0.0, 0.0), (w as f32, 0.0), (w as f32, h as f32), (0.0, h as f32)] {
                s.vertices.push(Vertex { pos: [x, y, z], normal: [0.0, 0.0, -1.0], uv: [0.0; 2], tangent: [1.0, 0.0, 0.0, 1.0], material: m });
            }
            s.indices.extend([b, b + 2, b + 1, b, b + 3, b + 2]);
        }
        s.opaque_count = 12;
        let full = 4 * (32 * 16 + 1) + 3 * 32 * 16;
        let limit = |max_work| Limits { max_work, ..Limits::default() };
        assert!(try_render(&s, &limit(full)).is_ok());
        let fallback_tests = AtomicU64::new(0);
        assert!(matches!(render(&s, &limit(full - 1), &fallback_tests), Err(RenderError::TooMuchWork { .. })));
        let ran = fallback_tests.load(Ordering::Relaxed);
        assert!(ran < 3 * 32 * 16, "{ran}");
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
            fan(&s, &scr, wide, 0, &mut tris, &mut reserve_screen_triangles).unwrap();
            assert_eq!(tris.len(), 1);
            let (_, weights) = cover(&tris[0], 1.5, 0.5).unwrap();
            assert_eq!(weights, [0.0, 0.75, 0.25]);
        }
    }

    #[test]
    fn a_shared_edge_projects_to_the_same_screen_points_on_both_paths() {
        // Both triangles share the edge from `v` to `p`. The second has a corner whose 1/w
        // overflows f32, so it is projected in f64; the first is projected from f32 clip
        // coordinates. 1/3 is not exact in f32, so a corner divided by w = 3 shows a difference.
        let s = Scene { width: 1000, height: 1000, indices: vec![0, 1, 2], ..Scene::default() };
        let v = [1.0, 1.0, 1.5, 3.0];
        let p = [-0.7, 0.2, 0.5, 1.0];
        let narrow = [v, p, [0.4, -0.6, 0.5, 1.0]];
        let tiny = 1e-40f32;
        let wide = [v, p, [0.1 * tiny, -0.9 * tiny, 0.5 * tiny, tiny]];
        let (a, a_wide) = project(&s, &narrow, 0).unwrap();
        let (b, b_wide) = project(&s, &wide, 0).unwrap();
        assert!(!a_wide && b_wide);
        for k in 0..2 {
            assert_eq!(a[k].0, b[k].0, "corner {k}");
            assert_eq!(a[k].1, b[k].1, "corner {k} depth");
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
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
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
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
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
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let n = b.view_normal(&t, [0.25, 0.5, 0.25]);
        assert!(n.iter().all(|x| x.is_finite()));
        assert!(n[0] > 0.0);
        assert_eq!(n[0], n[1]);
        assert_eq!(n[2], 0.0);
        assert!((n[0] * n[0] + n[1] * n[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_view_transform_preserves_interpolation_residuals_through_cancellation() {
        let e = 2f32.powi(-40);
        let view = [[1.0, 1.0, 0.0, 0.0], [1.0, 1.0, e, 0.0], [0.0, e, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let vertices = [[1.0, 1.0, 0.0], [0.0, 2f32.powi(-58), 0.0], [0.0; 3]].map(|normal| Vertex { normal, ..Vertex::default() });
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
        let view_sign = crate::scene::det_sign3(&s.view).unwrap();
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign, fallback_tests: &FALLBACK_TESTS };
        let n = b.view_normal(&t, [0.5, 0.25, 0.25]);
        let expected = [std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2, 0.0];
        assert!(n.iter().zip(expected).all(|(x, y)| (x - y).abs() < 1e-5), "{n:?}");
        let back = b.view_normal(&STri { front: false, ..t }, [0.5, 0.25, 0.25]);
        assert_eq!(back, n.map(|x| -x));
    }

    #[test]
    fn a_non_auxiliary_fallback_keeps_only_the_baseline_fragment_buffer() {
        type BaselineFragment = (f32, [f32; 4], f32);
        assert_eq!(std::mem::size_of::<FallbackFragment>(), std::mem::size_of::<BaselineFragment>());
        assert_eq!(std::mem::size_of::<Option<FallbackFragment>>(), std::mem::size_of::<Option<BaselineFragment>>());
        let s = Scene::default();
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 2, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let pass = Pass { tris: &[], bins: &[] };
        let vis = vec![(u32::MAX, super::EMPTY, [0.0; 3]); 2];
        let baseline = b.fallback(pass, &vis, &[true; 2], false).unwrap();
        assert_eq!(baseline.fragments.len(), 2);
        assert!(baseline.aux.is_none());
        let auxiliary = b.fallback(pass, &vis, &[true; 2], true).unwrap();
        assert_eq!(auxiliary.aux.unwrap().len(), 2);
    }

    #[test]
    fn auxiliary_depth_ties_preserve_coordinates_until_after_interpolation() {
        let large = 2f32.powi(60);
        let vertices = [1.0, 2.0].into_iter().flat_map(|z| [large, -large, 0.0].map(|x| Vertex { pos: [x, 0.0, z], ..Vertex::default() }));
        let mut s = Scene { vertices: vertices.collect(), indices: vec![0, 1, 2, 3, 4, 5], ..Scene::default() };
        s.view[2] = [1.0, 0.0, 1.0, 0.0];
        let near = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let far = STri { tri: 1, ..near };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let l = [0.5, 0.5, 0.0];
        assert!(b.fragment_depth_tie_key(near.tri, &near.w, l).is_nearer_than(&b.fragment_depth_tie_key(far.tri, &far.w, l)));
        for order in [[near, far], [far, near]] {
            let mut depth = [f32::INFINITY];
            let mut normal = [[0.0; 3]];
            let mut part = [super::NO_PART];
            let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
            super::DEPTH_TIE_EXPANSIONS.with(|calls| calls.set(0));
            for t in &order {
                row.offer(0, b.cam_z(super::frag(&s, t, l).pos), (t, l), &b, || [0.0, 0.0, 1.0], t.tri);
            }
            assert_eq!(row.part[0], near.tri, "cancellation must preserve the nearer surface in either draw order");
            super::DEPTH_TIE_EXPANSIONS.with(|calls| assert_eq!(calls.get(), 1, "cancellation must reach the exact comparison"));
        }
    }

    #[test]
    fn auxiliary_depth_ties_normalize_original_vertex_weights() {
        let near_depth = 5.0f32;
        let far_depth = f32::from_bits(near_depth.to_bits() + 1);
        let vertices = [near_depth, far_depth].into_iter().flat_map(|z| [Vertex { pos: [0.0, 0.0, z], ..Vertex::default() }; 3]);
        let mut s = Scene { vertices: vertices.collect(), indices: vec![0, 1, 2, 3, 4, 5], ..Scene::default() };
        s.view[2] = [0.0, 0.0, 1.0, 0.0];
        let near = STri {
            p: [[0.0; 2]; 3],
            z: [0.0; 3],
            inv_w: [1.0; 3],
            wide: false,
            w: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tri: 0,
            front: true,
            bbox: [0; 4],
        };
        let far = STri { tri: 1, ..near };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let near_l = [0.5 + 2f32.powi(-24), 0.25 + 2f32.powi(-25), 0.25];
        let far_l = [0.5 - 2f32.powi(-25), 0.25 - 2f32.powi(-26), 0.25];
        let unnormalized = |z, l: [f32; 3]| crate::scene::sum_of_products(l.map(|w| (f64::from(z), f64::from(w))));
        assert!(unnormalized(near_depth, near_l) > unnormalized(far_depth, far_l));
        assert!(b.fragment_depth_tie_key(near.tri, &near.w, near_l).is_nearer_than(&b.fragment_depth_tie_key(far.tri, &far.w, far_l)));

        let near = STri { w: [near_l; 3], ..near };
        let far = STri { w: [far_l; 3], ..far };
        let l = [0.5, 0.25, 0.25];
        assert!(b.fragment_depth_tie_key(near.tri, &near.w, l).is_nearer_than(&b.fragment_depth_tie_key(far.tri, &far.w, l)));
    }

    #[test]
    fn equal_normalized_auxiliary_depths_keep_the_earlier_surface() {
        let view = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let s =
            Scene { vertices: vec![Vertex { pos: [0.0, 0.0, 0.1], ..Vertex::default() }; 6], indices: (0..6).collect(), view, ..Scene::default() };
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        let triangles = [0, 1].map(point_triangle);
        let weights = [[0.47058824, 0.5, 0.029411765], [0.7352941, 0.25, 0.014705882]];
        let rounded =
            |l: [f32; 3]| crate::scene::sum_of_products(l.map(|w| (f64::from(0.1f32), f64::from(w)))) / l.into_iter().map(f64::from).sum::<f64>();
        assert_ne!(rounded(weights[0]), rounded(weights[1]), "the fixture must distinguish rounded normalized depths");
        for [first, second] in [weights, [weights[1], weights[0]]] {
            let mut depth = [f32::INFINITY];
            let mut normal = [[0.0; 3]];
            let mut part = [super::NO_PART];
            let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
            let n = [0.0, 0.0, 1.0];
            row.offer(0, 0.1, (&triangles[0], first), &b, || n, 10);
            row.offer(0, 0.1, (&triangles[1], second), &b, || n, 20);
            assert_eq!(row.part[0], 10, "equal normalized depths replaced the earlier surface at {first:?}, {second:?}");
        }
    }

    #[test]
    fn auxiliary_depth_ties_keep_the_nearer_surface_in_f64() {
        let (far, near) = ([2f32.powi(-25), 0.0, 1.0], [0.0, 0.0, 1.0]);
        let vertices = [far, near].into_iter().flat_map(|pos| [Vertex { pos, ..Vertex::default() }; 3]).collect();
        let mut s = Scene { vertices, indices: (0..6).collect(), ..Scene::default() };
        s.view[2] = [1.0, 0.0, 1.0, 0.0];
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        assert_eq!(b.cam_z(far), b.cam_z(near));
        assert!(b.depth_tie_key(near) < b.depth_tie_key(far));
        let mut depth = [f32::INFINITY];
        let mut normal = [[0.0; 3]];
        let mut part = [super::NO_PART];
        let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
        let (far_triangle, near_triangle) = (point_triangle(0), point_triangle(1));
        let (far_surface, near_surface) = ((&far_triangle, [1.0, 0.0, 0.0]), (&near_triangle, [1.0, 0.0, 0.0]));
        let n = [1.0, 0.0, 0.0];
        row.offer(0, b.cam_z(far), far_surface, &b, || n, 10);
        row.offer(0, b.cam_z(near), near_surface, &b, || n, 20);
        assert_eq!(row.part[0], 20);
        row.offer(0, b.cam_z(far), far_surface, &b, || panic!("farther surface replaced the nearer one"), 10);
        assert_eq!(row.part[0], 20);
        row.set(0, b.cam_z(far), far_surface, n, 30);
        row.offer(0, b.cam_z(near), near_surface, &b, || n, 20);
        assert_eq!(row.part[0], 20);
        row.offer(0, f32::NAN, far_surface, &b, || n, 40);
        row.offer(0, b.cam_z(near), near_surface, &b, || panic!("NaN surface was replaced"), 20);
        assert_eq!(row.part[0], 40);
        assert!(row.depth[0].is_nan());
    }

    #[test]
    fn auxiliary_depth_ties_ignore_large_camera_translations() {
        let (near, far) = ([0.0, 0.0, 0.25], [0.0, 0.0, 0.5]);
        let vertices = [far, near].into_iter().flat_map(|pos| [Vertex { pos, ..Vertex::default() }; 3]).collect();
        let mut s = Scene { vertices, indices: (0..6).collect(), ..Scene::default() };
        s.view[2] = [0.0, 0.0, 1.0, 2f32.powi(60)];
        let spent = AtomicU64::new(0);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign: 1.0, fallback_tests: &FALLBACK_TESTS };
        assert_eq!(b.cam_z(near), b.cam_z(far));
        let mut depth = [f32::INFINITY];
        let mut normal = [[0.0; 3]];
        let mut part = [super::NO_PART];
        let mut row = AuxRow { depth: &mut depth, surface: vec![None], normal: &mut normal, part: &mut part };
        let (far_triangle, near_triangle) = (point_triangle(0), point_triangle(1));
        let (far_surface, near_surface) = ((&far_triangle, [1.0, 0.0, 0.0]), (&near_triangle, [1.0, 0.0, 0.0]));
        let n = [1.0, 0.0, 0.0];
        row.set(0, b.cam_z(far), far_surface, n, 10);
        row.offer(0, b.cam_z(near), near_surface, &b, || n, 20);
        assert_eq!(row.part[0], 20);
        assert_eq!(row.depth[0], b.cam_z(near));
        row.offer(0, b.cam_z(far), far_surface, &b, || panic!("farther surface replaced the nearer one"), 10);
        assert_eq!(row.part[0], 20);
        row.offer(0, b.cam_z(near), near_surface, &b, || panic!("equal depth replaced the surface"), 30);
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
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign, fallback_tests: &FALLBACK_TESTS };
        assert_eq!(b.view_normal(&t, [1.0 / 3.0; 3]), [1.0, 0.0, 0.0]);
        // A normal whose normalized components round by different amounts still turns exactly.
        let view = [[1.0, 3.0, 0.0, 0.0], [1.0, 3.0, e, 0.0], [0.0, e, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let v = Vertex { normal: [1.0, 3.0, 0.0], ..Vertex::default() };
        let s = Scene { vertices: vec![v; 3], indices: vec![0, 1, 2], view, ..Scene::default() };
        let view_sign = crate::scene::det_sign3(&s.view).unwrap_or(f64::NAN);
        let b = Band { s: &s, y0: 0, rows: 1, w: 1, spent: &spent, limit: u64::MAX, view_sign, fallback_tests: &FALLBACK_TESTS };
        assert_eq!(b.view_normal(&t, [1.0 / 3.0; 3]), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn both_directions_of_an_edge_cross_at_the_same_corner_when_the_distances_tie() {
        let a = ([3.0, 0.1, 0.5, 1.0], [1.0, 0.0, 0.0]);
        let b = ([2f64.powi(54), 0.7, 0.5, 1.0], [0.0, 0.3, 0.7]);
        let ab = crossing_f64(a, b, 1.0, -1.0);
        let ba = crossing_f64(b, a, -1.0, 1.0);
        assert_eq!(ab.0.map(f64::to_bits), ba.0.map(f64::to_bits));
        assert_eq!(ab.1.map(f64::to_bits), ba.1.map(f64::to_bits));
    }
}

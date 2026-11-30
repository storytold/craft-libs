//! The triangle rasterizer.
//!
//! Triangles are clipped against the depth range (`0 ≤ z ≤ w`) and a guard band in x and y,
//! set up in screen space and scanned per band of rows (in parallel with the `parallel`
//! feature) with edge functions (pixel centers, top-left fill rule) and perspective-correct
//! barycentrics. Opaque triangles resolve visibility first (reversed depth: larger ndc z is
//! nearer) and each pixel is shaded once; transparent triangles (already sorted back to front)
//! are then shaded per fragment and blended over, depth-tested against the opaque surfaces.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::scene::{Scene, Vertex, validate, validate_passes, validate_shadow_refs};
use crate::shade::{Frag, shade};
use crate::{Limits, RenderError, filled, for_each_chunk_pair};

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
fn fan(s: &Scene, scr: &[ScreenCorner], wide: bool, tri: u32, out: &mut Vec<STri>) -> Result<(), RenderError> {
    // Facing from the polygon's screen-space winding (y down: negative = front).
    let mut area = 0.0;
    for i in 0..scr.len() {
        let (a, b) = (scr[i].0, scr[(i + 1) % scr.len()].0);
        area += a[0] * b[1] - b[0] * a[1];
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
        out.try_reserve(1).map_err(|_| RenderError::OutOfMemory)?;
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
            // A fan of n corners holds at most n - 2 triangles.
            reserve(&mut out, scr.len().saturating_sub(2))?;
            fan(s, &scr, wide, (t / 3) as u32, &mut out)?;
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

/// The clip coordinates of every vertex a triangle uses (zero for a vertex no triangle uses), or
/// the first used vertex whose clip position is not finite.
fn clip_positions(s: &Scene) -> Result<Vec<[f32; 4]>, RenderError> {
    let mut used = crate::filled(s.vertices.len(), false)?;
    for &i in &s.indices {
        if let Some(u) = used.get_mut(i as usize) {
            *u = true;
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

#[derive(Clone, Copy)]
struct FallbackFragment {
    ndc_z: f32,
    color: [f32; 4],
    camera_depth: f32,
}

/// The visibility depth of a pixel with no opaque surface: below the far plane's 0, so a
/// fragment on the far plane is drawn.
const EMPTY: f32 = -1.0;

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
    fn shade_opaque(&self, opaque: Pass, vis: &mut Visibility, crow: &mut [[f32; 4]], drow: &mut [f32]) -> Result<(), RenderError> {
        let s = self.s;
        let mut discarded = filled(self.rows * self.w, false)?;
        for i in 0..self.rows * self.w {
            let (ti, _, l) = vis[i];
            if ti == u32::MAX {
                continue;
            }
            let f = frag(s, &opaque.tris[ti as usize], l);
            match shade(s, &f) {
                Some(c) => {
                    crow[i] = c;
                    drow[i] = self.cam_z(f.pos);
                }
                None => discarded[i] = true,
            }
        }
        if !discarded.contains(&true) {
            return Ok(());
        }
        for (i, best) in self.fallback(opaque, vis, &discarded)?.into_iter().enumerate() {
            if !discarded[i] {
                continue;
            }
            match best {
                Some(f) => {
                    crow[i] = f.color;
                    drow[i] = f.camera_depth;
                    vis[i].1 = f.ndc_z;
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
    /// first triangle's is kept. Each coverage test counts toward [`Limits::max_work`] next to the
    /// work `setup` charged. A triangle's candidate pixels are gathered in batches of 256, and each
    /// batch is charged before its tests run, so a band stops with [`RenderError::TooMuchWork`]
    /// without testing a batch that passes the limit. A band also stops after any triangle once the
    /// total of all bands is over the limit. The error reports `needed` as `limit + 1`, so it does
    /// not depend on the order the bands run in.
    fn fallback(&self, opaque: Pass, vis: &Visibility, discarded: &[bool]) -> Result<Vec<Option<FallbackFragment>>, RenderError> {
        let (s, w, y0, rows) = (self.s, self.w, self.y0, self.rows);
        let over = || RenderError::TooMuchWork { needed: self.limit.saturating_add(1), limit: self.limit };
        let mut best: Vec<Option<FallbackFragment>> = filled(rows * w, None)?;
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
                        if let Some(c) = shade(s, &f2) {
                            best[i] = Some(FallbackFragment { ndc_z: z, color: c, camera_depth: self.cam_z(f2.pos) });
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
        Ok(best)
    }

    /// Transparent fragments in order, blended over the opaque result where they are nearer.
    fn blend_transparent(&self, trans: Pass, vis: &Visibility, crow: &mut [[f32; 4]]) {
        let (s, w, y0, rows) = (self.s, self.w, self.y0, self.rows);
        for &ti in trans.bins {
            let t = &trans.tris[ti as usize];
            for y in t.bbox[1].max(y0)..t.bbox[3].min(y0 + rows as i32) {
                let r = (y - y0) as usize * w;
                for x in t.bbox[0]..t.bbox[2] {
                    let i = r + x as usize;
                    if let Some((z, l)) = cover(t, x as f64 + 0.5, y as f64 + 0.5)
                        && nearer(z, vis[i].1)
                        && let Some(c) = shade(s, &frag(s, t, l))
                    {
                        let d = crow[i];
                        let k = 1.0 - c[3];
                        crow[i] = [c[0] + d[0] * k, c[1] + d[1] * k, c[2] + d[2] * k, c[3] + d[3] * k];
                    }
                }
            }
        }
    }
}

/// Rasterize and shade set-up screen triangles into a target of `pixels` pixels.
fn raster(
    s: &Scene,
    opaque: &[STri],
    trans: &[STri],
    pixels: usize,
    work: u64,
    limit: u64,
    #[cfg(test)] fallback_tests: &AtomicU64,
) -> Result<Target, RenderError> {
    let (w, h) = (s.width as usize, s.height as usize);
    let bands = (h as i32 + BAND - 1) / BAND;
    let ob = bin(opaque, bands)?;
    let tb = bin(trans, bands)?;
    let mut color = filled(pixels, [0.0f32; 4])?;
    let mut depth = filled(pixels, f32::INFINITY)?;
    let spent = AtomicU64::new(work);
    for_each_chunk_pair(&mut color, &mut depth, w * BAND as usize, |band, crow, drow| {
        let b = Band {
            s,
            y0: band as i32 * BAND,
            rows: crow.len() / w,
            w,
            spent: &spent,
            limit,
            #[cfg(test)]
            fallback_tests,
        };
        let (op, tp) = (Pass { tris: opaque, bins: &ob[band] }, Pass { tris: trans, bins: &tb[band] });
        let mut vis = b.visibility(op)?;
        b.shade_opaque(op, &mut vis, crow, drow)?;
        b.blend_transparent(tp, &vis, crow);
        Ok(())
    })?;
    Ok(Target { width: s.width, height: s.height, color, depth })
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
    let pixels = validate(s, limits)?;
    validate_passes(s)?;
    validate_shadow_refs(s)?;
    let clip = clip_positions(s)?;
    let mut work = 0;
    let opaque = setup(s, &clip, 0..s.opaque_count as usize, &mut work, limits.max_work)?;
    let trans = setup(s, &clip, s.opaque_count as usize..s.indices.len(), &mut work, limits.max_work)?;
    let t = raster(
        s,
        &opaque,
        &trans,
        pixels,
        work,
        limits.max_work,
        #[cfg(test)]
        fallback_tests,
    )?;
    // Finite inputs near the top of the f32 range can still overflow in shading.
    if let Some(i) = t.color.iter().zip(&t.depth).position(|(c, d)| !c.iter().all(|v| v.is_finite()) || d.is_nan()) {
        return Err(RenderError::BadPixel(i));
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{cover, crossing_f64, f32_crossing, fan, project, render, reserve_screen_triangles, setup, setup_with_reserve, try_render};
    use crate::scene::{Material, Scene, Vertex};
    use crate::{Limits, RenderError};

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
            fan(&s, &scr, wide, 0, &mut tris).unwrap();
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
    fn both_directions_of_an_edge_cross_at_the_same_corner_when_the_distances_tie() {
        let a = ([3.0, 0.1, 0.5, 1.0], [1.0, 0.0, 0.0]);
        let b = ([2f64.powi(54), 0.7, 0.5, 1.0], [0.0, 0.3, 0.7]);
        let ab = crossing_f64(a, b, 1.0, -1.0);
        let ba = crossing_f64(b, a, -1.0, 1.0);
        assert_eq!(ab.0.map(f64::to_bits), ba.0.map(f64::to_bits));
        assert_eq!(ab.1.map(f64::to_bits), ba.1.map(f64::to_bits));
    }
}

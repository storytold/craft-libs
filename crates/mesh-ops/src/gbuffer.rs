//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
};

use glam::{DVec2, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::{GeomError, Mesh, Result};

/// Texel not covered by any triangle.
pub const NO_TRI: u32 = u32::MAX;

const BAND: u32 = 32;

/// Largest width or height of a G-buffer, in texels.
pub const MAX_SIDE: u32 = 16_384;

/// Largest texel count of a G-buffer (8,192 × 8,192). Each texel takes 12 bytes, so a full
/// buffer takes 768 MiB and its largest vector (`bary`) 512 MiB, which fits a 32-bit address
/// space.
pub const MAX_TEXELS: usize = 1 << 26;

/// Largest number of (triangle, band of 32 rows) pairs a G-buffer bins before rasterizing: a
/// triangle counts once for every band it touches. The bins take 4 bytes per entry, 512 MiB at
/// most.
pub const MAX_BAND_ENTRIES: usize = 1 << 27;

#[derive(Clone, Debug, PartialEq)]
pub struct UvGBuffer {
    pub width: u32,
    pub height: u32,
    /// Triangle under each texel center, [`NO_TRI`] when uncovered.
    pub tri: Vec<u32>,
    /// Barycentric weights of the triangle's second and third vertices.
    pub bary: Vec<[f32; 2]>,
    /// Covered texels where two or more triangles cover the same area around the texel center
    /// (overlapping UVs). Triangles that meet at the center only along an edge or at a corner do
    /// not count, and each texel counts once.
    pub overlaps: u32,
}

/// Interpolated surface attributes at a texel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub pos: Vec3,
    /// Interpolated shading normal (normalized).
    pub nrm: Vec3,
    /// Flat triangle normal (for ray offsets).
    pub geo_nrm: Vec3,
    pub tangent: Vec4,
    pub uv: Vec2,
    pub tri: u32,
}

/// Checks a requested G-buffer size against [`MAX_SIDE`] and [`MAX_TEXELS`] and returns its
/// texel count.
fn checked_texels(width: u32, height: u32) -> Result<usize> {
    for (name, side) in [("width", width), ("height", height)] {
        if side == 0 || side > MAX_SIDE {
            return Err(GeomError::Invalid(format!("G-buffer {name} {side} is outside 1..={MAX_SIDE}")));
        }
    }
    // Both sides are at most MAX_SIDE, so the product fits in usize on 32-bit targets too.
    let n = width as usize * height as usize;
    if n > MAX_TEXELS {
        return Err(GeomError::Invalid(format!("G-buffer {width}×{height} has more than {MAX_TEXELS} texels")));
    }
    Ok(n)
}

/// A vector of `n` copies of `value`, or an error when the memory cannot be reserved.
fn filled<T: Clone>(n: usize, value: T) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| GeomError::Invalid(format!("G-buffer of {n} texels: {e}")))?;
    v.resize(n, value);
    Ok(v)
}

/// Where the triangles that wrote a texel hold its center.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Contact {
    /// Some triangle holds the center inside it.
    Interior,
    /// The triangles that wrote the texel hold its center only within the inside test's
    /// tolerance, outside them in `f64`.
    Outside,
    /// Every triangle holds the center on its boundary; their wedges are in the band's map.
    Boundary,
    /// The texel already counts as an overlap.
    Counted,
}

/// The wedges of the triangles that hold a texel center on their boundary. The first two are
/// stored inline; `rest` holds any others, and allocates only then.
struct Wedges {
    first: Wedge,
    second: Option<Wedge>,
    rest: RestWedges,
    /// The bits of the start and sweep of slivers that `rest` holds only through a narrower
    /// sliver on the same ray, so that a copy of one still counts as an overlap. Empty until the
    /// first such sliver, then one set.
    absorbed: Vec<HashSet<(u64, u64)>>,
}

/// A wedge's key: first the bits of its start angle in `0..TAU`, which is non-negative, so the
/// keys sort as the angles do. The bits of the original start angle and
/// whether the sweep is wider than [`WEDGE_TOLERANCE`] follow. One key holds the narrowest of
/// the slivers (sweeps within the tolerance) that start on one ray: a wedge that holds a wider
/// one of them inside it also holds the narrowest, and no sliver shares more than the tolerance
/// with another wedge. Wider wedges on one ray share more than the tolerance, so a key holds at
/// most one.
type WedgeKey = (u64, u64, bool);

/// Wedges after the first two, sorted by [`WedgeKey`]: a vector while there are at most
/// [`FEW_WEDGES`], a B-tree once there are more.
enum RestWedges {
    Few(Vec<(WedgeKey, Wedge)>),
    Many(BTreeMap<WedgeKey, Wedge>),
}

/// The most held wedges one [`Wedges::try_insert`] compares with the new wedge.
const MAX_WEDGE_SCAN: u32 = 64;

/// The most wedges [`RestWedges::Few`] holds.
const FEW_WEDGES: usize = 16;

#[cfg(test)]
thread_local! {
    /// Stored wedges the scans in [`Wedges::try_insert`] have compared, for tests that bound the work.
    static WEDGE_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl Wedges {
    /// Adds `wedge` and returns true when it overlaps none of the wedges already held; returns
    /// false, leaving them unchanged, when it overlaps one.
    ///
    /// The forward scan covers starts within `wedge`, with an allowance of WEDGE_TOLERANCE. The
    /// backward scan stops at the first wedge wider than three tolerances that ends more than a
    /// tolerance before `wedge` starts: an earlier wedge that reached into `wedge` would hold that
    /// one inside it or share its whole sweep, so the two would already overlap. A narrower
    /// wedge that ends before `wedge` limits the scan to starts within a tolerance of its own,
    /// since an earlier wedge reaching past it would hold it inside. The scan also stops after a
    /// half turn, the widest sweep a wedge has. A wedge equal to one already held
    /// overlaps it. Inserting a
    /// fan of N wedges costs O(N log N).
    ///
    /// Returns an error when the memory for a sliver that a narrower one stands for cannot be
    /// reserved.
    fn try_insert(&mut self, wedge: Wedge) -> Result<bool> {
        if wedges_overlap(self.first, wedge) || self.second.is_some_and(|w| wedges_overlap(w, wedge)) {
            return Ok(false);
        }
        let Some(_) = self.second else {
            self.second = Some(wedge);
            return Ok(true);
        };
        if wedge.1 <= 0.0 {
            // A wedge without a sweep overlaps no other wedge, and none overlaps it.
            return Ok(true);
        }
        let start = wedge.0.rem_euclid(std::f64::consts::TAU);
        let key = (start.to_bits(), wedge.0.to_bits(), wedge.1 > WEDGE_TOLERANCE);
        let low = (start.to_bits(), 0, false);
        let (held, clear) = match &self.rest {
            RestWedges::Few(v) => {
                let at = v.partition_point(|(k, _)| *k < low);
                let (after, before) = (&v[at..], &v[..at]);
                let held = v.binary_search_by(|(k, _)| k.cmp(&key)).ok().map(|i| v[i].1);
                let forward = after.iter().chain(before).map(|(_, w)| *w);
                let backward = before.iter().rev().chain(after.iter().rev()).map(|(_, w)| *w);
                (held, held == Some(wedge) || scan_clear(wedge, start, forward, backward))
            }
            RestWedges::Many(m) => {
                let held = m.get(&key).copied();
                let forward = m.range(low..).chain(m.range(..low)).map(|(_, w)| *w);
                let backward = m.range(..low).rev().chain(m.range(low..).rev()).map(|(_, w)| *w);
                (held, held == Some(wedge) || scan_clear(wedge, start, forward, backward))
            }
        };
        if held == Some(wedge) {
            // An equal wedge overlaps exactly the wedges this one would.
            return Ok(!wedges_overlap(wedge, wedge));
        }
        if !clear {
            return Ok(false);
        }
        if let Some(other) = held {
            let reserve_error = |e: std::collections::TryReserveError| GeomError::Invalid(format!("G-buffer wedges: {e}"));
            if self.absorbed.is_empty() {
                self.absorbed.try_reserve_exact(1).map_err(reserve_error)?;
                self.absorbed.push(HashSet::new());
            }
            let Some(absorbed) = self.absorbed.first_mut() else { return Ok(false) };
            let absorb = other.1 <= wedge.1;
            let sliver = if absorb { wedge } else { other };
            let entry = (sliver.0.to_bits(), sliver.1.to_bits());
            if absorb && absorbed.contains(&entry) {
                // A narrower sliver on the same ray stands for this one in the scans; a copy of
                // this one overlaps it.
                return Ok(false);
            }
            absorbed.try_reserve(1).map_err(reserve_error)?;
            absorbed.insert(entry);
            if absorb {
                return Ok(true);
            }
        }
        match &mut self.rest {
            RestWedges::Few(v) => match v.binary_search_by(|(k, _)| k.cmp(&key)) {
                Ok(i) => v[i].1 = wedge,
                Err(at) if v.len() < FEW_WEDGES => v.insert(at, (key, wedge)),
                Err(_) => {
                    let mut m: BTreeMap<WedgeKey, Wedge> = v.drain(..).collect();
                    m.insert(key, wedge);
                    self.rest = RestWedges::Many(m);
                }
            },
            RestWedges::Many(m) => {
                m.insert(key, wedge);
            }
        }
        Ok(true)
    }

    /// [`Wedges::try_insert`] for tests, which reserve little memory.
    #[cfg(test)]
    fn insert(&mut self, wedge: Wedge) -> bool {
        self.try_insert(wedge).unwrap()
    }
}

/// Returns whether `wedge`, starting at `start` in `0..TAU`, overlaps none of the held wedges.
/// `forward` lists them from the first that starts at or after `start`, `backward` from the
/// last that starts before it, each around the whole turn. See [`Wedges::try_insert`] for where the
/// scans stop.
/// After [`MAX_WEDGE_SCAN`] comparisons the scan stops and returns false, so the texel counts as
/// an overlap: only slivers crowded within a tolerance of one another reach that many.
fn scan_clear(wedge: Wedge, start: f64, forward: impl Iterator<Item = Wedge>, backward: impl Iterator<Item = Wedge>) -> bool {
    let tau = std::f64::consts::TAU;
    let mut budget = MAX_WEDGE_SCAN;
    let mut visit = |w: Wedge| {
        #[cfg(test)]
        WEDGE_VISITS.with(|c| c.set(c.get() + 1));
        budget -= 1;
        budget == 0 || wedges_overlap(w, wedge)
    };
    for w in forward {
        if (w.0 - start).rem_euclid(tau) > wedge.1 + WEDGE_TOLERANCE {
            break;
        }
        if visit(w) {
            return false;
        }
    }
    let mut limit = std::f64::consts::PI + WEDGE_TOLERANCE;
    for w in backward {
        let before = (start - w.0).rem_euclid(tau);
        if before > limit {
            break;
        }
        if visit(w) {
            return false;
        }
        if w.1 > 0.0 && before > w.1 + WEDGE_TOLERANCE {
            if w.1 > 3.0 * WEDGE_TOLERANCE {
                break;
            }
            limit = limit.min(before + WEDGE_TOLERANCE);
        }
    }
    true
}

/// Returns the exact sign of `(b - a).perp_dot(p - a)`, or NaN for non-finite input.
/// Products must neither overflow nor underflow `f64`.
pub(crate) fn orientation(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let fast = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let magnitude = ((b.x - a.x) * (p.y - a.y)).abs() + ((b.y - a.y) * (p.x - a.x)).abs();
    if fast.is_nan() || !magnitude.is_finite() {
        return f64::NAN;
    }
    if fast.abs() > 1e-15 * magnitude {
        return fast.signum();
    }
    exact_sign(&[(b.x, p.y), (-b.x, a.y), (-a.x, p.y), (-b.y, p.x), (b.y, a.x), (a.y, p.x)], 0.0)
}

/// Returns the exact sign of `constant` plus up to six products.
/// Products must neither overflow nor underflow `f64`.
pub(crate) fn exact_sign(products: &[(f64, f64)], constant: f64) -> f64 {
    let mut expansion = [0.0f64; 13];
    let mut len = 0;
    let terms = products.iter().take(6).flat_map(|&(x, y)| {
        let product = x * y;
        [x.mul_add(y, -product), product]
    });
    for term in terms.chain([constant]) {
        let mut q = term;
        let mut kept = 0;
        for k in 0..len {
            let e = expansion[k];
            let sum = q + e;
            let virtual_e = sum - q;
            let h = (q - (sum - virtual_e)) + (e - virtual_e);
            if h != 0.0 {
                expansion[kept] = h;
                kept += 1;
            }
            q = sum;
        }
        if q != 0.0 && kept < expansion.len() {
            expansion[kept] = q;
            kept += 1;
        }
        len = kept;
    }
    expansion[..len].last().map_or(0.0, |top| top.signum())
}

/// The angular wedge (start angle, counterclockwise sweep, radians) a triangle covers around a
/// texel center on its boundary: a half-plane on an edge, the corner's angle on a corner.
type Wedge = (f64, f64);

fn angle(v: DVec2) -> f64 {
    v.y.atan2(v.x)
}

/// The wedge around a texel center on edge `e0`–`e1` on the side of corner `c`.
fn edge_wedge(e0: DVec2, e1: DVec2, c: DVec2) -> Wedge {
    let start = if orientation(e0, e1, c) > 0.0 { angle(e1 - e0) } else { angle(e0 - e1) };
    (start, std::f64::consts::PI)
}

/// The wedge of the triangle's corner at `v` between its edges toward `q` and `r`.
fn corner_wedge(v: DVec2, q: DVec2, r: DVec2) -> Wedge {
    // The shorter sweep is the corner. When both sweeps round to the same value (pi), the
    // corner's orientation picks the covered side, as in `edge_wedge`, so swapping `q` and `r`
    // gives the same wedge.
    let (a, b) = (angle(q - v), angle(r - v));
    let (from_a, from_b) = ((b - a).rem_euclid(std::f64::consts::TAU), (a - b).rem_euclid(std::f64::consts::TAU));
    let pick_a = if from_a == from_b { orientation(v, q, r) >= 0.0 } else { from_a < from_b };
    if pick_a { (a, from_a) } else { (b, from_b) }
}

/// Returns whether wedges are equal with a sweep, share more than the tolerance, or one lies
/// strictly inside the other. Equal wedges of any positive sweep come from coincident corners
/// or edges. The test runs in both argument orders, so rounding in the angle difference cannot
/// make the answer depend on the order.
fn wedges_overlap(a: Wedge, b: Wedge) -> bool {
    (a == b && a.1 > 0.0) || wedges_overlap_from(a, b) || wedges_overlap_from(b, a)
}

/// [`wedges_overlap`] with the angle difference taken from the first wedge's start.
fn wedges_overlap_from((a1, s1): Wedge, (a2, s2): Wedge) -> bool {
    let d = (a2 - a1).rem_euclid(std::f64::consts::TAU);
    let overlaps = |lo: f64| {
        let hi = lo + s2;
        let shared = (hi.min(s1) - lo.max(0.0)).max(0.0);
        let second_inside = s2 > 0.0 && lo > WEDGE_TOLERANCE && s1 - hi > WEDGE_TOLERANCE;
        let first_inside = s1 > 0.0 && -lo > WEDGE_TOLERANCE && hi - s1 > WEDGE_TOLERANCE;
        shared > WEDGE_TOLERANCE || second_inside || first_inside
    };
    overlaps(d) || overlaps(d - std::f64::consts::TAU)
}

/// The tolerance for shared angles and distances from boundary rays, in radians.
const WEDGE_TOLERANCE: f64 = 1e-7;

/// Returns material `material`'s triangle ranges in listing order, clamped to the mesh's
/// triangle count. Each triangle occurs only at its last listing; distinct triangles retain
/// their listing order. Returns an error if the output vector cannot be reserved.
fn last_listings(mesh: &Mesh, material: usize) -> Result<Vec<Range<usize>>> {
    let triangle_count = mesh.indices.len() / 3;
    let mut covered: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for s in mesh.submeshes.iter().rev().filter(|s| s.material == material) {
        let r = ((s.start / 3) as usize).min(triangle_count)..((s.start.saturating_add(s.count) / 3) as usize).min(triangle_count);
        if r.is_empty() {
            continue;
        }
        let first_piece = out.len();
        let mut lo = r.start;
        let (mut merged_start, mut merged_end) = (r.start, r.end);
        if let Some((&start, &end)) = covered.range(..r.start).next_back().filter(|&(_, &end)| end >= r.start) {
            merged_start = start;
            merged_end = merged_end.max(end);
            lo = lo.max(end);
            covered.remove(&start);
        }
        while let Some((&start, &end)) = covered.range(r.start..=r.end).next() {
            if start > lo {
                out.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer triangle ranges: {e}")))?;
                out.push(lo..start);
            }
            lo = lo.max(end);
            merged_end = merged_end.max(end);
            covered.remove(&start);
        }
        if lo < r.end {
            out.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer triangle ranges: {e}")))?;
            out.push(lo..r.end);
        }
        if let Some(pieces) = out.get_mut(first_piece..) {
            pieces.reverse();
        }
        covered.insert(merged_start, merged_end);
    }
    out.reverse();
    Ok(out)
}

fn edge(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

impl UvGBuffer {
    /// Rasterize the triangles of material `material` at `width × height`.
    ///
    /// Returns an error when `width` or `height` is 0 or above [`MAX_SIDE`], when
    /// `width × height` is above [`MAX_TEXELS`], when the triangles touch more than
    /// [`MAX_BAND_ENTRIES`] bands of 32 rows in all, or when the memory cannot be reserved.
    pub fn new(mesh: &Mesh, material: usize, width: u32, height: u32) -> Result<UvGBuffer> {
        let n = checked_texels(width, height)?;
        let (w, h) = (width, height);
        let size = Vec2::new(w as f32, h as f32);
        let size_f64 = DVec2::new(f64::from(w), f64::from(h));
        let bands = h.div_ceil(BAND) as usize;
        let span = |t: usize| -> Option<(usize, usize)> {
            let [a, b, c] = mesh.tri(t)?;
            let (ua, ub, uc) = (mesh.uvs.get(a)?, mesh.uvs.get(b)?, mesh.uvs.get(c)?);
            let y0 = (ua.y.min(ub.y).min(uc.y) * size.y).floor().max(0.0) as i64;
            let y1 = (ua.y.max(ub.y).max(uc.y) * size.y).ceil().min(size.y) as i64;
            if y1 <= y0 || !ua.is_finite() || !ub.is_finite() || !uc.is_finite() {
                return None;
            }
            Some(((y0 / BAND as i64) as usize, ((y1 - 1).max(0) / BAND as i64) as usize))
        };
        let listed = last_listings(mesh, material)?;
        let triangles = || listed.iter().flat_map(Clone::clone);
        // The triangles of each band, in listing order, as one list: band `i` holds
        // `bins[start[i]..start[i + 1]]`. A counting pass sizes the list before it is reserved.
        let mut start = vec![0usize; bands + 1];
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            for s in start.iter_mut().skip(b0 + 1).take(b1 + 1 - b0) {
                *s += 1;
            }
        }
        for i in 1..start.len() {
            start[i] = start[i].saturating_add(start[i - 1]);
        }
        let entries = start.last().copied().unwrap_or(0);
        if entries > MAX_BAND_ENTRIES {
            return Err(GeomError::Invalid(format!("G-buffer triangles touch {entries} bands in all, more than {MAX_BAND_ENTRIES}")));
        }
        let mut bins = filled(entries, 0u32)?;
        let mut next = start.clone();
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            for k in next.iter_mut().take(b1 + 1).skip(b0) {
                if let Some(slot) = bins.get_mut(*k) {
                    *slot = t as u32;
                }
                *k += 1;
            }
        }
        let mut tri = filled(n, NO_TRI)?;
        let mut bary = filled(n, [0.0f32; 2])?;
        let band_len = BAND as usize * w as usize;
        let overlaps: u32 = tri
            .par_chunks_mut(band_len)
            .zip(bary.par_chunks_mut(band_len))
            .enumerate()
            .map(|(bi, (tri, bary))| {
                let mut overlaps = 0u32;
                // Where the triangles that wrote each texel hold its center, within the inside
                // test's tolerance.
                let mut contact: Vec<Contact> = filled(tri.len(), Contact::Interior)?;
                let mut wedges: std::collections::HashMap<usize, Wedges> = std::collections::HashMap::new();
                let row0 = bi as u32 * BAND;
                let rows = (tri.len() as u32) / w;
                let band = match (start.get(bi), start.get(bi + 1)) {
                    (Some(&s), Some(&e)) => bins.get(s..e).unwrap_or(&[]),
                    _ => &[],
                };
                for &t in band {
                    let Some([a, b, c]) = mesh.tri(t as usize) else { continue };
                    let (Some(&ua), Some(&ub), Some(&uc)) = (mesh.uvs.get(a), mesh.uvs.get(b), mesh.uvs.get(c)) else { continue };
                    let (pa, pb, pc) = (ua * size, ub * size, uc * size);
                    let area = edge(pa, pb, pc);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    // Each f32 UV has at most 24 significant bits. Multiplication by an
                    // integer size up to MAX_SIDE needs at most 38 bits and is exact in f64.
                    let (pa_f64, pb_f64, pc_f64) = (ua.as_dvec2() * size_f64, ub.as_dvec2() * size_f64, uc.as_dvec2() * size_f64);
                    let sign = orientation(pa_f64, pb_f64, pc_f64);
                    if sign == 0.0 {
                        // Collinear in f64 although the f32 area passed the check above.
                        continue;
                    }
                    let eps = -1e-6 * area.abs();
                    let x0 = pa.x.min(pb.x).min(pc.x).floor().max(0.0) as u32;
                    let x1 = (pa.x.max(pb.x).max(pc.x).ceil().min(w as f32) as u32).min(w);
                    let y0 = (pa.y.min(pb.y).min(pc.y).floor().max(row0 as f32) as u32).max(row0);
                    let y1 = (pa.y.max(pb.y).max(pc.y).ceil() as u32).min(row0 + rows);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                            let (w0, w1, w2) = (edge(pb, pc, p) * area.signum(), edge(pc, pa, p) * area.signum(), edge(pa, pb, p) * area.signum());
                            if w0 < eps || w1 < eps || w2 < eps {
                                continue;
                            }
                            let i = (y - row0) as usize * w as usize + x as usize;
                            // A center on a triangle's boundary gets the wedge of directions the
                            // triangle covers around it. Triangles whose wedges at a center do not
                            // overlap (two sides of a shared edge, a fan around a shared corner)
                            // meet there without overlapping. Every other second write is an
                            // overlap, including stacked copies that touch only boundary centers
                            // and edges that merely cross. A texel counts once however many
                            // triangles write it. The inside test above takes centers within its
                            // tolerance. Exact orientation classifies a center strictly inside the
                            // triangle as an interior hit. A center outside it covers the texel only
                            // when no other triangle has, and never counts as an overlap.
                            // The half-integer center and scaled UVs are exact texel coordinates.
                            let p_f64 = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                            let exact = [orientation(pb_f64, pc_f64, p_f64), orientation(pc_f64, pa_f64, p_f64), orientation(pa_f64, pb_f64, p_f64)]
                                .map(|v| v * sign);
                            if exact.iter().any(|v| *v < 0.0) {
                                if let (Some(slot), Some(bw), Some(seen)) = (tri.get_mut(i), bary.get_mut(i), contact.get_mut(i))
                                    && *slot == NO_TRI
                                {
                                    *seen = Contact::Outside;
                                    *slot = t;
                                    let inv = 1.0 / area.abs();
                                    *bw = [w1 * inv, w2 * inv];
                                }
                                continue;
                            }
                            let hit = match exact.map(|v| v <= 0.0) {
                                [false, false, false] => None,
                                [true, false, false] => Some(edge_wedge(pb_f64, pc_f64, pa_f64)),
                                [false, true, false] => Some(edge_wedge(pc_f64, pa_f64, pb_f64)),
                                [false, false, true] => Some(edge_wedge(pa_f64, pb_f64, pc_f64)),
                                [true, true, false] => Some(corner_wedge(pc_f64, pa_f64, pb_f64)),
                                [true, false, true] => Some(corner_wedge(pb_f64, pc_f64, pa_f64)),
                                _ => Some(corner_wedge(pa_f64, pb_f64, pc_f64)),
                            };
                            if let (Some(slot), Some(bw), Some(seen)) = (tri.get_mut(i), bary.get_mut(i), contact.get_mut(i)) {
                                if *slot == NO_TRI || *seen == Contact::Outside {
                                    *seen = match hit {
                                        Some(wedge) => {
                                            wedges.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer wedges: {e}")))?;
                                            wedges.insert(
                                                i,
                                                Wedges { first: wedge, second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() },
                                            );
                                            Contact::Boundary
                                        }
                                        None => Contact::Interior,
                                    };
                                } else if *seen != Contact::Counted {
                                    let earlier = if *seen == Contact::Boundary { wedges.get_mut(&i) } else { None };
                                    let meets = match (earlier, hit) {
                                        (Some(earlier), Some(wedge)) => earlier.try_insert(wedge)?,
                                        _ => false,
                                    };
                                    if !meets {
                                        overlaps += 1;
                                        *seen = Contact::Counted;
                                        wedges.remove(&i);
                                    }
                                }
                                *slot = t;
                                let inv = 1.0 / area.abs();
                                *bw = [w1 * inv, w2 * inv];
                            }
                        }
                    }
                }
                Ok(overlaps)
            })
            .try_reduce(|| 0, |a, b| Ok(a + b))?;
        Ok(UvGBuffer { width: w, height: h, tri, bary, overlaps })
    }

    pub fn covered(&self, i: usize) -> bool {
        self.tri.get(i).is_some_and(|t| *t != NO_TRI)
    }

    pub fn coverage_mask(&self) -> Vec<bool> {
        self.tri.iter().map(|t| *t != NO_TRI).collect()
    }

    pub fn covered_count(&self) -> usize {
        self.tri.iter().filter(|t| **t != NO_TRI).count()
    }

    /// Surface attributes at texel index `i` (None when uncovered).
    pub fn surface(&self, mesh: &Mesh, i: usize) -> Option<Surface> {
        let t = *self.tri.get(i)?;
        if t == NO_TRI {
            return None;
        }
        let [b1, b2] = *self.bary.get(i)?;
        surface_at(mesh, t, b1, b2)
    }
}

/// Interpolate triangle `t` at barycentrics (weights of vertices 1 and 2).
pub fn surface_at(mesh: &Mesh, t: u32, b1: f32, b2: f32) -> Option<Surface> {
    let [a, b, c] = mesh.tri(t as usize)?;
    let b0 = 1.0 - b1 - b2;
    let p = |v: &[Vec3]| -> Option<Vec3> { Some(*v.get(a)? * b0 + *v.get(b)? * b1 + *v.get(c)? * b2) };
    let pos = p(&mesh.positions)?;
    let nrm = p(&mesh.normals)?.try_normalize().unwrap_or(Vec3::Y);
    let (pa, pb, pc) = (*mesh.positions.get(a)?, *mesh.positions.get(b)?, *mesh.positions.get(c)?);
    let geo_nrm = (pb - pa).cross(pc - pa).try_normalize().unwrap_or(nrm);
    let tan = *mesh.tangents.get(a)? * b0 + *mesh.tangents.get(b)? * b1 + *mesh.tangents.get(c)? * b2;
    let uv = *mesh.uvs.get(a)? * b0 + *mesh.uvs.get(b)? * b1 + *mesh.uvs.get(c)? * b2;
    let tdir = tan.truncate().try_normalize().unwrap_or_else(|| nrm.any_orthonormal_vector());
    let w = mesh.tangents.get(a).map(|t| if t.w < 0.0 { -1.0 } else { 1.0 }).unwrap_or(1.0);
    Some(Surface { pos, nrm, geo_nrm, tangent: tdir.extend(w), uv, tri: t })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SubMesh, primitives};

    #[test]
    fn half_triangle_covers_texels_with_centers_inside() {
        // One triangle covering the lower-left half of UV space (v down: y = v·H).
        let m = Mesh::from_parts(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            None,
            vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0)],
            vec![0, 1, 2],
            "m",
        )
        .unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        for y in 0..8u32 {
            for x in 0..8u32 {
                let inside = (x as f32 + 0.5) <= (y as f32 + 0.5);
                assert_eq!(g.covered((y * 8 + x) as usize), inside, "({x},{y})");
            }
        }
        assert_eq!(g.overlaps, 0);
    }

    #[test]
    fn overlapping_and_degenerate_triangles() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.5, 0.5)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv, vec![0, 1, 2, 0, 1, 2, 0, 3, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 16, 16).unwrap();
        assert!(g.overlaps > 0);
        assert!(g.covered_count() > 0);
    }

    #[test]
    fn shared_diagonal_is_not_an_overlap() {
        // Two triangles that split the unit square share its diagonal. Both write the eight
        // texel centers on it, and neither interior overlaps the other.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv.clone(), vec![0, 1, 2, 0, 3, 1], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 64);
        assert_eq!(g.overlaps, 0);
        // A third triangle whose interior holds part of the diagonal overlaps both.
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv, vec![0, 1, 2, 0, 3, 1, 2, 3, 0], "m").unwrap();
        assert!(UvGBuffer::new(&m, 0, 8, 8).unwrap().overlaps > 0);
        // Two stacked copies whose only covered center lies on their shared hypotenuse still overlap.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!(g.covered_count(), 1);
        assert_eq!(g.overlaps, 1);
        // Edges that cross at a shallow angle through the only center are not a shared edge.
        let uv = vec![Vec2::new(0.0, 0.5), Vec2::new(1.0, 0.5), Vec2::new(0.5, 1.0), Vec2::new(0.0, 0.49), Vec2::new(1.0, 0.51), Vec2::new(0.5, 0.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
    }

    #[test]
    fn corners_meet_without_overlap_and_a_texel_counts_once() {
        // A 2×2 grid of quads at 3×3 puts the middle texel center on the shared grid vertex.
        let g = UvGBuffer::new(&primitives::plane(2.0, 2), 0, 3, 3).unwrap();
        assert_eq!(g.covered_count(), 9);
        assert_eq!(g.overlaps, 0);
        // Three stacked copies overlap on every covered texel, each counted once.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        // Stacked copies whose only covered center is a shared corner overlap there.
        let uv = vec![Vec2::new(0.5, 0.5), Vec2::new(1.0, 0.5), Vec2::new(0.5, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        // Stacked copies of a corner narrower than the wedge tolerance overlap there too.
        let d = 2.0f32.powi(-23);
        let uv = vec![Vec2::new(0.5, 0.5), Vec2::new(2.5, 0.5), Vec2::new(2.5, 0.5 + d)];
        for indices in [vec![0, 1, 2, 0, 1, 2], vec![0, 1, 2, 0, 2, 1]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        }
    }

    #[test]
    fn a_triangle_collinear_in_f64_is_skipped() {
        // The three UVs lie on u = v, so the scaled corners are collinear in f64, but rounding
        // the f32 products gives a nonzero area and puts the center (1.5, 0.5) inside.
        let uv = [0x3d98_90c0u32, 0x3f6a_b152, 0x3f42_2d00].map(|bits| Vec2::splat(f32::from_bits(bits))).to_vec();
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 3, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (0, 0));
    }

    #[test]
    fn centers_just_inside_two_triangles_overlap() {
        // Both triangles hold the only center strictly inside, within the inside test's tolerance
        // of their horizontal edges.
        let d = 2.0f32.powi(-23);
        let uv = vec![
            Vec2::new(0.0, 0.5 - d),
            Vec2::new(1.0, 0.5 - d),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.0, 0.5 + d),
            Vec2::new(1.0, 0.5 + d),
            Vec2::new(0.5, 0.0),
        ];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 1));
    }

    #[test]
    fn a_shared_edge_just_off_the_center_is_not_an_overlap() {
        // The shared edge passes within the inside test's tolerance of the only center, which
        // lies inside the second triangle and just outside the first.
        let d = 2.0f32.powi(-23);
        let uv = vec![Vec2::new(0.0, 0.5 + d), Vec2::new(1.0, 0.5 + d), Vec2::new(0.5, 1.0), Vec2::new(0.5, 0.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 4], None, uv, vec![0, 1, 2, 1, 0, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        assert_eq!(g.tri[0], 1);
    }

    #[test]
    fn overlap_count_does_not_depend_on_triangle_order() {
        // A shared horizontal edge just below the only center: the short triangle holds the
        // center inside, and the tall one holds it only within the inside test's tolerance.
        let d = 2.0f32.powi(-22);
        let uv = vec![Vec2::new(0.0, 0.5 + d), Vec2::new(1.0, 0.5 + d), Vec2::new(0.5, 0.375), Vec2::new(0.5, 1.0)];
        for indices in [vec![0, 1, 2, 1, 0, 3], vec![1, 0, 3, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 4], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        }
        // A 2×2 grid of quads with a corner on a texel center, one stacked copy of a quad half,
        // and a triangle across the grid: every rotation and reversal of the listing gives the
        // same count.
        let mut uv = Vec::new();
        for y in 0..3 {
            for x in 0..3 {
                uv.push(Vec2::new(x as f32 * 0.5, y as f32 * 0.5));
            }
        }
        uv.extend([Vec2::new(0.1, 0.2), Vec2::new(0.9, 0.3), Vec2::new(0.4, 0.95)]);
        let mut tris: Vec<[u32; 3]> = Vec::new();
        for y in 0..2u32 {
            for x in 0..2u32 {
                let (a, b, c, e) = (y * 3 + x, y * 3 + x + 1, y * 3 + x + 4, y * 3 + x + 3);
                tris.extend([[a, b, c], [a, c, e]]);
            }
        }
        // At 5×5 the grid's middle vertex (0.5, 0.5) lies on the center of texel (2, 2).
        let count = |order: &[[u32; 3]]| {
            let indices = order.iter().flatten().copied().collect();
            let m = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv.clone(), indices, "m").unwrap();
            UvGBuffer::new(&m, 0, 5, 5).unwrap().overlaps
        };
        let grid = tris.clone();
        tris.extend([[0, 1, 4], [9, 10, 11]]);
        let expected = count(&tris);
        assert!(expected > 0);
        for k in 0..tris.len() {
            for (all, want) in [(&tris, expected), (&grid, 0)] {
                let mut order = all.clone();
                order.rotate_left(k % all.len());
                assert_eq!(count(&order), want, "rotated by {k}");
                order.reverse();
                assert_eq!(count(&order), want, "rotated by {k} and reversed");
            }
        }
    }

    #[test]
    fn stacked_boundaries_use_uvs_scaled_in_f64() {
        let uv = vec![Vec2::new(0.375, 0.375), Vec2::new(0.55, 0.55), Vec2::new(0.6, 0.25)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 3, 1).unwrap();
        assert!(g.covered(1));
        assert_eq!(g.overlaps, 1);
    }

    #[test]
    fn rounded_shared_edge_does_not_count_as_an_overlap() {
        let a = Vec2::splat(3.0 * 2.0f32.powi(-52));
        let b = Vec2::splat(29.0 / 32.0);
        // The only texel center (0.5, 0.5) lies exactly on the shared edge from `a` to `b`.
        let uv = vec![a, b, Vec2::Y, Vec2::X];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 4], None, uv, vec![0, 1, 2, 1, 0, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        assert_eq!(orientation(a.as_dvec2(), b.as_dvec2(), DVec2::splat(0.5)), 0.0);
        assert_eq!(orientation(b.as_dvec2(), a.as_dvec2(), DVec2::splat(0.5)), 0.0);
    }

    #[test]
    fn narrow_wedge_inside_a_wider_wedge_counts_as_an_overlap() {
        let d = 2.0f32.powi(-25);
        let uv = vec![Vec2::splat(0.5), Vec2::new(1.0, 0.0), Vec2::ONE, Vec2::new(1.0, 0.5 - d), Vec2::new(1.0, 0.5 - 2.0 * d)];
        for indices in [vec![0, 1, 2, 0, 3, 4], vec![0, 3, 4, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 5], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        }
        for start in [2.0, std::f64::consts::TAU - 0.2] {
            let wide = (start, 0.5);
            let narrow = (start + 0.1, 6e-8);
            for (stored, incoming) in [(wide, narrow), (narrow, wide)] {
                let mut wedges = Wedges { first: (0.5, 0.1), second: Some((1.0, 0.1)), rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
                assert!(wedges.insert(stored));
                assert!(!wedges.insert(incoming));
            }
            assert!(!wedges_overlap(wide, (start + 0.5 - 3e-8, 6e-8)));
            assert!(!wedges_overlap(wide, (start, 6e-8)));
        }
    }

    #[test]
    fn slivers_with_near_equal_starts_do_not_hide_a_wider_wedge() {
        for start in [std::f64::consts::PI, std::f64::consts::TAU - 0.1] {
            let mut w = Wedges { first: (0.5, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
            assert!(w.insert((1.0, 0.1)));
            assert!(w.insert((start, 6e-8)));
            assert!(w.insert((start, 0.5)));
            assert!(!w.insert((start + 0.2, 0.1)));
            assert!(w.insert((start + 0.55, 0.02)));
        }
    }

    #[test]
    fn a_sliver_wedge_does_not_hide_the_next_one() {
        let pi = std::f64::consts::PI;
        let mut w = Wedges { first: (0.5, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        for wedge in [(1.0, 0.1), (pi, 6e-8), (pi + 0.2, 0.1), (5.0, 0.1)] {
            assert!(w.insert(wedge));
        }
        assert!(!w.insert((pi, 0.5)));
        // A wedge that spans the sliver overlaps the wedge after it.
        assert!(!w.insert((pi - 0.3, 0.6)));
        // A wedge that holds the sliver inside it overlaps it.
        assert!(!w.insert((pi - 0.3, 0.4)));
        assert!(w.insert((pi + 0.35, 0.1)));
    }

    #[test]
    fn a_large_fan_of_wedges_is_inserted_in_bounded_work() {
        let count = 100_000u64;
        let sweep = std::f64::consts::TAU / count as f64;
        let mut w = Wedges { first: (0.0, sweep), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        WEDGE_VISITS.with(|c| c.set(0));
        for k in (1..count).map(|k| (k * 7_919) % (count - 1) + 1) {
            assert!(w.insert((k as f64 * sweep, sweep)));
        }
        let visits = WEDGE_VISITS.with(|c| c.get());
        assert!(visits <= 4 * count, "{visits} wedge comparisons for {count} wedges");
        // A wedge across two fan wedges still overlaps them.
        assert!(!w.insert((10.5 * sweep, sweep)));
    }

    #[test]
    fn repeated_sliver_wedges_are_inserted_in_bounded_work() {
        let count = 100_000u64;
        // Coincident slivers overlap.
        let sliver = (1.0, 5e-8);
        let mut w = Wedges { first: (3.0, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        assert!(w.insert(sliver));
        assert!(!w.insert(sliver));
        // A copy of a sliver that a narrower one on the same ray stands for overlaps it, in
        // either insertion order.
        for order in [[(1.0, 3e-8), (1.0, 6e-8)], [(1.0, 6e-8), (1.0, 3e-8)]] {
            let mut ray = Wedges { first: (3.0, 0.1), second: Some((4.0, 0.1)), rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
            assert!(order.iter().all(|&s| ray.insert(s)));
            assert!(!ray.insert((1.0, 6e-8)));
        }
        // A wedge that holds the sliver inside it overlaps it.
        assert!(!w.insert((0.9, 0.2)));
        // A fan of distinct slivers, each just after the last.
        let mut fan = Wedges { first: (5.0, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        WEDGE_VISITS.with(|c| c.set(0));
        for k in 0..count {
            assert!(fan.insert((1.0 + k as f64 * 1e-7, 5e-8)));
        }
        let visits = WEDGE_VISITS.with(|c| c.get());
        assert!(visits <= 4 * count, "{visits} wedge comparisons for {count} distinct slivers");
        assert!(!fan.insert((1.0 + 0.5e-2, 0.2)));
        // Slivers on one ray with different sweeps.
        let mut ray = Wedges { first: (5.0, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        WEDGE_VISITS.with(|c| c.set(0));
        for k in 0..count {
            assert!(ray.insert((1.0, 9e-8 - k as f64 * 8e-13)));
        }
        let visits = WEDGE_VISITS.with(|c| c.get());
        assert!(visits <= 4 * count, "{visits} wedge comparisons for {count} slivers on one ray");
        assert!(!ray.insert((0.9, 0.2)));
        // Slivers crowded within a tolerance stop at the scan limit and count as an overlap.
        let mut crowd = Wedges { first: (5.0, 0.1), second: None, rest: RestWedges::Few(Vec::new()), absorbed: Vec::new() };
        WEDGE_VISITS.with(|c| c.set(0));
        let held = (0..count).take_while(|&k| crowd.insert((1.0 + k as f64 * 1e-13, 5e-8))).count() as u64;
        assert!(held < count);
        let visits = WEDGE_VISITS.with(|c| c.get());
        assert!(visits <= u64::from(MAX_WEDGE_SCAN) * (held + 1), "{visits} wedge comparisons for {held} crowded slivers");
        // An equal wide wedge overlaps the one already held.
        assert!(w.insert((2.0, 0.2)));
        assert!(!w.insert((2.0, 0.2)));
    }

    #[test]
    fn a_wide_fan_around_one_center_does_not_overlap() {
        // Corners of a fan around the only texel center, listed out of angular order; a copy of
        // one fan triangle overlaps it.
        let count = 2048u32;
        let corner = |k: u32| {
            let a = f64::from(k) * std::f64::consts::TAU / f64::from(count);
            Vec2::new(0.5 + 0.4 * a.cos() as f32, 0.5 + 0.4 * a.sin() as f32)
        };
        let mut uv = vec![Vec2::splat(0.5)];
        uv.extend((0..count).map(corner));
        let order = (0..count).map(|k| (k * 997) % count);
        let mut indices: Vec<u32> = order.flat_map(|k| [0, k + 1, (k + 1) % count + 1]).collect();
        let m = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv.clone(), indices.clone(), "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 0);
        indices.extend([0, 5, 6]);
        let m = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv, indices, "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
    }

    #[test]
    fn a_triangle_listed_by_two_submeshes_is_rasterized_once() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2], "m").unwrap();
        let once = m.submeshes[0].clone();
        m.submeshes.push(once);
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert!(g.covered_count() > 0);
        assert_eq!(g.overlaps, 0);
        // Two distinct triangles with the same UVs still overlap.
        let uv = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)].repeat(2);
        let m = Mesh::from_parts([Vec3::ZERO, Vec3::X, Vec3::Y].repeat(2), None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        // Listed as A, B, A: the last listing of A still wins over B.
        let mut m = m;
        let (a, b) = (SubMesh { start: 0, count: 3, ..m.submeshes[0].clone() }, SubMesh { start: 3, count: 3, ..m.submeshes[0].clone() });
        m.submeshes = vec![a.clone(), b, a];
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        assert!(g.tri.iter().all(|&t| t == NO_TRI || t == 0));
        // Ranges that extend beyond the indices include only existing triangles.
        m.submeshes[2].count = u32::MAX;
        m.submeshes.push(SubMesh { start: u32::MAX, count: u32::MAX, ..m.submeshes[0].clone() });
        assert_eq!(last_listings(&m, 0).unwrap(), vec![0..m.indices.len() / 3]);
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        assert!(g.tri.iter().all(|&t| t == NO_TRI || t == 1));
    }

    #[test]
    fn sizes_outside_the_limits_are_rejected() {
        // 2^27 + 1 texels wide: 32 rows of it overflow u32.
        assert!(checked_texels((1 << 27) + 1, 1).is_err());
        assert!(checked_texels(u32::MAX, u32::MAX).is_err());
        assert!(checked_texels(0, 8).is_err());
        assert!(checked_texels(8, 0).is_err());
        assert!(checked_texels(MAX_SIDE + 1, 1).is_err());
        assert!(checked_texels(1, MAX_SIDE + 1).is_err());
        // Both sides in range, but more than MAX_TEXELS texels.
        assert!(checked_texels(MAX_SIDE, MAX_SIDE).is_err());
        assert!(checked_texels(MAX_SIDE, 4_097).is_err());
        assert_eq!(checked_texels(MAX_SIDE, 4_096), Ok(MAX_TEXELS));
        assert_eq!(checked_texels(MAX_SIDE, 1), Ok(MAX_SIDE as usize));

        let m = primitives::sphere(1.0, 8, 4);
        assert!(UvGBuffer::new(&m, 0, MAX_SIDE + 1, 1).is_err());
        assert!(UvGBuffer::new(&m, 0, 0, 1).is_err());
        let g = UvGBuffer::new(&m, 0, 64, 32).unwrap();
        assert_eq!((g.width, g.height, g.tri.len(), g.bary.len()), (64, 32, 2_048, 2_048));
    }

    #[test]
    fn too_many_band_entries_are_rejected() {
        // 2^27 / 512 + 1 triangles, each spanning all 512 bands of a 1 × 16,384 buffer.
        let tall = (MAX_BAND_ENTRIES / 512 + 1) as u32;
        let mut m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            uvs: vec![Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)],
            ..Mesh::default()
        };
        m.indices = (0..tall).flat_map(|_| [0, 1, 2]).collect();
        m.submeshes = vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: tall * 3 }];
        assert!(UvGBuffer::new(&m, 0, 1, MAX_SIDE).is_err());
        m.indices.truncate(3);
        m.submeshes[0].count = 3;
        let g = UvGBuffer::new(&m, 0, 1, MAX_SIDE).unwrap();
        // The texel centers at u = 0.5 lie inside the triangle down to v = 0.5.
        assert_eq!(g.covered_count(), MAX_SIDE as usize / 2);
    }

    #[test]
    fn corner_wedge_does_not_depend_on_edge_order_when_sweeps_round_to_pi() {
        // The corner at v turns left by a tiny angle less than pi, and both sweeps round to pi.
        let v = DVec2::new(0.5, 0.5);
        let q = DVec2::new(2f64.powi(30), 0.5);
        let r = DVec2::new(-(2f64.powi(30)), 0.5 + 2f64.powi(-24));
        let (forward, backward) = (corner_wedge(v, q, r), corner_wedge(v, r, q));
        assert_eq!(forward, backward);
        assert!(wedges_overlap(forward, backward));
        // A convex corner gives the same wedge as before.
        let (p0, p1, p2) = (DVec2::ZERO, DVec2::X, DVec2::Y);
        assert_eq!(corner_wedge(p0, p1, p2), (0.0, std::f64::consts::FRAC_PI_2));
        assert_eq!(corner_wedge(p0, p2, p1), (0.0, std::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn sphere_surface_lies_on_the_sphere() {
        let m = primitives::sphere(2.0, 64, 32);
        let g = UvGBuffer::new(&m, 0, 128, 128).unwrap();
        assert!(g.covered_count() > 128 * 128 * 9 / 10, "{}", g.covered_count());
        for i in (0..g.tri.len()).step_by(97) {
            if let Some(s) = g.surface(&m, i) {
                assert!((s.pos.length() - 2.0).abs() < 0.02);
                assert!(s.nrm.dot(s.pos.normalize()) > 0.99);
            }
        }
    }
}

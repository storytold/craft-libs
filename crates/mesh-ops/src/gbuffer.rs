//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

use std::{collections::BTreeMap, ops::Range};

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::{GeomError, Mesh, Result};

/// Texel not covered by any triangle.
pub const NO_TRI: u32 = u32::MAX;

const BAND: u32 = 32;

/// Largest width or height of a G-buffer from [`UvGBuffer::new`], in texels.
pub const MAX_SIDE: u32 = 16_384;

/// Largest texel count of a G-buffer from [`UvGBuffer::new`] (8,192 × 8,192). Each texel takes
/// 12 bytes, so a full buffer takes 768 MiB and its largest vector (`bary`) 512 MiB, which fits a
/// 32-bit address space.
pub const MAX_TEXELS: usize = 1 << 26;

/// Largest number of (triangle, band of 32 rows) pairs [`UvGBuffer::new`] bins before
/// rasterizing: a triangle counts once for every band it touches. The bins take 4 bytes per
/// entry, 512 MiB at most.
pub const MAX_BAND_ENTRIES: usize = 1 << 27;

/// The sizes [`UvGBuffer::with_limits`] accepts. The default is what [`UvGBuffer::new`] accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GBufferLimits {
    /// Largest width or height, in texels. A value above [`MAX_EXACT_SIDE`] counts as
    /// [`MAX_EXACT_SIDE`].
    pub max_side: u32,
    /// Largest texel count. Each texel takes 12 bytes.
    pub max_texels: usize,
    /// Largest number of (triangle, band of 32 rows) pairs. Each pair takes 4 bytes.
    pub max_band_entries: usize,
}

impl GBufferLimits {
    /// Accepts every size whose buffers can be reserved, with sides up to [`MAX_EXACT_SIDE`].
    pub const UNLIMITED: GBufferLimits = GBufferLimits { max_side: MAX_EXACT_SIDE, max_texels: usize::MAX, max_band_entries: usize::MAX };
}

/// The largest side any limit allows, 2^29 texels: `f64` holds the product of an `f32` UV and a
/// side of up to this size exactly.
pub const MAX_EXACT_SIDE: u32 = 1 << 29;

impl Default for GBufferLimits {
    /// [`MAX_SIDE`], [`MAX_TEXELS`] and [`MAX_BAND_ENTRIES`].
    fn default() -> GBufferLimits {
        GBufferLimits { max_side: MAX_SIDE, max_texels: MAX_TEXELS, max_band_entries: MAX_BAND_ENTRIES }
    }
}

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
    /// not count, and each texel counts once. The count stops at `u32::MAX`.
    pub overlaps: u32,
    /// Whether some texel belongs to more than one surface: its center lies on (or within the
    /// inside test's tolerance of) two triangles that overlap there, or that touch there without
    /// having that edge or corner's vertices in common. Triangles that meet along an edge or at a
    /// corner they both index are one surface, so this is false for a layout whose parts keep
    /// their distance. Each triangle is compared with the one that owns the texel. Where a
    /// triangle narrower than the tolerance lies between two others, the answer can therefore
    /// depend on the triangle order.
    pub shared_surfaces: bool,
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

/// The edge function of `a → b` at `p`, `(b - a) × (p - a)`, from the exact value of its six
/// products. Each product is split into its rounded value and its rounding error, and the
/// twelve parts are summed exactly into a nonoverlapping expansion (Shewchuk's Grow-Expansion),
/// so corners far from `p` do not cancel the digits that place `p` against the edge. The result
/// has the sign of the exact value and is zero only when the exact value is zero.
///
/// The plain `f64` value is returned first when the error bound of Shewchuk's orient2d filter
/// (under `4 · 2^-52` of the two products) is at most 1e-9 of it, so the expansion runs only
/// when cancellation could change the sign or the leading digits of the result.
fn edge(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    edge_bounded(a, b, p).0
}

/// [`edge`] with a bound on its absolute error: the filter's bound for the plain value, zero for
/// the exact one.
fn edge_bounded(a: DVec2, b: DVec2, p: DVec2) -> (f64, f64) {
    let (l, r) = ((b.x - a.x) * (p.y - a.y), (b.y - a.y) * (p.x - a.x));
    let det = l - r;
    let magnitude = l.abs() + r.abs();
    let bound = 4.0 * f64::EPSILON * magnitude;
    // The filter's bound does not hold once a difference overflows or a product underflows.
    if det.is_finite() && magnitude > 1e-250 && 1e-9 * det.abs() >= bound {
        return (det, bound);
    }
    (edge_exact(a, b, p), 0.0)
}

fn edge_exact(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let products = [(b.x, p.y), (-b.x, a.y), (-a.x, p.y), (-b.y, p.x), (b.y, a.x), (a.y, p.x)];
    let mut expansion = [0.0f64; 12];
    let mut len = 0;
    for (x, y) in products {
        let high = x * y;
        for part in [high, x.mul_add(y, -high)] {
            let (mut q, mut kept) = (part, 0);
            for i in 0..len {
                let e = expansion[i];
                let s = q + e;
                let v = s - q;
                let error = (q - (s - v)) + (e - v);
                if error != 0.0 {
                    expansion[kept] = error;
                    kept += 1;
                }
                q = s;
            }
            if q != 0.0 {
                expansion[kept] = q;
                kept += 1;
            }
            len = kept;
        }
    }
    // The components grow in magnitude, so adding them in order keeps the sign of their sum.
    expansion[..len].iter().fold(0.0, |sum, &c| sum + c)
}

/// Checks a requested G-buffer size against the side and texel limits and returns its texel
/// count.
fn checked_texels(width: u32, height: u32, limits: GBufferLimits) -> Result<usize> {
    let (max_side, max_texels) = (limits.max_side.min(MAX_EXACT_SIDE), limits.max_texels);
    for (name, side) in [("width", width), ("height", height)] {
        if side == 0 || side > max_side {
            return Err(GeomError::Invalid(format!("G-buffer {name} {side} is outside 1..={max_side}")));
        }
    }
    // The product can pass `usize::MAX` on a 32-bit target.
    (width as usize)
        .checked_mul(height as usize)
        .filter(|&n| n <= max_texels)
        .ok_or_else(|| GeomError::Invalid(format!("G-buffer {width}×{height} has more than {max_texels} texels")))
}

/// An empty vector with room for `n` values, or an error when the memory cannot be reserved.
fn reserved<T>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| GeomError::Invalid(format!("G-buffer memory for {n} values: {e}")))?;
    Ok(v)
}

/// A vector of `n` copies of `value`, or an error when the memory cannot be reserved.
fn filled<T: Clone>(n: usize, value: T) -> Result<Vec<T>> {
    let mut v = reserved(n)?;
    v.resize(n, value);
    Ok(v)
}

/// The farthest a texel center may lie outside a triangle and still count as inside, in texels,
/// for a buffer whose larger side is `side`: 1e-6 texel and the rounding of a coordinate. The
/// second part is 1.2e-10 texel at a side of 65,536 and 9.5e-7 texel at [`MAX_EXACT_SIDE`].
fn largest_slack(side: f64) -> f64 {
    1e-6 + 8.0 * f64::EPSILON * side
}

/// Twice the signed area of a triangle in texels, zero only for corners exactly on one line. Use
/// the exact sum when the triangle's smallest height can limit the slack, which includes every
/// area that rounding could turn to zero.
fn coverage_area([a, b, c]: [DVec2; 3], longest_edge: f64, max_slack: f64) -> f64 {
    let (area, error) = edge_bounded(a, b, c);
    let height_limits_slack = 1e-3 * ((area.abs() - error) / longest_edge) <= max_slack;
    if error > 0.0 && height_limits_slack { edge_exact(a, b, c) } else { area }
}

/// The three edge functions of a triangle over the texel centers of its box, stepped from the
/// box's first center. Each one is its distance to the edge times the edge's length, positive
/// inside the triangle.
struct EdgeSteps {
    /// The values at the first center.
    base: [f64; 3],
    /// The change per texel to the right and per texel down.
    step: [DVec2; 3],
    /// The error of each value in `base`.
    seed_error: [f64; 3],
    /// A center with a value below this is outside, whatever the rounding.
    outer: [f64; 3],
    /// A center whose three values are above these is inside, off every edge, and its values are
    /// within 1e-8 of the exact ones.
    inner: [f64; 3],
}

impl EdgeSteps {
    /// `eps` holds the lowest values that count as inside, and `far` the steps from the first
    /// center to the last column and row.
    fn new(base: [f64; 3], step: [DVec2; 3], seed_error: [f64; 3], eps: [f64; 3], far: DVec2) -> EdgeSteps {
        // The largest bound `value_with_bound` returns for a center of the box.
        let most = [0, 1, 2].map(|i| 4.0 * f64::EPSILON * (base[i].abs() + (step[i].x * far.x).abs() + (step[i].y * far.y).abs()) + seed_error[i]);
        EdgeSteps { base, step, seed_error, outer: [0, 1, 2].map(|i| eps[i] - most[i]), inner: most.map(|bound| 1.01e8 * bound) }
    }

    /// Edge function `i` at `d` texels from the first center.
    #[inline]
    fn value(&self, i: usize, d: DVec2) -> f64 {
        self.base[i] + (self.step[i].x * d.x + self.step[i].y * d.y)
    }

    /// [`EdgeSteps::value`] and a bound on its error: a few rounding steps of its largest term.
    #[inline]
    fn value_with_bound(&self, i: usize, d: DVec2) -> (f64, f64) {
        let (sx, sy) = (self.step[i].x * d.x, self.step[i].y * d.y);
        (self.base[i] + (sx + sy), 4.0 * f64::EPSILON * (self.base[i].abs() + sx.abs() + sy.abs()) + self.seed_error[i])
    }

    /// The first of `columns` columns that can hold a center inside, in the row `dy` texels down.
    /// The values change monotonically along a row, rounding included, so a column whose value is
    /// outside an edge that rises to the right rules out every column before it.
    fn first_column(&self, dy: f64, columns: u32) -> u32 {
        // Short rows are scanned faster than they are divided.
        if columns < 32 {
            return 0;
        }
        let mut first = 0;
        for (i, step) in self.step.iter().enumerate().filter(|(_, step)| step.x > 0.0) {
            let column = ((self.outer[i] - self.value(i, DVec2::new(0.0, dy))) / step.x - 1.0).min(f64::from(columns)) as u32;
            if column > first && self.value(i, DVec2::new(f64::from(column), dy)) < self.outer[i] {
                first = column;
            }
        }
        first
    }
}

/// A texel center that a triangle holds.
#[derive(Clone, Copy)]
struct Hit {
    /// The texel's index in its band.
    texel: usize,
    triangle: u32,
    vertices: [usize; 3],
    center: DVec2,
}

/// The texels of one band of rows while its triangles are written.
struct BandTexels<'a> {
    mesh: &'a Mesh,
    size: DVec2,
    tri: &'a mut [u32],
    bary: &'a mut [[f32; 2]],
    /// Where the triangles that wrote each texel hold its center, within the inside test's
    /// tolerance.
    contact: Vec<Contact>,
    /// The texel and wedge of each boundary hit on a texel in the Boundary state.
    wedges: Vec<(usize, Wedge, u64)>,
    overlaps: u32,
    shared_surfaces: bool,
}

impl BandTexels<'_> {
    /// Writes a hit whose center lies inside the triangle, or on its boundary with the wedge of
    /// directions the triangle covers around it. Every second write is an overlap, unless both
    /// triangles hold the center on their boundary: their wedges decide that in `settle_with`.
    /// A texel counts once however many triangles write it.
    #[inline]
    fn write_inside(&mut self, hit: Hit, wedge: Option<(Wedge, u64)>, weights: [f32; 2]) -> Result<()> {
        let Some(&seen) = self.contact.get(hit.texel) else { return Ok(()) };
        let empty = self.tri.get(hit.texel) == Some(&NO_TRI);
        if !empty {
            self.note_shared_surfaces(hit);
        }
        let next = if empty || seen == Contact::Outside {
            if wedge.is_some() { Contact::Boundary } else { Contact::Interior }
        } else if seen == Contact::Counted || (seen == Contact::Boundary && wedge.is_some()) {
            seen
        } else {
            self.overlaps = self.overlaps.saturating_add(1);
            Contact::Counted
        };
        if let (Contact::Boundary, Some((wedge, key))) = (next, wedge) {
            push_wedge(&mut self.wedges, hit.texel, wedge, key)?;
        }
        self.set(hit, next, weights);
        Ok(())
    }

    /// Writes a hit whose center lies outside the triangle, within the inside test's tolerance.
    /// It writes the texel only when no triangle holds the center, and never counts as an
    /// overlap.
    fn write_outside(&mut self, hit: Hit, weights: impl FnOnce() -> [f32; 2]) {
        let empty = self.tri.get(hit.texel) == Some(&NO_TRI);
        if !empty {
            self.note_shared_surfaces(hit);
        }
        if empty || self.contact.get(hit.texel) == Some(&Contact::Outside) {
            self.set(hit, Contact::Outside, weights());
        }
    }

    #[inline]
    fn set(&mut self, hit: Hit, contact: Contact, weights: [f32; 2]) {
        if let (Some(slot), Some(bary), Some(seen)) = (self.tri.get_mut(hit.texel), self.bary.get_mut(hit.texel), self.contact.get_mut(hit.texel)) {
            *slot = hit.triangle;
            *bary = weights;
            *seen = contact;
        }
    }

    /// Notes shared surfaces when `hit` and the triangle already at its texel do not meet at the
    /// center along an edge or at a corner that both index.
    fn note_shared_surfaces(&mut self, hit: Hit) {
        if self.shared_surfaces {
            return;
        }
        let other = self.tri.get(hit.texel).and_then(|&t| self.mesh.tri(t as usize)).unwrap_or_default();
        let mut common = hit.vertices.iter().filter(|v| other.contains(v)).filter_map(|&v| self.mesh.uvs.get(v)).map(|uv| uv.as_dvec2() * self.size);
        let distance = match (common.next(), common.next(), common.next()) {
            (Some(corner), None, _) => (hit.center - corner).length(),
            (Some(a), Some(b), None) => segment_distance(a, b, hit.center),
            _ => f64::INFINITY,
        };
        // Each triangle holds the center within the slack of its own edges.
        self.shared_surfaces = distance > 2.0 * largest_slack(self.size.max_element());
    }
}

/// The distance from `p` to the segment from `a` to `b`. Each end is tested from its own corner
/// and the distance to the line comes from [`edge`], so corners far from `p` do not round it.
fn segment_distance(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    if (p - a).dot(b - a) <= 0.0 {
        (p - a).length()
    } else if (p - b).dot(a - b) <= 0.0 {
        (p - b).length()
    } else {
        edge(a, b, p).abs() / (b - a).length()
    }
}

/// The stored weights of a center whose weights round to `b1` and `b2`. While the weight that
/// `surface_at` takes for vertex 0, `1 - b1 - b2`, is negative, the larger weight steps down by
/// one `f32` step, so a small weight is kept. Each step moves the sum by at least half a step of
/// 1, so a few steps reach it.
#[inline]
fn with_nonnegative_rest(mut b1: f32, mut b2: f32) -> [f32; 2] {
    for _ in 0..8 {
        if 1.0 - b1 - b2 >= 0.0 {
            break;
        }
        if b1 >= b2 {
            b1 = b1.next_down();
        } else {
            b2 = b2.next_down();
        }
    }
    [b1, b2]
}

/// Stores a center's weights. A center admitted by the slack is projected onto the triangle.
fn hit_weights(
    weights: [f64; 2],
    strict: bool,
    on_opposite_edge: bool,
    center: DVec2,
    edges: &[(DVec2, DVec2); 3],
    lengths: &[f64; 3],
    exact_edge: &impl Fn(usize) -> f64,
) -> [f32; 2] {
    let [mut b1, mut b2] = weights;
    // A strict hit exactly on the edge from vertex 1 to vertex 2 keeps
    // the weight of vertex 0 at zero, as a projected hit does.
    let mut opposite_zero = strict && on_opposite_edge;
    if !strict {
        // Project the center onto the closest edge segment or corner
        // among the edges whose line the center lies outside.
        let mut nearest = f64::INFINITY;
        for (i, &(a, b)) in edges.iter().enumerate() {
            if exact_edge(i) >= 0.0 {
                continue;
            }
            let (from_a, from_b) = (center - a, center - b);
            let (da, db) = (endpoint_dot(center, a, b), endpoint_dot(center, b, a));
            let (wa, wb, distance) = if da <= 0.0 {
                (1.0, 0.0, from_a.length_squared())
            } else if db <= 0.0 {
                (0.0, 1.0, from_b.length_squared())
            } else {
                // Compute the smaller distance along the segment from
                // its nearer corner. Use the exact edge value for the
                // normal distance.
                let length_squared = (b - a).length_squared();
                let (wa, wb) = if from_a.length_squared() <= from_b.length_squared() {
                    let t = (da / length_squared).clamp(0.0, 1.0);
                    (1.0 - t, t)
                } else {
                    let t = (db / length_squared).clamp(0.0, 1.0);
                    (t, 1.0 - t)
                };
                let distance = exact_edge(i) / lengths[i];
                (wa, wb, distance * distance)
            };
            if distance < nearest {
                nearest = distance;
                opposite_zero = i == 0;
                (b1, b2) = match i {
                    0 => (wa, wb),
                    1 => (0.0, wa),
                    _ => (wb, 0.0),
                };
            }
        }
    }
    let (mut b1, mut b2) = (b1 as f32, b2 as f32);
    // A strict hit keeps the smaller weight as rounded when its
    // complement would move it by more than 2^-20 of itself, as near
    // vertex 1 or vertex 2 of a long edge; `with_nonnegative_rest`
    // then keeps the weight of vertex 0 nonnegative.
    let smaller = b1.min(b2);
    let keeps_small = !strict || ((1.0 - b1.max(b2)) - smaller).abs() <= smaller * 2.0_f32.powi(-20);
    if opposite_zero && keeps_small && 1.0 - b1 - b2 != 0.0 {
        // On the edge from vertex 1 to vertex 2 the larger weight is
        // rounded and the smaller one is its exact complement in
        // `f32`, so the weight of vertex 0 is exactly zero.
        if b1 >= b2 {
            b2 = 1.0 - b1;
        } else {
            b1 = 1.0 - b2;
        }
    }
    with_nonnegative_rest(b1, b2)
}

/// Where the triangles that wrote a texel hold its center.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Contact {
    /// Some triangle holds the center inside it.
    Interior,
    /// The triangles that wrote the texel hold its center only within the inside test's
    /// tolerance, outside them in `f64`.
    Outside,
    /// Every triangle holds the center on its boundary; their wedges are in the band's list,
    /// which [`wedges_meet_with`] checks once the band's triangles are written.
    Boundary,
    /// The texel already counts as an overlap.
    Counted,
}

#[cfg(test)]
thread_local! {
    /// Wedge pairs [`wedges_meet_with`] has compared, for tests that bound the work.
    static WEDGE_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn wedges_meet(wedges: &[Wedge], scratch: &mut Vec<(f64, usize)>) -> Result<bool> {
    wedges_meet_with(wedges, &[], scratch, &|_| None, &|_| None)
}

/// Returns true when no two of `wedges` overlap, and false when two do.
///
/// Two wedges are compared once directly. Otherwise, ordinary wedges are sorted by start angle in
/// `-PI..PI`, then sweep, then the start as given, then position. The scan repeats that order
/// one turn later without adding a turn to the sort keys.
/// Starts in `-PI..PI` are used as given, and ends are compared as exact sums of start, turn
/// and sweep. Each wedge is compared with the previous wedge and with the earlier wedge that
/// reaches furthest if it differs from the previous wedge, at most four overlap checks per
/// input wedge across both turns. The answer does not depend on input order, and N wedges take
/// O(N log N) work. Wedges without a sweep overlap no other wedge and are left out of the scan.
/// Collapsed corners sharing a rounded start are ordered by their exact starting and ending
/// rays. Their endpoints are compared by orientation when testing overlap and updating reach.
///
/// Returns an error when `scratch` cannot grow.
fn wedges_meet_with(
    wedges: &[Wedge],
    keys: &[u64],
    scratch: &mut Vec<(f64, usize)>,
    corner: &impl Fn(Wedge) -> Option<[DVec2; 3]>,
    lines: &impl Fn(u64) -> Option<[DVec2; 4]>,
) -> Result<bool> {
    let tau = std::f64::consts::TAU;
    scratch.clear();
    if wedges.len() < 2 {
        return Ok(true);
    }
    let keyed = |k: usize, w: Wedge| (w, keys.get(k).copied().unwrap_or(0));
    if let [a, b] = wedges {
        #[cfg(test)]
        WEDGE_VISITS.with(|c| c.set(c.get() + 1));
        return Ok(!wedges_overlap_with(keyed(0, *a), keyed(1, *b), corner, lines));
    }
    scratch.try_reserve(wedges.len()).map_err(|e| GeomError::Invalid(format!("G-buffer wedges: {e}")))?;
    for (k, w) in wedges.iter().enumerate() {
        if wedge_sweep(*w) > 0.0 {
            scratch.push((wedge_start(w.0), k));
        }
    }
    // Equal wedges sort next to each other when other wedges share their normalized start.
    let raw = |k: usize| wedges.get(k).copied().unwrap_or((0.0, 0.0));
    scratch.sort_unstable_by(|a, b| {
        let (wa, wb) = (raw(a.1), raw(b.1));
        a.0.total_cmp(&b.0)
            .then_with(|| collapsed_cmp(wa, wb, false, corner).unwrap_or_else(|| wedge_sweep(wa).total_cmp(&wedge_sweep(wb))))
            .then_with(|| collapsed_cmp(wa, wb, true, corner).unwrap_or(std::cmp::Ordering::Equal))
            .then(wa.0.total_cmp(&wb.0))
            .then(a.1.cmp(&b.1))
    });
    let mut prev: Option<usize> = None;
    let mut reach: Option<([f64; 3], usize)> = None;
    for turn in [0.0, tau] {
        for &(start, k) in scratch.iter() {
            let Some(&w) = wedges.get(k) else { continue };
            for other in [prev, reach.map(|r| r.1).filter(|&other| Some(other) != prev)].into_iter().flatten() {
                if other == k {
                    continue;
                }
                #[cfg(test)]
                WEDGE_VISITS.with(|c| c.set(c.get() + 1));
                if wedges.get(other).is_some_and(|&o| wedges_overlap_with(keyed(other, o), keyed(k, w), corner, lines)) {
                    return Ok(false);
                }
            }
            prev = Some(k);
            let end = [start, turn, wedge_sweep(w)];
            if reach.is_none_or(|r| {
                let exact = if start == r.0[0] && turn == r.0[1] { collapsed_cmp(w, raw(r.1), true, corner) } else { None };
                exact.unwrap_or_else(|| wedge_angle_cmp(end, r.0)).is_gt()
            }) {
                reach = Some((end, k));
            }
        }
    }
    Ok(true)
}

/// Returns the start angle `start` in `-PI..PI`, with a negative zero as zero. A start already
/// in that range is returned unchanged.
fn wedge_start(start: f64) -> f64 {
    let (pi, tau) = (std::f64::consts::PI, std::f64::consts::TAU);
    if (-pi..pi).contains(&start) {
        return if start == 0.0 { 0.0 } else { start };
    }
    let remainder = start % tau;
    if remainder >= pi {
        remainder - tau
    } else if remainder < -pi {
        remainder + tau
    } else if remainder == 0.0 {
        0.0
    } else {
        remainder
    }
}

/// Returns the rounded sum and its exact rounding residual for finite angle operands.
fn wedge_angle_sum(a: f64, b: f64) -> [f64; 2] {
    let sum = a + b;
    let b_part = sum - a;
    [sum, (a - (sum - b_part)) + (b - b_part)]
}

/// Compares exact sums of three finite angle components.
fn wedge_angle_cmp(a: [f64; 3], b: [f64; 3]) -> std::cmp::Ordering {
    wedge_angle_sign([a[0], a[1], a[2], -b[0], -b[1], -b[2]])
}

/// Returns the exact sign of a sum of finite angle components.
fn wedge_angle_sign<const N: usize>(terms: [f64; N]) -> std::cmp::Ordering {
    wedge_angle_sign_fast(terms).unwrap_or_else(|| wedge_angle_sign_exact(terms))
}

/// Returns the sign when the rounded sum exceeds its rounding error bound.
fn wedge_angle_sign_fast<const N: usize>(terms: [f64; N]) -> Option<std::cmp::Ordering> {
    let mut sum = 0.0;
    let mut magnitude = 0.0;
    for term in terms {
        sum += term;
        magnitude += term.abs();
    }
    let bound = N as f64 * f64::EPSILON * magnitude;
    if bound.is_normal() && sum.abs() > bound { Some(sum.total_cmp(&0.0)) } else { None }
}

/// Returns the sign of the exact expansion of finite angle components.
fn wedge_angle_sign_exact<const N: usize>(terms: [f64; N]) -> std::cmp::Ordering {
    let mut expansion = [0.0; N];
    let mut len = 0;
    for mut sum in terms {
        let mut next = [0.0; N];
        let mut count = 0;
        for &component in &expansion[..len] {
            let [high, low] = wedge_angle_sum(sum, component);
            if low != 0.0 {
                next[count] = low;
                count += 1;
            }
            sum = high;
        }
        if sum != 0.0 || count == 0 {
            next[count] = sum;
            count += 1;
        }
        len = count;
        expansion = next;
    }
    let highest = expansion[..len].last().copied().unwrap_or(0.0);
    if highest == 0.0 { std::cmp::Ordering::Equal } else { highest.total_cmp(&0.0) }
}

/// Adds the wedge of a boundary hit on texel `i` to a band's list. A wedge without a sweep
/// overlaps no other wedge, so it is left out.
fn push_wedge(wedges: &mut Vec<(usize, Wedge, u64)>, i: usize, wedge: Wedge, key: u64) -> Result<()> {
    if wedge_sweep(wedge) <= 0.0 {
        return Ok(());
    }
    wedges.try_reserve(1).map_err(|e| GeomError::Invalid(format!("G-buffer wedges: {e}")))?;
    wedges.push((i, wedge, key));
    Ok(())
}

#[cfg(test)]
fn settle(wedges: &mut Vec<(usize, Wedge, u64)>, contact: &mut [Contact], group: &mut Vec<Wedge>, scratch: &mut Vec<(f64, usize)>) -> Result<u32> {
    settle_with(wedges, contact, group, &mut Vec::new(), scratch, &|_| None, &|_| None)
}

/// Checks each boundary texel's wedges, marks overlaps as counted, and returns their count.
/// Afterwards `wedges` holds only texels still in the Boundary state.
fn settle_with(
    wedges: &mut Vec<(usize, Wedge, u64)>,
    contact: &mut [Contact],
    group: &mut Vec<Wedge>,
    keys: &mut Vec<u64>,
    scratch: &mut Vec<(f64, usize)>,
    corner: &impl Fn(Wedge) -> Option<[DVec2; 3]>,
    lines: &impl Fn(u64) -> Option<[DVec2; 4]>,
) -> Result<u32> {
    wedges.sort_unstable_by_key(|&(i, _, _)| i);
    let mut overlaps = 0u32;
    for run in wedges.chunk_by(|a, b| a.0 == b.0) {
        let Some(&(i, _, _)) = run.first() else { continue };
        let Some(seen) = contact.get_mut(i) else { continue };
        if run.len() < 2 || *seen != Contact::Boundary {
            continue;
        }
        let meet = if let [(_, a, ka), (_, b, kb)] = run {
            wedges_meet_with(&[*a, *b], &[*ka, *kb], scratch, corner, lines)?
        } else {
            group.clear();
            keys.clear();
            group.try_reserve(run.len()).map_err(|e| GeomError::Invalid(format!("G-buffer wedges: {e}")))?;
            keys.try_reserve(run.len()).map_err(|e| GeomError::Invalid(format!("G-buffer wedges: {e}")))?;
            group.extend(run.iter().map(|&(_, w, _)| w));
            keys.extend(run.iter().map(|&(_, _, k)| k));
            wedges_meet_with(group, keys, scratch, corner, lines)?
        };
        if !meet {
            overlaps = overlaps.saturating_add(1);
            *seen = Contact::Counted;
        }
    }
    wedges.retain(|&(i, _, _)| contact.get(i) == Some(&Contact::Boundary));
    Ok(overlaps)
}

/// The fewest wedges a band holds before it is first settled. A band is settled again each time
/// its list doubles.
const SETTLE_AT: usize = 4_096;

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

/// Returns `(c - a).dot(b - a)` from the original coordinates. When the plain dot product is
/// within its rounding bound of zero, the products are summed exactly and the sum is rounded
/// once. Products must neither overflow nor underflow `f64`.
fn endpoint_dot(c: DVec2, a: DVec2, b: DVec2) -> f64 {
    let fast = (c - a).dot(b - a);
    let bound = 8.0 * f64::EPSILON * ((c.abs() + a.abs()).dot(b.abs() + a.abs()));
    if fast.abs() > bound {
        return fast;
    }
    let products = [(c.x, b.x), (-c.x, a.x), (-a.x, b.x), (a.x, a.x), (c.y, b.y), (-c.y, a.y), (-a.y, b.y), (a.y, a.y)];
    let mut expansion = [0.0f64; 16];
    let mut len = 0;
    for term in products.iter().flat_map(|&(x, y)| {
        let product = x * y;
        [x.mul_add(y, -product), product]
    }) {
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
    expansion[..len].iter().sum()
}

/// The angular wedge (start angle, counterclockwise sweep, radians) a triangle covers around a
/// texel center on its boundary. A negative sweep encodes a collapsed corner as
/// `-(3 * triangle + corner + 1)`; its endpoints are read from the mesh.
type Wedge = (f64, f64);

fn wedge_sweep(w: Wedge) -> f64 {
    if w.1 < 0.0 { f64::MIN_POSITIVE } else { w.1 }
}

fn collapsed_corner(wedge: Wedge, mesh: &Mesh, size: DVec2) -> Option<[DVec2; 3]> {
    if wedge.1 >= 0.0 {
        return None;
    }
    let key = (-wedge.1 - 1.0) as usize;
    let vertices = mesh.tri(key / 3)?;
    let k = key % 3;
    Some([
        mesh.uvs.get(vertices[k])?.as_dvec2() * size,
        mesh.uvs.get(vertices[(k + 1) % 3])?.as_dvec2() * size,
        mesh.uvs.get(vertices[(k + 2) % 3])?.as_dvec2() * size,
    ])
}

/// Orders the exact starting or ending rays of two collapsed corners in one angle cell.
fn collapsed_cmp(a: Wedge, b: Wedge, end: bool, corner: &impl Fn(Wedge) -> Option<[DVec2; 3]>) -> Option<std::cmp::Ordering> {
    if a.1 >= 0.0 || b.1 >= 0.0 || wedge_start(a.0) != wedge_start(b.0) {
        return None;
    }
    let ([v, aq, ar], [_, bq, br]) = (corner(a)?, corner(b)?);
    let endpoint = |q, r| if (orientation(v, q, r) > 0.0) == end { r } else { q };
    Some(orientation(v, endpoint(aq, ar), endpoint(bq, br)).partial_cmp(&0.0)?.reverse())
}

/// Tests collapsed corners with exact orientations and other wedges with angular tolerance.
/// A collapsed corner within the tolerance of a keyed wedge's boundary ray is compared with
/// that ray's exact line.
fn wedges_overlap_with(
    (a, ka): (Wedge, u64),
    (b, kb): (Wedge, u64),
    corner: &impl Fn(Wedge) -> Option<[DVec2; 3]>,
    lines: &impl Fn(u64) -> Option<[DVec2; 4]>,
) -> bool {
    let ordered = |v, q, r| if orientation(v, q, r) > 0.0 { (q, r) } else { (r, q) };
    if a.1 < 0.0
        && b.1 < 0.0
        && wedge_start(a.0) == wedge_start(b.0)
        && let (Some([v, aq, ar]), Some([_, bq, br])) = (corner(a), corner(b))
    {
        let ((a0, a1), (b0, b1)) = (ordered(v, aq, ar), ordered(v, bq, br));
        return orientation(v, a0, b1) > 0.0 && orientation(v, b0, a1) > 0.0;
    }
    let (collapsed, other, key) = if a.1 < 0.0 { (a, b, kb) } else { (b, a, ka) };
    if collapsed.1 < 0.0
        && other.1 > 0.0
        && let (Some([v, q, r]), Some([s0, s1, e0, e1])) = (corner(collapsed), lines(key))
    {
        let tau = std::f64::consts::TAU;
        let near = |to: f64| {
            let d = (wedge_start(collapsed.0) - wedge_start(to)).rem_euclid(tau);
            d.min(tau - d) <= WEDGE_TOLERANCE
        };
        let (near_start, near_end) = (near(other.0), near(other.0 + other.1));
        if near_start || near_end {
            let (c0, c1) = ordered(v, q, r);
            return (!near_start || orientation(s0, s1, c1) > 0.0) && (!near_end || orientation(e0, e1, c0) < 0.0);
        }
    }
    wedges_overlap((a.0, wedge_sweep(a)), (b.0, wedge_sweep(b)))
}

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
    let (start, sweep) = if corner_starts_at_q(v, q, r) { (a, from_a) } else { (b, from_b) };
    // A nonzero corner whose directions round to one angle gets a positive sweep marker.
    // The rasterizer replaces the marker with a reference to the corner's exact endpoints.
    if sweep == 0.0 && orientation(v, q, r) != 0.0 { (start, f64::MIN_POSITIVE) } else { (start, sweep) }
}

/// Returns whether [`corner_wedge`] starts the corner at `v` on its edge toward `q`.
fn corner_starts_at_q(v: DVec2, q: DVec2, r: DVec2) -> bool {
    let (a, b) = (angle(q - v), angle(r - v));
    let (from_a, from_b) = ((b - a).rem_euclid(std::f64::consts::TAU), (a - b).rem_euclid(std::f64::consts::TAU));
    if from_a == from_b { orientation(v, q, r) >= 0.0 } else { from_a < from_b }
}

/// The key of a boundary hit's wedge: `6 * triangle + part + 1`, where parts 0 to 2 are the
/// corners in the order of [`collapsed_corner`] and parts 3 to 5 are the edges opposite them.
/// Zero means no key.
fn wedge_key(t: u32, part: u32) -> u64 {
    6 * u64::from(t) + u64::from(part) + 1
}

/// The exact boundary rays of a keyed wedge as two lines through the texel center: a point
/// lies counterclockwise of the starting ray when `orientation(l[0], l[1], p) > 0`, and
/// clockwise of the ending ray when `orientation(l[2], l[3], p) < 0`.
fn wedge_lines(key: u64, mesh: &Mesh, size: DVec2) -> Option<[DVec2; 4]> {
    let key = key.checked_sub(1)?;
    let vertices = mesh.tri(usize::try_from(key / 6).ok()?)?;
    let part = (key % 6) as usize;
    let p = |k: usize| Some(mesh.uvs.get(vertices[k % 3])?.as_dvec2() * size);
    if part < 3 {
        let (v, q, r) = (p(part)?, p(part + 1)?, p(part + 2)?);
        let (s, e) = if corner_starts_at_q(v, q, r) { (q, r) } else { (r, q) };
        return Some([v, s, v, e]);
    }
    let (c, e0, e1) = (p(part)?, p(part + 1)?, p(part + 2)?);
    Some(if orientation(e0, e1, c) > 0.0 { [e0, e1, e1, e0] } else { [e1, e0, e0, e1] })
}

/// Returns whether wedges are equal with a sweep, share more than the tolerance, or one lies
/// strictly inside the other. Equal wedges of any positive sweep come from coincident corners
/// or edges. The interval conditions use exact sums of the angle components.
fn wedges_overlap(a: Wedge, b: Wedge) -> bool {
    a.1 > 0.0 && b.1 > 0.0 && (a == b || wedges_overlap_from(a, b) || wedges_overlap_from(b, a))
}

/// [`wedges_overlap`] with the angle difference taken from the first wedge's start.
fn wedges_overlap_from((a1, s1): Wedge, (a2, s2): Wedge) -> bool {
    let (a1, a2) = (wedge_start(a1), wedge_start(a2));
    let tau = std::f64::consts::TAU;
    let turn = if a2 < a1 { tau } else { 0.0 };
    let overlaps = |turn: f64| {
        let tol = WEDGE_TOLERANCE;
        (s1 > tol && s2 > tol && wedge_angle_sign([a2, -a1, turn, s2, -tol]).is_gt() && wedge_angle_sign([s1, -a2, a1, -turn, -tol]).is_gt())
            || (s2 > 0.0 && wedge_angle_sign([a2, -a1, turn, -tol]).is_gt() && wedge_angle_sign([s1, -a2, a1, -turn, -s2, -tol]).is_gt())
            || (s1 > 0.0 && wedge_angle_sign([a1, -a2, -turn, -tol]).is_gt() && wedge_angle_sign([a2, -a1, turn, s2, -s1, -tol]).is_gt())
    };
    overlaps(turn) || overlaps(turn - tau)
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
        let r = s.triangle_range(triangle_count);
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

/// The rows of a band of `texel_count` texels. The count can pass `u32::MAX`.
fn band_rows(texel_count: usize, width: u32) -> u32 {
    (texel_count / width as usize) as u32
}

/// Counts one triangle in the bands `b0` to `b1` with two writes, however many bands that is.
/// `marks` holds, modulo 2^`usize::BITS`, how much each band's count differs from the band before,
/// and has one entry more than there are bands.
fn mark_bands(marks: &mut [usize], b0: usize, b1: usize) {
    if let Some(first) = marks.get_mut(b0) {
        *first = first.wrapping_add(1);
    }
    if let Some(after) = marks.get_mut(b1 + 1) {
        *after = after.wrapping_sub(1);
    }
}

/// Turns the marks of [`mark_bands`] into the number of entries in all bands before each one.
fn marks_to_starts(marks: &mut [usize]) {
    let (mut count, mut total) = (0usize, 0usize);
    for slot in marks {
        count = count.wrapping_add(*slot);
        *slot = total;
        total = total.saturating_add(count);
    }
}

/// The overlap count and the shared-surface flag of two bands together.
fn merge_band_results(a: (u32, bool), b: (u32, bool)) -> (u32, bool) {
    (a.0.saturating_add(b.0), a.1 || b.1)
}

impl UvGBuffer {
    /// Rasterize the triangles of material `material` at `width × height`.
    ///
    /// Returns an error when `width` or `height` is 0 or above [`MAX_SIDE`], when
    /// `width × height` is above [`MAX_TEXELS`], when the triangles touch more than
    /// [`MAX_BAND_ENTRIES`] bands of 32 rows in all, or when the memory for the texels, the bands
    /// or their triangle lists cannot be reserved.
    pub fn new(mesh: &Mesh, material: usize, width: u32, height: u32) -> Result<UvGBuffer> {
        UvGBuffer::with_limits(mesh, material, width, height, GBufferLimits::default())
    }

    /// [`UvGBuffer::new`] with the size limits of the caller, for example for a wide strip or an
    /// atlas of many tiles.
    ///
    /// Returns an error when `width` or `height` is 0 or above `limits.max_side` or
    /// [`MAX_EXACT_SIDE`], when `width × height` is above `limits.max_texels`, when the triangles touch more than
    /// `limits.max_band_entries` bands of 32 rows in all, or when the memory for the texels, the
    /// bands or their triangle lists cannot be reserved.
    pub fn with_limits(mesh: &Mesh, material: usize, width: u32, height: u32, limits: GBufferLimits) -> Result<UvGBuffer> {
        let n = checked_texels(width, height, limits)?;
        let (w, h) = (width, height);
        // Reserved before the bands are listed, so a size past the memory fails without that work.
        let (mut tri, mut bary) = (reserved::<u32>(n)?, reserved::<[f32; 2]>(n)?);
        // UVs are scaled in `f64`, which holds the product of an `f32` and a side of up to
        // `MAX_EXACT_SIDE` exactly.
        let size = DVec2::new(f64::from(w), f64::from(h));
        let bands = h.div_ceil(BAND) as usize;
        let span = |t: usize| -> Option<(usize, usize)> {
            let [a, b, c] = mesh.tri(t)?;
            let (ua, ub, uc) = (mesh.uvs.get(a)?, mesh.uvs.get(b)?, mesh.uvs.get(c)?);
            let y0 = (f64::from(ua.y.min(ub.y).min(uc.y)) * size.y).floor().max(0.0) as i64;
            let y1 = (f64::from(ua.y.max(ub.y).max(uc.y)) * size.y).ceil().min(size.y) as i64;
            if y1 <= y0 || !ua.is_finite() || !ub.is_finite() || !uc.is_finite() {
                return None;
            }
            Some(((y0 / BAND as i64) as usize, ((y1 - 1).max(0) / BAND as i64) as usize))
        };
        let listed = last_listings(mesh, material)?;
        let triangles = || listed.iter().flat_map(Clone::clone);
        // The triangles of each band, in listing order, as one list: band `i` holds
        // `bins[start[i]..start[i + 1]]`. A counting pass sizes the list before it is reserved.
        let mut start = filled(bands + 1, 0usize)?;
        let mut entries = 0usize;
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            entries = entries.saturating_add(b1 + 1 - b0);
            if entries > limits.max_band_entries {
                return Err(GeomError::Invalid(format!("G-buffer triangles touch more than {} bands in all", limits.max_band_entries)));
            }
            mark_bands(&mut start, b0, b1);
        }
        marks_to_starts(&mut start);
        // The work for each band a triangle touches begins here, after the memory for it is reserved.
        let mut bins = filled(entries, 0u32)?;
        let mut next = filled(start.len(), 0usize)?;
        next.copy_from_slice(&start);
        for t in triangles() {
            let Some((b0, b1)) = span(t) else { continue };
            for k in next.iter_mut().take(b1 + 1).skip(b0) {
                if let Some(slot) = bins.get_mut(*k) {
                    *slot = t as u32;
                }
                *k += 1;
            }
        }
        tri.par_extend((0..n).into_par_iter().map(|_| NO_TRI));
        bary.par_extend((0..n).into_par_iter().map(|_| [0.0; 2]));
        // At most `n`, so it fits in `usize` on 32-bit targets too.
        let band_len = h.min(BAND) as usize * w as usize;
        let max_slack = largest_slack(size.max_element());
        let reach = 2.0 * max_slack;
        let (overlaps, shared_surfaces) = tri
            .par_chunks_mut(band_len)
            .zip(bary.par_chunks_mut(band_len))
            .enumerate()
            .map(|(bi, (tri, bary))| -> Result<(u32, bool)> {
                let band = match (start.get(bi), start.get(bi + 1)) {
                    (Some(&s), Some(&e)) => bins.get(s..e).unwrap_or(&[]),
                    _ => &[],
                };
                if band.is_empty() {
                    return Ok((0, false));
                }
                let row0 = bi as u32 * BAND;
                let rows = band_rows(tri.len(), w);
                let contact = filled(tri.len(), Contact::Interior)?;
                let mut texels = BandTexels { mesh, size, tri, bary, contact, wedges: Vec::new(), overlaps: 0, shared_surfaces: false };
                let (mut group, mut keys, mut scratch) = (Vec::new(), Vec::new(), Vec::new());
                let mut settle_at = SETTLE_AT;
                let corner = |wedge| collapsed_corner(wedge, mesh, size);
                let lines = |key| wedge_lines(key, mesh, size);
                for &t in band {
                    let Some(vertices @ [a, b, c]) = mesh.tri(t as usize) else { continue };
                    let (Some(&ua), Some(&ub), Some(&uc)) = (mesh.uvs.get(a), mesh.uvs.get(b), mesh.uvs.get(c)) else { continue };
                    let (qa, qb, qc) = (ua.as_dvec2() * size, ub.as_dvec2() * size, uc.as_dvec2() * size);
                    if !(qa.is_finite() && qb.is_finite() && qc.is_finite()) {
                        continue;
                    }
                    // The columns and rows whose centers lie within the slack of the triangle's
                    // box. A triangle between the centers has none.
                    let first = (qa.min(qb).min(qc) - 0.5 - reach).ceil().max(DVec2::ZERO);
                    let end = ((qa.max(qb).max(qc) - 0.5 + reach).floor() + 1.0).clamp(DVec2::ZERO, size);
                    let (x0, x1) = (first.x as u32, end.x as u32);
                    let (y0, y1) = ((first.y as u32).max(row0), (end.y as u32).min(row0 + rows));
                    if y0 >= y1 || x0 >= x1 {
                        continue;
                    }
                    let edges = [(qb, qc), (qc, qa), (qa, qb)];
                    let lengths = edges.map(|(a, b)| (b - a).length());
                    let longest_edge = lengths.into_iter().fold(0.0, f64::max);
                    let area = coverage_area([qa, qb, qc], longest_edge, max_slack);
                    if area == 0.0 {
                        continue;
                    }
                    // Each edge function is taken in full at the first texel center of the box and
                    // stepped from there along its gradient, so its rounding at the other centers
                    // is a few `f64` steps of the box's size rather than of the corners'
                    // coordinates. Each edge function is its distance times the edge's length. A
                    // texel center within 1e-6 texel of an edge, plus that rounding, counts as
                    // inside: both triangles that share the edge write it. The slack is at most
                    // 1e-3 of the triangle's smallest height, so a thin triangle is not widened.
                    let start = DVec2::new(f64::from(x0) + 0.5, f64::from(y0) + 0.5);
                    let seeds = edges.map(|(a, b)| edge_bounded(a, b, start));
                    let base = seeds.map(|(e, _)| e * area.signum());
                    // The plain seed's own error is carried into each stepped value's bound.
                    let seed_error = seeds.map(|(_, e)| e);
                    let step = edges.map(|(a, b)| DVec2::new(a.y - b.y, b.x - a.x) * area.signum());
                    let lowest = area.abs() / longest_edge;
                    let slack = max_slack.min(1e-3 * lowest);
                    let eps = lengths.map(|length| -slack * length);
                    let steps = EdgeSteps::new(base, step, seed_error, eps, DVec2::new(f64::from(x1 - x0), f64::from(y1 - y0)));
                    let inv = 1.0 / area.abs();
                    for y in y0..y1 {
                        let dy = f64::from(y - y0);
                        for x in x0 + steps.first_column(dy, x1 - x0)..x1 {
                            let d = DVec2::new(f64::from(x - x0), dy);
                            let values = [0, 1, 2].map(|i| steps.value(i, d));
                            // Outside an edge that does not rise to the right, the rest of the row
                            // is outside too.
                            let outside = |i: usize| values[i] < steps.outer[i];
                            if (0..3).any(|i| outside(i) && step[i].x <= 0.0) {
                                break;
                            }
                            if (0..3).any(outside) {
                                continue;
                            }
                            let center = start + d;
                            let hit = Hit { texel: (y - row0) as usize * w as usize + x as usize, triangle: t, vertices, center };
                            if (0..3).all(|i| values[i] > steps.inner[i]) {
                                texels.write_inside(hit, None, with_nonnegative_rest((values[1] * inv) as f32, (values[2] * inv) as f32))?;
                                continue;
                            }
                            // A stepped value is within a few rounding steps of its largest term.
                            // When that bound reaches the threshold, the edge is taken again at
                            // this center, so cancellation cannot erase its signed distance.
                            let exact = |i: usize| {
                                let (a, b) = edges[i];
                                edge_exact(a, b, center) * area.signum()
                            };
                            let stepped = [0, 1, 2].map(|i| {
                                let (w, bound) = steps.value_with_bound(i, d);
                                // From the threshold up to zero both the coverage and the sign
                                // that picks the segment test below depend on it.
                                if w >= eps[i] - bound && w <= bound { (exact(i), 0.0) } else { (w, bound) }
                            });
                            if (0..3).any(|i| stepped[i].0 < eps[i]) {
                                continue;
                            }
                            // A center on or outside an edge line counts only within the slack of
                            // the triangle's edges as segments, so the slack does not reach along
                            // an edge line past a thin tip.
                            if (0..3).any(|i| stepped[i].0 <= 0.0) {
                                // For a center that projects inside a segment, the distance is the
                                // edge value over the edge's length. Otherwise the nearest point of
                                // that segment is the closer corner.
                                let near = (0..3).any(|i| {
                                    let (a, b) = edges[i];
                                    // Each end is tested from its own corner, so a long edge does
                                    // not round away the side of the near corner.
                                    let (past_a, past_b) = ((center - a).dot(b - a) < 0.0, (center - b).dot(a - b) < 0.0);
                                    match (past_a, past_b) {
                                        (false, false) => stepped[i].0.abs() <= -eps[i],
                                        (true, _) => (center - a).length() <= slack,
                                        (false, true) => (center - b).length() <= slack,
                                    }
                                });
                                if !near {
                                    continue;
                                }
                            }
                            // A stored weight whose bound exceeds 1e-8 of the weight is taken again
                            // too, so it is within one `f32` step of the exact weight.
                            let [w1, w2] = [1, 2].map(|i| {
                                let (w, bound) = stepped[i];
                                if bound > 1e-8 * w.abs() { exact(i) } else { w }
                            });
                            let weights = |strict| hit_weights([w1 * inv, w2 * inv], strict, stepped[0].0 == 0.0, center, &edges, &lengths, &exact);
                            // A center on a triangle's boundary gets the wedge of directions the
                            // triangle covers around it. Triangles whose wedges at a center do not
                            // overlap (two sides of a shared edge, a fan around a shared corner)
                            // meet there without overlapping. Every other second write is an
                            // overlap, including stacked copies that touch only boundary centers
                            // and edges that merely cross. A texel counts once however many
                            // triangles write it. The inside test above takes centers within its
                            // tolerance. The exact edge signs classify a center strictly inside the
                            // triangle as an interior hit. A center outside it writes the texel only
                            // when no geometric hit has written it, and never counts as an overlap.
                            // A stepped value whose error bound reaches zero was taken exactly
                            // above, so the sign of each stepped value is the exact sign.
                            let side = stepped.map(|(v, _)| v);
                            if side.iter().any(|v| *v < 0.0) {
                                texels.write_outside(hit, || weights(false));
                                continue;
                            }
                            let indexed_corner = |v, q, r, k: u32| {
                                let wedge = corner_wedge(v, q, r);
                                if wedge.1 == f64::MIN_POSITIVE { (wedge.0, -(3.0 * f64::from(t) + f64::from(k) + 1.0)) } else { wedge }
                            };
                            let wedge = match side.map(|v| v <= 0.0) {
                                [false, false, false] => None,
                                [true, false, false] => Some((edge_wedge(qb, qc, qa), wedge_key(t, 3))),
                                [false, true, false] => Some((edge_wedge(qc, qa, qb), wedge_key(t, 4))),
                                [false, false, true] => Some((edge_wedge(qa, qb, qc), wedge_key(t, 5))),
                                [true, true, false] => Some((indexed_corner(qc, qa, qb, 2), wedge_key(t, 2))),
                                [true, false, true] => Some((indexed_corner(qb, qc, qa, 1), wedge_key(t, 1))),
                                _ => Some((indexed_corner(qa, qb, qc, 0), wedge_key(t, 0))),
                            };
                            texels.write_inside(hit, wedge, weights(true))?;
                        }
                    }
                    if texels.wedges.len() >= settle_at {
                        // Texels whose wedges already overlap drop them, so stacked copies do
                        // not keep a wedge per copy.
                        let settled = settle_with(&mut texels.wedges, &mut texels.contact, &mut group, &mut keys, &mut scratch, &corner, &lines)?;
                        texels.overlaps = texels.overlaps.saturating_add(settled);
                        settle_at = texels.wedges.len().saturating_mul(2).max(SETTLE_AT);
                    }
                }
                // Each texel still in the Boundary state counts once when two of its wedges
                // overlap. Each texel's wedges are checked in one sorted order, so the count is
                // exact and does not depend on the triangle order.
                let settled = settle_with(&mut texels.wedges, &mut texels.contact, &mut group, &mut keys, &mut scratch, &corner, &lines)?;
                texels.overlaps = texels.overlaps.saturating_add(settled);
                Ok((texels.overlaps, texels.shared_surfaces || texels.overlaps > 0))
            })
            .try_reduce(|| (0u32, false), |a, b| Ok(merge_band_results(a, b)))?;
        Ok(UvGBuffer { width: w, height: h, tri, bary, overlaps, shared_surfaces })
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
    ///
    /// The buffer holds triangle numbers and weights, and `mesh` supplies the values. Positions,
    /// normals and tangents can change in between. Build the buffer again after the UVs, the
    /// triangles of the material, or the order of triangles or of their corners change, as
    /// [`auto_unwrap`](crate::unwrap::auto_unwrap) changes the UVs.
    pub fn surface(&self, mesh: &Mesh, i: usize) -> Option<Surface> {
        let t = *self.tri.get(i)?;
        if t == NO_TRI {
            return None;
        }
        let [b1, b2] = *self.bary.get(i)?;
        surface_at(mesh, t, b1, b2)
    }
}

/// `x + y + z` per component with the TwoSum errors of both additions added back.
fn compensated_sum(x: DVec3, y: DVec3, z: DVec3) -> DVec3 {
    let two_sum = |a: DVec3, b: DVec3| {
        let s = a + b;
        let v = s - a;
        (s, (a - (s - v)) + (b - v))
    };
    let (s1, e1) = two_sum(x, y);
    let (s2, e2) = two_sum(s1, z);
    s2 + (e1 + e2)
}

/// Interpolate triangle `t` at barycentrics (weights of vertices 1 and 2).
pub fn surface_at(mesh: &Mesh, t: u32, b1: f32, b2: f32) -> Option<Surface> {
    let [a, b, c] = mesh.tri(t as usize)?;
    let b0 = 1.0 - b1 - b2;
    // Positions are interpolated in `f64` with the same three `f32` weights, and the weighted sum
    // is divided by the weights' sum, which rounding in `f32` can move off one. A weight the
    // rasterizer took as zero stays zero and each product is exact, so finite corners and
    // nonnegative weights give a finite position.
    // The three products are exact in `f64` and are added with TwoSum compensation, so a small
    // contribution between two that cancel is kept in any vertex order.
    let w = DVec3::new(f64::from(b0), f64::from(b1), f64::from(b2));
    let weighted =
        compensated_sum(mesh.positions.get(a)?.as_dvec3() * w.x, mesh.positions.get(b)?.as_dvec3() * w.y, mesh.positions.get(c)?.as_dvec3() * w.z);
    let sum = w.element_sum();
    let pos = if sum != 0.0 { weighted / sum } else { weighted }.as_vec3();
    // The shading normal is summed and normalized in `f64`, so a large finite normal whose `f32`
    // squared length overflows is still normalized. Normals that cancel fall back to +Y.
    let raw64 = mesh.normals.get(a)?.as_dvec3() * w.x + mesh.normals.get(b)?.as_dvec3() * w.y + mesh.normals.get(c)?.as_dvec3() * w.z;
    let (nrm, raw_nrm) = raw64.try_normalize().map_or((Vec3::Y, DVec3::Y), |n| (n.as_vec3(), raw64));
    // In `f64` the edges between any two finite `f32` positions and their cross product neither
    // overflow nor round to zero.
    let (pa, pb, pc) = (mesh.positions.get(a)?.as_dvec3(), mesh.positions.get(b)?.as_dvec3(), mesh.positions.get(c)?.as_dvec3());
    // Each component of (pb - pa) × (pc - pa) is an edge function of one coordinate plane. When
    // the edge vectors are exact in `f64`, the plain component is kept if it exceeds 1e-7 of its
    // two products, so its relative error stays under 1e-8. Otherwise `edge` takes it exactly, so
    // nearly cancelling products neither flip the face nor tilt it.
    let (d1, d2) = (pb - pa, pc - pa);
    // Knuth's TwoSum error of `q - pa`, zero exactly when the difference is exact.
    let error = |q: DVec3, s: DVec3| {
        let v = s - q;
        (q - (s - v)) + (-pa - v)
    };
    let (e1, e2) = (error(pb, d1), error(pc, d2));
    let plane = |i: usize, j: usize| {
        let exact = e1[i] == 0.0 && e1[j] == 0.0 && e2[i] == 0.0 && e2[j] == 0.0;
        let (t1, t2) = (d1[i] * d2[j], d1[j] * d2[i]);
        let fast = t1 - t2;
        // Two products of exact differences that are equal with equal rounding errors make an
        // exactly zero component.
        let zero = t1 == t2 && d1[i].mul_add(d2[j], -t1) == d1[j].mul_add(d2[i], -t2);
        if exact && (fast.abs() > 1e-7 * (t1.abs() + t2.abs()) || zero) {
            fast
        } else {
            edge(DVec2::new(pa[i], pa[j]), DVec2::new(pb[i], pb[j]), DVec2::new(pc[i], pc[j]))
        }
    };
    let cross = DVec3::new(plane(1, 2), plane(2, 0), plane(0, 1));
    let geo_nrm = cross.try_normalize().map_or(nrm, |n| n.as_vec3());
    let tan = *mesh.tangents.get(a)? * b0 + *mesh.tangents.get(b)? * b1 + *mesh.tangents.get(c)? * b2;
    let uv3 = |v: Vec2| DVec3::new(f64::from(v.x), f64::from(v.y), 0.0);
    let uv = compensated_sum(uv3(*mesh.uvs.get(a)?) * w.x, uv3(*mesh.uvs.get(b)?) * w.y, uv3(*mesh.uvs.get(c)?) * w.z);
    let uv = if sum != 0.0 { uv / sum } else { uv };
    let uv = Vec2::new(uv.x as f32, uv.y as f32);
    // Take the tangent component perpendicular to the returned normal.
    let tan3 = tan.truncate();
    // n × (t × r) in f64, with r the interpolated normal before its `f32` normalization, is zero for
    // a tangent parallel to r and keeps a small perpendicular part without the cancellation of
    // t - n (n · t). The outer cross makes the result perpendicular to the returned normal n.
    let t64 = tan3.as_dvec3();
    let rej = nrm.as_dvec3().cross(t64.cross(raw_nrm));
    let tdir = rej.try_normalize().map(|d| d.as_vec3());
    let tdir = tdir.unwrap_or_else(|| nrm.any_orthonormal_vector());
    let w = mesh.tangents.get(a).map(|t| if t.w < 0.0 { -1.0 } else { 1.0 }).unwrap_or(1.0);
    Some(Surface { pos, nrm, geo_nrm, tangent: tdir.extend(w), uv, tri: t })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SubMesh, primitives};

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn band_rows_accepts_more_than_u32_max_texels() {
        let width = (1 << 27) + 1;
        assert_eq!(band_rows(32 * width as usize, width), 32);
    }

    #[test]
    fn merged_band_overlap_count_stops_at_u32_max() {
        assert_eq!(merge_band_results((u32::MAX - 1, false), (2, true)), (u32::MAX, true));
    }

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

    /// A one-triangle mesh whose UVs are set to `uvs` after it is built.
    /// A mesh with these UVs, which can be beyond [`crate::MAX_UV`].
    fn mesh_with_wide_uvs(uvs: Vec<Vec2>, indices: Vec<u32>) -> Mesh {
        let positions = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z].into_iter().cycle().take(uvs.len()).collect();
        let mut m = Mesh::from_parts(positions, None, vec![Vec2::ZERO; uvs.len()], indices, "m").unwrap();
        m.uvs = uvs;
        m
    }

    fn mesh_with_uvs(uvs: [[f32; 2]; 3]) -> Mesh {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![Vec2::ZERO, Vec2::X, Vec2::Y], vec![0, 1, 2], "m").unwrap();
        m.uvs = uvs.map(Vec2::from).to_vec();
        m
    }

    #[test]
    fn edge_tolerance_is_a_texel_distance_for_far_corners() {
        for m in [1_048_576.0_f32, 1e15, 1.25e17, 1e30] {
            // Covers u + v <= 0: no texel center of an 8 x 8 buffer is inside it.
            let g = UvGBuffer::new(&mesh_with_uvs([[-m, -m], [m, -m], [-m, m]]), 0, 8, 8).unwrap();
            assert_eq!(g.covered_count(), 0, "{m}");
            // The mirrored triangle covers u + v >= 0, which is every texel center.
            let g = UvGBuffer::new(&mesh_with_uvs([[m, m], [-m, m], [m, -m]]), 0, 8, 8).unwrap();
            assert_eq!(g.covered_count(), 64, "{m}");
            assert!(g.bary.iter().all(|[b1, b2]| (0.0..=1.0).contains(b1) && (0.0..=1.0).contains(b2)), "{m}: {:?}", g.bary);
        }
        // A sliver 0.0125 texel high, 2e14 texels wide: rounding at those coordinates does not
        // widen it to the texel centers at y = 0.5.
        let g = UvGBuffer::new(&mesh_with_uvs([[-1e14, 0.0], [1e14, 0.0], [0.0, 0.0125]]), 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 0);
    }

    #[test]
    fn stepped_edge_values_that_lose_the_distance_are_taken_again() {
        // Stepping from the box's first center rounds the first-to-second edge value at texel
        // (32, 32) to zero, although that center is far outside this sliver.
        let (lo, hi) = (2.0_f32.powi(-70), 2.0_f32.powi(60));
        let g = UvGBuffer::new(&mesh_with_uvs([[0.0, lo], [hi, hi], [0.0, 2.0 * lo]]), 0, 64, 64).unwrap();
        assert!(!g.covered(32 * 64 + 32));
        assert_eq!(g.covered_count(), 0);
    }

    #[test]
    fn surface_face_normal_of_corners_whose_differences_overflow_f32() {
        // pb - pa is 6e38, past f32::MAX: the face normal is still +Z, not the +X shading normal.
        let m = Mesh {
            positions: vec![Vec3::new(-3e38, 0.0, 0.0), Vec3::new(3e38, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            normals: vec![Vec3::X; 3],
            tangents: vec![Vec4::new(0.0, 1.0, 0.0, 1.0); 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // A triangle a few subnormal steps wide keeps its face normal too.
        let tiny = f32::from_bits(1);
        let m = Mesh { positions: vec![Vec3::ZERO, Vec3::X * tiny, Vec3::Y * tiny], ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // Nearly collinear corners whose cross products cancel to a few units keep the +Z winding.
        let (b, c) = (2f32.powi(36), 2f32.powi(50));
        let positions = vec![Vec3::new(1.0, 9.0 + 2f32.powi(-20), 0.0), Vec3::new(b, 9.0 * b, 0.0), Vec3::new(c, 9.0 * c, 0.0)];
        let m = Mesh { positions, ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::Z).length() < 1e-6, "{}", surface.geo_nrm);
        // Cancelling products keep the magnitude of each component: the normal is (1, -1, 1) / √3.
        let (big, d) = (2f32.powi(31), 401.0 * 2f32.powi(-23));
        let m = Mesh { positions: vec![Vec3::new(big, big, 0.0), Vec3::new(2.0 * big, 2.0 * big, 0.0), Vec3::new(1.0, 1.0 + d, d)], ..m };
        let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((surface.geo_nrm - Vec3::new(1.0, -1.0, 1.0).normalize()).length() < 1e-6, "{}", surface.geo_nrm);
    }

    #[test]
    fn surface_tangent_is_perpendicular_to_the_interpolated_normal() {
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z, Vec3::X, Vec3::X],
            tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0), Vec4::new(0.0, 1.0, 0.0, 1.0)],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        assert!((t.length() - 1.0).abs() < 1e-6, "{t}");
        // A tangent parallel to the normal falls back to some perpendicular direction.
        let m = Mesh { tangents: vec![Vec4::new(0.0, 0.0, 1.0, 1.0); 3], normals: vec![Vec3::Z; 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "{t}");
        // Swapped corner frames interpolate to a tangent parallel to the normal with a rounding residual.
        let m = Mesh {
            normals: vec![Vec3::X, Vec3::Y, Vec3::Y],
            tangents: vec![Vec4::new(0.0, 1.0, 0.0, 1.0), Vec4::new(1.0, 0.0, 0.0, 1.0), Vec4::new(1.0, 0.0, 0.0, 1.0)],
            ..m
        };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        // A tangent nearly parallel to the normal keeps the direction of its small perpendicular part.
        let m = Mesh { normals: vec![Vec3::Z; 3], tangents: vec![Vec4::new(1e-5, 0.0, 0.6, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((s.tangent.truncate() - Vec3::X).length() < 1e-6, "{}", s.tangent);
        let m = Mesh { tangents: vec![Vec4::new(5e-7, 0.0, 1.0, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert!((s.tangent.truncate() - Vec3::X).length() < 1e-6, "{}", s.tangent);
        let m = Mesh { normals: vec![Vec3::new(0.6, 0.8, 0.0); 3], tangents: vec![Vec4::new(0.6, 0.8, 2e-6, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        let m = Mesh { normals: vec![Vec3::new(1.0, 1e-7, 0.0); 3], tangents: vec![Vec4::new(1.0, 1e-7, 2e-12, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t.length() - 1.0).abs() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        assert!((t - Vec3::Z).length() < 1e-6, "{t}");
        let m = Mesh { normals: vec![Vec3::new(0.4639038, 0.5336603, 0.0); 3], tangents: vec![Vec4::new(0.4639038, 0.5336603, 2e-12, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        let t = s.tangent.truncate();
        assert!(s.nrm.dot(t).abs() < 1e-6 && (t - Vec3::Z).length() < 1e-6, "nrm {} tangent {}", s.nrm, t);
        // Opposing normals cancel: the tangent is projected against the +Y fallback normal.
        let m = Mesh { normals: vec![Vec3::X, Vec3::NEG_X, Vec3::NEG_X], tangents: vec![Vec4::new(0.0, 0.0, 1.0, 1.0); 3], ..m };
        let s = surface_at(&m, 0, 0.5, 0.0).unwrap();
        assert_eq!(s.nrm, Vec3::Y);
        assert!((s.tangent.truncate() - Vec3::Z).length() < 1e-6, "{}", s.tangent);
    }

    #[test]
    fn uvs_scaled_without_f32_rounding_keep_an_edge_texel() {
        // The center of texel (63, 63) of a 127 × 127 buffer lies on the edge u + v = 1. Scaling the
        // corners in `f32` moved that edge about 2.7e-6 texel inward, past the 1e-6 texel slack.
        let q = 30_001.0 / 262_144.0;
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            uvs: vec![Vec2::ZERO, Vec2::new(q, 1.0 - q), Vec2::new(1.0 - q, q)],
            indices: vec![0, 1, 2],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 3 }],
            ..Mesh::default()
        };
        let g = UvGBuffer::new(&m, 0, 127, 127).unwrap();
        assert!(g.covered(63 * 127 + 63));
        // Collinear UVs far apart have an area of exactly zero and cover nothing.
        let s = [-0.1f32, -1e15, 1e15];
        let m = Mesh { uvs: s.iter().map(|&s| Vec2::splat(s)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 7, 7).unwrap();
        assert_eq!(g.covered_count(), 0);
        // A sliver far longer than the box keeps an exact weight at a center its edges step to.
        let corners = [(16.5, 0.5 - 2f32.powi(-25)), (0.0, -(2f32.powi(23))), (16.5, 0.5 + 2f32.powi(-24))];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 64.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 64, 1).unwrap();
        assert!(g.covered(16));
        assert!((g.bary[16][1] - 1.0 / 3.0).abs() < 1e-5, "{:?}", g.bary[16]);
        // A center a quarter texel past a thin tip, though within the slack of both edge lines,
        // is not covered.
        let corners = [(0.75, 0.5), (512.75, 0.5 + 1.0 / 2048.0), (512.75, 0.5 - 1.0 / 2048.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 1024.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 1024, 1).unwrap();
        assert!(!g.covered(0));
        assert!(g.covered(1));
        // The same with one edge along the row of centers, which lie exactly on its line.
        let corners = [(0.75, 0.5), (512.75, 0.5), (512.75, 0.5 - 1.0 / 1024.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 1024.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 1024, 1).unwrap();
        assert!(!g.covered(0));
        assert!(g.covered(1));
        // A center on an edge whose corners lie far outside the buffer is covered.
        let big = 2f32.powi(54);
        let m = Mesh { uvs: vec![Vec2::new(-big, 0.25), Vec2::new(big, 0.25), Vec2::new(0.5, 0.75)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 2).unwrap();
        assert!(g.covered(0));
        // A center a quarter texel past the tip of long edges is not covered.
        let m = Mesh { uvs: vec![Vec2::new(0.25, 0.5), Vec2::new(-big, 0.75), Vec2::new(-big, 0.25)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(!g.covered(0));
        // The same where a stepped edge value rounds from just outside to inside.
        let (b52, b49) = (2f32.powi(52), 2f32.powi(49));
        let uvs = [(1.4375, 5.3125), (-b52, -3.0 * b52), (-b49, -3.0 * b49)];
        let m = Mesh { uvs: uvs.iter().map(|&(x, y)| Vec2::new(x, y) / 128.0).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 128, 128).unwrap();
        assert!(!g.covered(5 * 128 + 1));
        // A later triangle 2^-23 texel away, within the slack, does not replace a strict hit.
        let (lo, hi) = (0.5 + 2f32.powi(-23), 0.5 + 2f32.powi(-23) + 2f32.powi(-12));
        let uvs = [(0.0, 0.0), (8.0, 0.0), (0.0, 1.0), (-1.0, lo), (5.0, lo), (2.0, hi)];
        let m = Mesh {
            uvs: uvs.iter().map(|&(x, y)| Vec2::new(x / 4.0, y)).collect(),
            indices: vec![0, 1, 2, 3, 4, 5],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 6 }],
            positions: vec![Vec3::ZERO; 6],
            ..m
        };
        let g = UvGBuffer::new(&m, 0, 4, 1).unwrap();
        assert_eq!(&g.tri[..], &[0, 0, 0, 0]);
        let m = Mesh {
            indices: vec![0, 1, 2],
            submeshes: vec![crate::SubMesh { name: "m".into(), material: 0, start: 0, count: 3 }],
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            ..m
        };
        // A center exactly on a long edge far outside the buffer keeps a zero weight.
        let corners = [(-3e9, -3_000_005_632.0), (3e9, 2_999_994_368.0), (5632.0, 1.0 / 512.0)];
        let m = Mesh { uvs: corners.iter().map(|&(x, y)| Vec2::new(x / 8192.0, y)).collect(), ..m };
        let g = UvGBuffer::new(&m, 0, 8192, 1).unwrap();
        assert!(g.covered(5632));
        assert!(g.bary[5632][1].abs() < 1e-7, "{:?}", g.bary[5632]);
        let (a, b, p) = (DVec2::splat(f64::from(-0.1f32) * 7.0), DVec2::splat(f64::from(-1e15f32) * 7.0), DVec2::splat(f64::from(1e15f32) * 7.0));
        assert_eq!(edge(a, b, p), 0.0);
    }

    #[test]
    fn overlapping_and_degenerate_triangles() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.5, 0.5)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv, vec![0, 1, 2, 0, 1, 2, 0, 3, 3], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 16, 16).unwrap();
        assert!(g.overlaps > 0);
        assert!(g.covered_count() > 0);
    }

    /// A mesh of triangles with one vertex per entry of `uvs`.
    fn layout(uvs: &[Vec2], indices: Vec<u32>) -> Mesh {
        let positions = (0..uvs.len()).map(|i| Vec3::new(i as f32, (i * i) as f32, 0.0)).collect();
        Mesh::from_parts(positions, None, uvs.to_vec(), indices, "m").unwrap()
    }

    #[test]
    fn neighbors_with_an_indexed_edge_through_texel_centers_share_no_surface() {
        // An 8×8 grid of quads at 512 texels: each quad's diagonal runs through 64 texel centers.
        let g = UvGBuffer::new(&primitives::plane(1.0, 8), 0, 512, 512).unwrap();
        assert_eq!(g.covered_count(), 512 * 512);
        assert_eq!(g.overlaps, 0);
        assert!(!g.shared_surfaces);
        // A second part over the same UVs is another surface.
        let mut stacked = primitives::plane(1.0, 8);
        stacked.append(&primitives::plane(1.0, 8)).unwrap();
        let count = stacked.indices.len() as u32;
        stacked.submeshes = vec![SubMesh { name: "m".into(), material: 0, start: 0, count }];
        let g = UvGBuffer::new(&stacked, 0, 64, 64).unwrap();
        assert!(g.shared_surfaces && g.overlaps == 64 * 64, "{}", g.overlaps);
    }

    #[test]
    fn parts_that_only_touch_at_a_texel_center_are_shared_surfaces_without_an_overlap() {
        let (a, b, c, d) = (Vec2::ZERO, Vec2::ONE, Vec2::Y, Vec2::X);
        // The diagonal from `a` to `b` runs through the texel centers. Moved by 1e-7 of the
        // width, the centers lie within the inside test's tolerance of it.
        for shift in [0.0, 1e-7_f32] {
            let (a, b) = (a + Vec2::X * shift, b + Vec2::X * shift);
            for indices in [vec![0, 1, 2, 0, 3, 1], vec![0, 3, 1, 0, 1, 2]] {
                let g = UvGBuffer::new(&layout(&[a, b, c, d], indices.clone()), 0, 8, 8).unwrap();
                assert!(!g.shared_surfaces && g.overlaps == 0, "indexed, {shift}, {indices:?}");
            }
            for indices in [vec![0, 1, 2, 4, 3, 5], vec![4, 3, 5, 0, 1, 2]] {
                let g = UvGBuffer::new(&layout(&[a, b, c, d, a, b], indices.clone()), 0, 8, 8).unwrap();
                assert!(g.shared_surfaces && g.overlaps == 0, "split, {shift}, {indices:?}");
            }
        }
        // Apart from each other the two parts share nothing.
        let gap = Vec2::new(0.1, -0.1);
        let g = UvGBuffer::new(&layout(&[a, b, c, d, a + gap, b + gap], vec![0, 1, 2, 4, 3, 5]), 0, 8, 8).unwrap();
        assert!(!g.shared_surfaces);
    }

    #[test]
    fn a_corner_at_a_texel_center_joins_only_the_triangles_that_index_it() {
        // Two opposite triangles touch at the center of the middle texel.
        let middle = Vec2::splat(0.5);
        let ends = [Vec2::new(0.1, 0.3), Vec2::new(0.1, 0.7), Vec2::new(0.9, 0.3), Vec2::new(0.9, 0.7)];
        let uvs = [middle, ends[0], ends[1], ends[2], ends[3], middle];
        let indexed = UvGBuffer::new(&layout(&uvs, vec![0, 1, 2, 0, 3, 4]), 0, 9, 9).unwrap();
        assert!(indexed.covered(4 * 9 + 4) && !indexed.shared_surfaces && indexed.overlaps == 0);
        let split = UvGBuffer::new(&layout(&uvs, vec![0, 1, 2, 5, 3, 4]), 0, 9, 9).unwrap();
        assert!(split.shared_surfaces && split.overlaps == 0);
    }

    #[test]
    fn every_texel_of_a_large_triangle_matches_its_own_edge_functions() {
        let corners = [Vec2::new(0.013, 0.021), Vec2::new(0.97, 0.33), Vec2::new(0.41, 0.985)];
        // Mirrored and turned, every edge rises and falls along the rows in turn. A triangle
        // that reaches past the buffer starts its rows at the border.
        for (scale, offset) in
            [(Vec2::ONE, Vec2::ZERO), (Vec2::new(-1.0, 1.0), Vec2::X), (Vec2::new(1.0, -1.0), Vec2::Y), (Vec2::splat(3.0), Vec2::splat(-0.8))]
        {
            for order in [[0, 1, 2], [2, 0, 1], [0, 2, 1]] {
                let uvs = order.map(|k| corners[k] * scale + offset);
                let g = UvGBuffer::new(&layout(&uvs, vec![0, 1, 2]), 0, 200, 160).unwrap();
                let q = uvs.map(|uv| uv.as_dvec2() * DVec2::new(200.0, 160.0));
                let area = edge_exact(q[0], q[1], q[2]);
                let mut inside = 0;
                for i in 0..200 * 160 {
                    let p = DVec2::new((i % 200) as f64 + 0.5, (i / 200) as f64 + 0.5);
                    let b = [(q[1], q[2]), (q[2], q[0]), (q[0], q[1])].map(|(a, b)| edge_exact(a, b, p) / area);
                    assert_eq!(g.covered(i), b.iter().all(|b| *b >= 0.0), "{p}: {b:?}");
                    if g.covered(i) {
                        inside += 1;
                        let [b1, b2] = g.bary[i].map(f64::from);
                        assert!((b1 - b[1]).abs() < 2e-7 && (b2 - b[2]).abs() < 2e-7, "{p}: {b1} {b2} {b:?}");
                    }
                }
                assert!(inside > 5_000, "{inside}");
            }
        }
    }

    #[test]
    fn skipped_columns_hold_no_center_inside() {
        // The rows start far left of the triangle, whose left edge rises to the right.
        let step = [DVec2::new(1.0, -0.25), DVec2::new(-0.5, 0.0), DVec2::new(0.0, 1.0)];
        let steps = EdgeSteps::new([-700.0, 600.0, 1.0], step, [0.0; 3], [-1e-6; 3], DVec2::new(1000.0, 10.0));
        for dy in [0.0, 4.0, 9.0] {
            let first = steps.first_column(dy, 1000);
            let inside = (0..1000).find(|&x| (0..3).all(|i| steps.value(i, DVec2::new(f64::from(x), dy)) >= steps.outer[i])).unwrap();
            assert!(first <= inside && inside - first <= 2, "{first} {inside}");
        }
        // A row without a center inside is skipped whole, and a short row is not skipped.
        assert_eq!(steps.first_column(0.0, 300), 300);
        assert_eq!(steps.first_column(0.0, 20), 0);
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
        // Each triangle on its own still takes the eight centers on the diagonal.
        for indices in [vec![0, 1, 2], vec![0, 3, 1]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
            assert!((0..8).all(|k| g.covered(k * 8 + k)), "{:?}", g.tri);
            assert_eq!(g.covered_count(), 36);
        }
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
    fn stacked_corners_whose_edge_angles_round_together_overlap() {
        // The corner at the only center has a nonzero exact area, but its two edge directions
        // round to the same angle.
        let uv = vec![Vec2::splat(0.5), Vec2::new(2f32.powi(60), 2f32.powi(61)), Vec2::new(2f32.powi(61), 2f32.powi(62))];
        let m = mesh_with_wide_uvs(uv, vec![0, 1, 2, 0, 1, 2]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 1));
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
    fn a_triangle_far_smaller_than_a_texel_covers_the_center_it_holds() {
        // Twice the area is 9·d² texels, about 1.3e-13 and 3.2e-14, and the center is the centroid.
        for d in [2.0f32.powi(-23), 2.0f32.powi(-24)] {
            let corners = [Vec2::splat(0.5 - d), Vec2::new(0.5 + 2.0 * d, 0.5 - d), Vec2::new(0.5 - d, 0.5 + 2.0 * d)];
            for (indices, overlaps) in [(vec![0, 1, 2], 0), (vec![0, 2, 1], 0), (vec![0, 1, 2, 0, 1, 2], 1)] {
                let g = UvGBuffer::new(&mesh_with_wide_uvs(corners.to_vec(), indices.clone()), 0, 1, 1).unwrap();
                assert_eq!((g.covered_count(), g.overlaps), (1, overlaps), "{d:e} {indices:?}");
                assert!(g.bary[0].iter().all(|w| (w - 1.0 / 3.0).abs() < 1e-6), "{d:e} {indices:?}: {:?}", g.bary[0]);
            }
            // Moved off the center, the same triangle covers nothing.
            let moved = corners.map(|uv| uv + Vec2::X * 0.25);
            let g = UvGBuffer::new(&mesh_with_wide_uvs(moved.to_vec(), vec![0, 1, 2]), 0, 1, 1).unwrap();
            assert_eq!(g.covered_count(), 0, "{d:e}");
        }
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
    fn tolerance_only_hits_use_the_last_listed_triangle() {
        let d = 2.0f32.powi(-23);
        let uv = [Vec2::new(0.0, 0.5 + d), Vec2::new(1.0, 0.5 + d), Vec2::new(0.5, 1.0)].repeat(2);
        let mut m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!(g.tri[0], 1);
        assert_eq!(g.overlaps, 0);
        let (a, b) = (SubMesh { start: 0, count: 3, ..m.submeshes[0].clone() }, SubMesh { start: 3, count: 3, ..m.submeshes[0].clone() });
        m.submeshes = vec![b, a];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!(g.tri[0], 0);
        assert_eq!(g.overlaps, 0);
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
                assert!(meet(&[(0.5, 0.1), (1.0, 0.1), stored]));
                assert!(!meet(&[(0.5, 0.1), (1.0, 0.1), stored, incoming]));
            }
            assert!(!wedges_overlap(wide, (start + 0.5 - 3e-8, 6e-8)));
            assert!(!wedges_overlap(wide, (start, 6e-8)));
        }
    }

    #[test]
    fn slivers_with_near_equal_starts_do_not_hide_a_wider_wedge() {
        for start in [std::f64::consts::PI, std::f64::consts::TAU - 0.1] {
            let held = [(0.5, 0.1), (1.0, 0.1), (start, 6e-8), (start, 0.5)];
            assert!(meet(&held));
            assert!(!meet(&[&held[..], &[(start + 0.2, 0.1)]].concat()));
            assert!(meet(&[&held[..], &[(start + 0.55, 0.02)]].concat()));
        }
    }

    /// [`wedges_meet`] for tests, which reserve little memory.
    fn meet(wedges: &[Wedge]) -> bool {
        wedges_meet(wedges, &mut Vec::new()).unwrap()
    }

    #[test]
    fn wedge_angle_filter_agrees_with_exact_sums_near_cancellation() {
        use std::cmp::Ordering::{Equal, Greater};

        let (pi, eps) = (std::f64::consts::PI, f64::EPSILON);
        let cases = [
            ([pi, -pi, WEDGE_TOLERANCE, 0.0, 0.0, 0.0], Some(Greater), Greater),
            ([1.0, -1.0, 32.0 * eps, 0.0, 0.0, 0.0], Some(Greater), Greater),
            ([1.0, -1.0, eps, 0.0, 0.0, 0.0], None, Greater),
            ([1.0, eps / 2.0, -1.0, 0.0, 0.0, 0.0], None, Greater),
            ([1.0, eps / 2.0, -1.0, -eps / 4.0, 0.0, 0.0], None, Greater),
            ([1.0, eps, -1.0, -eps, 0.0, 0.0], None, Equal),
            ([pi, -pi, 0.0, 0.0, 0.0, 0.0], None, Equal),
        ];
        for (terms, fast, exact) in cases {
            for (mut terms, fast, exact) in [(terms, fast, exact), (terms.map(|term| -term), fast.map(|sign| sign.reverse()), exact.reverse())] {
                for _ in 0..terms.len() {
                    assert_eq!(wedge_angle_sign_fast(terms), fast, "{terms:?}");
                    assert_eq!(wedge_angle_sign_exact(terms), exact, "{terms:?}");
                    assert_eq!(wedge_angle_sign(terms), wedge_angle_sign_exact(terms), "{terms:?}");
                    terms.rotate_left(1);
                }
            }
        }
    }

    #[test]
    fn settling_two_wedge_groups_does_not_allocate_working_space() {
        let pi = std::f64::consts::PI;
        let mut wedges = vec![(0, (0.0, pi), 0), (0, (pi, pi), 0), (1, (0.0, pi), 0), (1, (0.0, pi), 0)];
        let mut contact = [Contact::Boundary; 2];
        let (mut group, mut scratch) = (Vec::new(), Vec::new());
        assert_eq!(settle(&mut wedges, &mut contact, &mut group, &mut scratch).unwrap(), 1);
        assert_eq!(contact, [Contact::Boundary, Contact::Counted]);
        assert!(wedges.iter().all(|&(i, _, _)| i == 0));
        assert_eq!((group.capacity(), scratch.capacity()), (0, 0));
    }

    #[test]
    fn a_sliver_wedge_does_not_hide_the_next_one() {
        let pi = std::f64::consts::PI;
        let held = [(0.5, 0.1), (1.0, 0.1), (pi, 6e-8), (pi + 0.2, 0.1), (5.0, 0.1)];
        assert!(meet(&held));
        let with = |w: Wedge| meet(&[&held[..], &[w]].concat());
        assert!(!with((pi, 0.5)));
        // A wedge that spans the sliver overlaps the wedge after it.
        assert!(!with((pi - 0.3, 0.6)));
        // A wedge that holds the sliver inside it overlaps it.
        assert!(!with((pi - 0.3, 0.4)));
        assert!(with((pi + 0.35, 0.1)));
    }

    #[test]
    fn a_large_fan_of_wedges_is_inserted_in_bounded_work() {
        let count = 100_000u64;
        let sweep = std::f64::consts::TAU / count as f64;
        let mut fan: Vec<Wedge> = (0..count).map(|k| (k * 7_919) % count).map(|k| (k as f64 * sweep, sweep)).collect();
        WEDGE_VISITS.with(|c| c.set(0));
        assert!(meet(&fan));
        let visits = WEDGE_VISITS.with(|c| c.get());
        assert!(visits <= 4 * count, "{visits} wedge comparisons for {count} wedges");
        // A wedge across two fan wedges still overlaps them.
        fan.push((10.5 * sweep, sweep));
        assert!(!meet(&fan));
    }

    #[test]
    fn repeated_sliver_wedges_are_inserted_in_bounded_work() {
        let count = 100_000u64;
        // Coincident slivers overlap.
        let sliver = (1.0, 5e-8);
        assert!(meet(&[(3.0, 0.1), sliver]));
        assert!(!meet(&[(3.0, 0.1), sliver, sliver]));
        // A copy of a sliver overlaps it while a narrower sliver lies on the same ray, in any order.
        let ray = [(1.0, 3e-8), (1.0, 6e-8), (1.0, 6e-8)];
        for k in 0..ray.len() {
            let mut order = [(3.0, 0.1), (4.0, 0.1), ray[0], ray[1], ray[2]];
            order[2..].rotate_left(k);
            assert!(!meet(&order));
            assert!(meet(&order[..4]) == (order[2] != order[3]));
        }
        // A wedge that holds the sliver inside it overlaps it.
        assert!(!meet(&[(3.0, 0.1), sliver, (0.9, 0.2)]));
        // Wedge lists of `count` slivers each, checked with at most four comparisons per sliver;
        // a wedge that holds part of them inside it overlaps them.
        let check = |mut wedges: Vec<Wedge>, what: &str| {
            WEDGE_VISITS.with(|c| c.set(0));
            assert!(meet(&wedges), "{what}");
            let visits = WEDGE_VISITS.with(|c| c.get());
            assert!(visits <= 4 * (count + 1), "{visits} wedge comparisons for {count} {what}");
            wedges.push((0.9, 0.2));
            assert!(!meet(&wedges), "{what}");
        };
        // A fan of distinct slivers, each just after the last.
        check((0..count).map(|k| (1.0 + k as f64 * 1e-7, 5e-8)).collect(), "distinct slivers");
        // Slivers on one ray with different sweeps.
        check((0..count).map(|k| (1.0, 9e-8 - k as f64 * 8e-13)).collect(), "slivers on one ray");
        // Slivers crowded within a tolerance of one another share less than the tolerance, so
        // none of them overlaps another.
        check((0..count).map(|k| (1.0 + k as f64 * 1e-13, 5e-8)).collect(), "crowded slivers");
        // An equal wide wedge overlaps the one already held.
        assert!(meet(&[(3.0, 0.1), (2.0, 0.2)]));
        assert!(!meet(&[(3.0, 0.1), (2.0, 0.2), (2.0, 0.2)]));
    }

    #[test]
    fn equal_wedges_overlap_when_their_normalized_starts_tie_with_others() {
        let tau = std::f64::consts::TAU;
        let sweep = 5e-8;
        let mut wedges = [(tau, sweep), (2.0 * tau, sweep), (4.0 * tau, sweep), (2.0 * tau, sweep)];
        assert!(wedges.iter().all(|w| wedge_start(w.0) == 0.0));
        assert!(pairwise_meet(&wedges[..3]));
        assert!(!meet(&wedges));
        check_wedge_permutations(&mut wedges, 0);
    }

    #[test]
    fn an_overlap_at_the_zero_angle_is_found_past_a_sliver() {
        // The first and third wedges share just over the tolerance; the sliver starts a little
        // after the third and reaches a little further than the first.
        let wedges = [
            (-0.066_568_163_775_823_81, 0.066_568_263_775_823_99),
            (3.973_642_998_271_518_3e-16, 9.999_999_983_786_9e-8),
            (0.0, std::f64::consts::FRAC_PI_4),
            (std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_4),
        ];
        assert!(wedges_overlap(wedges[0], wedges[2]));
        assert!(!meet(&wedges));
    }

    fn pairwise_meet(wedges: &[Wedge]) -> bool {
        wedges.iter().enumerate().all(|(i, &a)| wedges[i + 1..].iter().all(|&b| !wedges_overlap(a, b)))
    }

    fn check_wedge_permutations(wedges: &mut [Wedge], from: usize) {
        if from == wedges.len() {
            assert_eq!(meet(wedges), pairwise_meet(wedges), "{wedges:?}");
            return;
        }
        for i in from..wedges.len() {
            wedges.swap(from, i);
            check_wedge_permutations(wedges, from + 1);
            wedges.swap(from, i);
        }
    }

    #[test]
    fn a_shared_angle_just_below_tolerance_at_zero_does_not_overlap() {
        let mut wedges = [(-0.01, 0.010_000_099_999_999_889), (-1e-17, 9.999_999_999e-8), (0.0, 0.5), (1.5, 0.3)];
        assert!(!wedges_overlap(wedges[0], wedges[2]));
        assert!(!wedges_overlap(wedges[2], wedges[0]));
        assert!(pairwise_meet(&wedges));
        check_wedge_permutations(&mut wedges, 0);
    }

    #[test]
    fn a_shared_angle_just_below_tolerance_at_a_negative_start_does_not_overlap() {
        let mut wedges = [
            (-1.242_868_340_747_112_8, 1.242_854_645_012_349_4),
            (-1.379_573_476_297_455_7e-5, 9.999_999_996_214_006e-8),
            (-1.379_573_476_297_455_7e-5, 0.100_013_806_707_052_08),
            (0.3, 0.2),
        ];
        assert!(!wedges_overlap(wedges[0], wedges[2]));
        assert!(!wedges_overlap(wedges[2], wedges[0]));
        assert!(pairwise_meet(&wedges));
        check_wedge_permutations(&mut wedges, 0);
    }

    #[test]
    fn wedge_scanning_agrees_with_pairwise_checks_near_angle_boundaries() {
        let (pi, tau) = (std::f64::consts::PI, std::f64::consts::TAU);
        let mut state = 0x5eed_4582_u64;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut wedges = Vec::new();
        for i in 0..4096 {
            let anchor = match (i / 8) % 4 {
                0 => 0.0,
                1 => pi,
                2 => -pi,
                _ => (next() - 0.5) * tau,
            };
            let offset = (next() - 0.5) * 4.0 * WEDGE_TOLERANCE;
            let start = wedge_start(anchor + offset);
            let sweep = match i % 8 {
                0 => 0.0,
                1 => next() * WEDGE_TOLERANCE,
                2 => WEDGE_TOLERANCE * (1.0 + (next() - 0.5) * 1e-8),
                3 => WEDGE_TOLERANCE - offset.min(0.0),
                4 => 0.01 + next() * 0.5,
                5 => pi * next(),
                _ => next() * 4.0 * WEDGE_TOLERANCE,
            };
            wedges.push((start, sweep));
        }
        let check = |subset: &[Wedge]| {
            for (i, &a) in subset.iter().enumerate() {
                assert!(!wedges_overlap(a, (a.0, 0.0)));
                assert_eq!(wedges_overlap(a, a), a.1 > 0.0);
                for &b in &subset[i + 1..] {
                    assert_eq!(wedges_overlap(a, b), wedges_overlap(b, a));
                }
            }
            WEDGE_VISITS.with(|c| c.set(0));
            assert_eq!(meet(subset), pairwise_meet(subset), "{subset:?}");
            assert!(WEDGE_VISITS.with(|c| c.get()) <= 4 * subset.len() as u64);
        };
        for group in wedges.chunks(8) {
            for len in 2..=group.len() {
                check(&group[..len]);
            }
        }
        for _ in 0..4096 {
            let len = 2 + (next() * 11.0) as usize;
            let subset: Vec<_> = (0..len).map(|_| wedges[(next() * wedges.len() as f64) as usize]).collect();
            check(&subset);
        }
    }

    #[test]
    fn coincident_slivers_with_signed_zero_starts_overlap() {
        let wedges = [(-0.0, 3e-8), (-0.0, 6e-8), (0.0, 3e-8), (0.0, 6e-8)];
        assert!(wedges_overlap(wedges[0], wedges[2]));
        assert!(!meet(&wedges));
    }

    #[test]
    fn many_stacked_copies_count_each_texel_once() {
        // 200 copies of a triangle whose hypotenuse runs through 32 texel centers in each band
        // write more boundary wedges than a band holds before it is first settled.
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let indices = [0, 1, 2].repeat(200);
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, indices, "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 64, 64).unwrap();
        assert_eq!(g.overlaps as usize, g.covered_count());
        assert_eq!(g.covered_count(), 64 * 65 / 2);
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
    fn a_fan_of_more_than_64_slivers_around_one_center_does_not_overlap() {
        // 67 triangles share a corner on the only texel center and meet along their long edges.
        // Each one's corner sweeps under the wedge tolerance, and the whole fan sweeps less
        // than the tolerance too. A copy of one fan triangle overlaps it.
        let count = 67u32;
        let d = 2.0f32.powi(-24);
        let mut uv = vec![Vec2::splat(0.5)];
        uv.extend((0..=count).map(|k| Vec2::new(100.0, 0.5 + k as f32 * d)));
        let order = (0..count).map(|k| (k * 31) % count);
        let mut indices: Vec<u32> = order.flat_map(|k| [0, k + 1, k + 2]).collect();
        let m = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv.clone(), indices.clone(), "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        indices.extend([0, 30, 31]);
        let m = Mesh::from_parts(vec![Vec3::ZERO; uv.len()], None, uv, indices, "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
    }

    fn collapsed_corner_mesh(indices: Vec<u32>, directions: u32) -> Mesh {
        let mut uv = vec![Vec2::splat(0.5)];
        uv.extend((0..directions).map(|k| {
            let x = 2.0_f32.powi(60 + k as i32);
            Vec2::new(x, 2.0 * x)
        }));
        mesh_with_wide_uvs(uv, indices)
    }

    #[test]
    fn distinct_corners_with_one_rounded_angle_do_not_overlap() {
        // The four rays have strictly decreasing exact angles and one rounded angle.
        let m = collapsed_corner_mesh(vec![0, 1, 2, 0, 3, 4], 4);
        let v = m.uvs[0].as_dvec2();
        for pair in m.uvs[1..].windows(2) {
            let (q, r) = (pair[0].as_dvec2(), pair[1].as_dvec2());
            assert!(orientation(v, q, r) < 0.0);
            assert_eq!(angle(q - v), angle(r - v));
        }
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 0));
    }

    #[test]
    fn identical_stacked_corners_with_one_rounded_angle_overlap() {
        for indices in [vec![0, 1, 2, 0, 1, 2], vec![0, 1, 2, 0, 2, 1]] {
            let m = collapsed_corner_mesh(indices, 2);
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        }
    }

    #[test]
    fn intersecting_corners_with_one_rounded_angle_overlap() {
        let m = collapsed_corner_mesh(vec![0, 1, 3, 0, 2, 4], 4);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 1));
    }

    #[test]
    fn collapsed_corner_inside_an_ordinary_corner_overlaps_it() {
        // The corner V, Q, R has a nonzero area, but its edge directions round to one angle,
        // the start of the ordinary corner V, R, S.
        let m = 2f32.powi(60);
        let mesh = |s: Vec2| {
            let uv = vec![Vec2::splat(0.5), Vec2::new(m, 2.0 * m), Vec2::new(2.0 * m, 4.0 * m), s];
            mesh_with_wide_uvs(uv, vec![0, 1, 2, 0, 2, 3])
        };
        for (s, overlaps) in [(Vec2::new(0.5, 1.5), 1), (Vec2::new(1.5, 0.5), 0)] {
            let g = UvGBuffer::new(&mesh(s), 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, overlaps), "{s}");
        }
    }

    #[test]
    fn collapsed_corner_scanning_keeps_exact_order_and_bounded_work() {
        let mut indices: Vec<_> = (0..16).rev().flat_map(|k| [0, 2 * k + 1, 2 * k + 2]).collect();
        let m = collapsed_corner_mesh(indices.clone(), 32);
        let corner = |wedge| collapsed_corner(wedge, &m, DVec2::ONE);
        let mut wedges: Vec<_> = (0..16).map(|t| (angle(m.uvs[1].as_dvec2()), -(3.0 * f64::from(t) + 1.0))).collect();
        for _ in 0..wedges.len() {
            WEDGE_VISITS.with(|c| c.set(0));
            assert!(wedges_meet_with(&wedges, &[], &mut Vec::new(), &corner, &|_| None).unwrap());
            assert!(WEDGE_VISITS.with(|c| c.get()) <= 4 * wedges.len() as u64);
            wedges.rotate_left(1);
        }
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        // A wider corner intersects two of the disjoint corners.
        indices.extend([0, 10, 13]);
        let m = collapsed_corner_mesh(indices, 32);
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
        assert_eq!(std::mem::size_of::<Wedge>(), 16);
        // The index is padded up to the wedge's alignment (4 bytes on wasm32).
        let index = std::mem::size_of::<usize>().next_multiple_of(std::mem::align_of::<Wedge>());
        assert_eq!(std::mem::size_of::<(usize, Wedge, u64)>(), index + 24);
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
        let checked = |width, height| checked_texels(width, height, GBufferLimits::default());
        // 2^27 + 1 texels wide: 32 rows of it overflow u32.
        assert!(checked((1 << 27) + 1, 1).is_err());
        assert!(checked(u32::MAX, u32::MAX).is_err());
        assert!(checked(0, 8).is_err());
        assert!(checked(8, 0).is_err());
        assert!(checked(MAX_SIDE + 1, 1).is_err());
        assert!(checked(1, MAX_SIDE + 1).is_err());
        // Both sides in range, but more than MAX_TEXELS texels.
        assert!(checked(MAX_SIDE, MAX_SIDE).is_err());
        assert!(checked(MAX_SIDE, 4_097).is_err());
        assert_eq!(checked(MAX_SIDE, 4_096), Ok(MAX_TEXELS));
        assert_eq!(checked(MAX_SIDE, 1), Ok(MAX_SIDE as usize));

        let m = primitives::sphere(1.0, 8, 4);
        assert!(UvGBuffer::new(&m, 0, MAX_SIDE + 1, 1).is_err());
        assert!(UvGBuffer::new(&m, 0, 0, 1).is_err());
        let g = UvGBuffer::new(&m, 0, 64, 32).unwrap();
        assert_eq!((g.width, g.height, g.tri.len(), g.bary.len()), (64, 32, 2_048, 2_048));
    }

    #[test]
    fn each_limit_of_the_caller_is_checked() {
        let m = primitives::sphere(1.0, 8, 4);
        let build = |limits| UvGBuffer::with_limits(&m, 0, 64, 32, limits);
        let expected = UvGBuffer::new(&m, 0, 64, 32).unwrap();
        // The sphere's 8 × 4 grid keeps every triangle in the only band.
        let exact = GBufferLimits { max_side: 64, max_texels: 2_048, max_band_entries: m.triangle_count() };
        assert_eq!(build(exact).unwrap(), expected);
        assert!(build(GBufferLimits { max_side: 63, ..exact }).is_err());
        assert!(build(GBufferLimits { max_texels: 2_047, ..exact }).is_err());
        assert!(build(GBufferLimits { max_band_entries: m.triangle_count() - 1, ..exact }).is_err());

        assert!(checked_texels(0, 8, GBufferLimits::UNLIMITED).is_err());
        assert!(checked_texels(8, 0, GBufferLimits::UNLIMITED).is_err());
        assert_eq!(checked_texels(65_536, 256, GBufferLimits::UNLIMITED), Ok(1 << 24));
        let widest = GBufferLimits { max_side: u32::MAX, ..GBufferLimits::UNLIMITED };
        assert_eq!(checked_texels(MAX_EXACT_SIDE, 1, widest), Ok(1 << 29));
        assert!(checked_texels(MAX_EXACT_SIDE + 1, 1, widest).is_err());
    }

    #[test]
    fn a_triangle_is_counted_in_its_bands_with_two_writes() {
        let mut marks = [0; 7];
        mark_bands(&mut marks, 1, 4);
        assert_eq!(marks, [0, 1, 0, 0, 0, usize::MAX, 0]);
        mark_bands(&mut marks, 0, 5);
        mark_bands(&mut marks, 4, 4);
        // The six bands hold 1, 2, 2, 2, 3 and 1 triangles.
        marks_to_starts(&mut marks);
        assert_eq!(marks, [0, 1, 3, 5, 7, 10, 11]);
    }

    #[test]
    fn a_size_past_the_memory_is_an_error() {
        // 2^58 texels of 4 bytes are more than an address space holds.
        let m = primitives::sphere(1.0, 8, 4);
        assert!(UvGBuffer::with_limits(&m, 0, MAX_EXACT_SIDE, MAX_EXACT_SIDE, GBufferLimits::UNLIMITED).is_err());
    }

    #[test]
    fn a_strip_wider_than_the_default_side_matches_its_halves() {
        // The corners lie on a grid of 2^-11, so the UVs of each half are exact, and the texel
        // centers of the strip are those of its halves. The edges run at many slopes.
        let grid = |x: u32, y: u32| Vec2::new((x * 256 + (y * 37) % 128) as f32 / 2_048.0, y as f32 / 4.0);
        let uvs: Vec<Vec2> = (0..=4).flat_map(|y| (0..=7).map(move |x| grid(x, y))).collect();
        let indices = (0..4).flat_map(|y| (0..7).flat_map(move |x| [0, 1, 9, 0, 9, 8].map(|i| i + x + y * 8))).collect();
        let positions = uvs.iter().map(|uv| uv.extend(0.0)).collect();
        let m = Mesh::from_parts(positions, None, uvs, indices, "m").unwrap();
        let (width, height) = (32_768u32, 64);
        assert!(UvGBuffer::new(&m, 0, width, height).is_err());
        let strip = UvGBuffer::with_limits(&m, 0, width, height, GBufferLimits { max_side: width, ..GBufferLimits::default() }).unwrap();
        assert_eq!((strip.width, strip.height, strip.tri.len()), (width, height, (width * height) as usize));

        let half_width = width / 2;
        let halves = [0.0, 1.0].map(|shift| {
            let mut half = m.clone();
            for uv in &mut half.uvs {
                uv.x = uv.x * 2.0 - shift;
            }
            UvGBuffer::new(&half, 0, half_width, height).unwrap()
        });
        assert!(halves.iter().all(|half| half.covered_count() > 0));
        assert_eq!(strip.overlaps, halves[0].overlaps + halves[1].overlaps);
        assert_eq!(strip.shared_surfaces, halves[0].shared_surfaces || halves[1].shared_surfaces);
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                let half = &halves[(x / half_width) as usize];
                let j = (y * half_width + x % half_width) as usize;
                assert_eq!(strip.tri[i], half.tri[j], "({x}, {y})");
                // Each weight is within one `f32` step of the exact one.
                let gap = [0, 1].map(|k| (strip.bary[i][k] - half.bary[j][k]).abs());
                assert!(gap[0] <= f32::EPSILON && gap[1] <= f32::EPSILON, "({x}, {y}): {gap:?}");
            }
        }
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
            let surface = g.surface(&m, i);
            if !g.covered(i) {
                assert!(surface.is_none(), "uncovered texel {i} has a surface");
                continue;
            }
            let Some(s) = surface else {
                panic!("covered texel {i} has no surface");
            };
            assert!((s.pos.length() - 2.0).abs() < 0.02);
            assert!(s.nrm.dot(s.pos.normalize()) > 0.99);
        }
    }

    #[test]
    fn strict_hit_near_a_corner_keeps_its_small_weight() {
        // The center lies on the edge from vertex 1 to vertex 2, so close to vertex 1 that its
        // weight for vertex 1 rounds to 1 in `f32`; vertex 2 keeps its weight of about 2^-26.
        let m = mesh_with_uvs([[0.0, 0.0], [0.5, 0.5 - 2.0_f32.powi(-25)], [0.5, 2.5]]);
        let m = Mesh { positions: vec![Vec3::ZERO, Vec3::Y, Vec3::new(2.0_f32.powi(26), 0.0, 0.0)], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        let [b1, b2] = g.bary[0];
        assert!(b2 > 0.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.x > 0.5, "{:?}", s.pos);
    }

    #[test]
    fn slack_only_projection_keeps_the_exact_endpoint_dot_product() {
        // The center projects onto the edge from vertex 0 to vertex 1 just past vertex 0. Rounding
        // vertex 1 minus vertex 0 to (M, M - 1) would turn the dot product 2d^2 into d.
        let (d, far) = (2.0_f32.powi(-24), 2.0_f32.powi(53));
        let m = mesh_with_uvs([[0.5 - d, 0.5 + d], [far, far], [0.0, 1.0]]);
        let m = Mesh { positions: vec![Vec3::ZERO, Vec3::new(f32::MAX, 0.0, 0.0), Vec3::ZERO], ..m };
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let s = g.surface(&m, 0).unwrap();
        assert_eq!(s.pos.x, 0.0, "{:?} {:?}", s.pos, g.bary[0]);
    }

    #[test]
    fn slack_only_hit_projects_onto_the_nearest_uv_segment() {
        let y = 0.5 + 2.0_f32.powi(-23);
        let far = 2.0_f32.powi(20);
        let m = mesh_with_uvs([[far, y + 2.0_f32.powi(-12)], [-1.0, y], [far, y]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && b1 + b2 <= 1.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() < 1e-5, "{:?}", s.uv);
        assert_eq!(s.uv.y, y);
    }

    #[test]
    fn exact_edge_at_the_slack_cutoff_covers_the_center() {
        let y = 0.5 + 3.0 * 2.0_f32.powi(-24);
        for x in [-3.0 * 2.0_f32.powi(-53), -2.0_f32.powi(-53)] {
            let m = mesh_with_uvs([[x, y], [1.003_f32, y], [0.5, y + 3000.0 * 2.0_f32.powi(-24)]]);
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert!(g.covered(0), "first U {x}");
        }
    }

    #[test]
    fn slack_only_hit_stores_weights_on_the_triangle() {
        // The center (0.5, 0.5) lies 2^-23 texel outside the edge from vertex 1 to vertex 2,
        // within the slack of a triangle 2^-12 texel high, so vertex 0's exact weight is -2^-11.
        let y = 0.5 + 2.0_f32.powi(-23);
        let mut m = mesh_with_uvs([[0.5, y + 2.0_f32.powi(-12)], [-1.0, y], [2.0, y]]);
        m.positions = vec![Vec3::ZERO, Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0)];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && b1 + b2 <= 1.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.is_finite(), "{:?}", s.pos);
        // With an asymmetric edge the two stored weights round apart in `f32`; the weight that
        // `surface_at` takes for vertex 0 stays nonnegative.
        let mut m = mesh_with_uvs([[0.5, y + 2.0_f32.powi(-12)], [-6.0, y], [6.0, y]]);
        m.positions = vec![Vec3::new(-f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0)];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b1 >= 0.0 && b2 >= 0.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!(s.pos.is_finite(), "{:?}", s.pos);
    }

    #[test]
    fn shared_max_coordinate_stays_finite_when_f32_weights_sum_past_one() {
        // `1.0 - 2^-25` rounds to 1.0 in `f32`, so the three `f32` weights sum past one and an
        // `f32` interpolation of x = f32::MAX overflows.
        let mut m = mesh_with_uvs([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        m.positions = vec![Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0), Vec3::new(f32::MAX, 0.0, 1.0)];
        let s = surface_at(&m, 0, 2.0_f32.powi(-25), 0.5).unwrap();
        assert_eq!(s.pos.x, f32::MAX, "{:?}", s.pos);
        // A hit projected onto the edge from vertex 1 to vertex 2 keeps vertex 0's weight zero.
        m.positions = vec![Vec3::new(-f32::MAX, 0.0, 0.0), Vec3::new(f32::MAX, 1.0, 0.0), Vec3::new(f32::MAX, 0.0, 1.0)];
        let s = surface_at(&m, 0, 2.0_f32.powi(-25), 1.0).unwrap();
        assert_eq!(s.pos.x, f32::MAX, "{:?}", s.pos);
        // Large contributions that cancel leave the small third one.
        let big = 2.0_f32.powi(60);
        m.positions = vec![Vec3::new(-0.2 * big, 0.0, 0.0), Vec3::new(0.6 * big, 1.0, 0.0), Vec3::new(1.0, 0.0, 1.0)];
        let s = surface_at(&m, 0, 0.2, 0.2).unwrap();
        let expected = (-0.2_f32 * big) as f64 * f64::from(1.0_f32 - 0.2 - 0.2) + (0.6_f32 * big) as f64 * 0.2_f32 as f64 + 0.2_f32 as f64;
        assert!(expected > 0.1 && (f64::from(s.pos.x) - expected).abs() < 1e-3, "{:?} {expected}", s.pos);
    }

    #[test]
    fn strict_hit_on_the_far_edge_keeps_the_opposite_weight_zero() {
        // The center lies exactly on the edge from vertex 1 to vertex 2, with weights (0, 0.6, 0.4).
        let mut m = mesh_with_uvs([[0.5, 1.5], [-1.0, 0.5], [2.75, 0.5]]);
        m.positions = vec![Vec3::new(2.0_f32.powi(100), 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(1.0 - b1 - b2, 0.0, "{b1} {b2}");
        assert!((b1 - 0.6).abs() < 1e-6 && (b2 - 0.4).abs() < 1e-6, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert_eq!(s.pos.x, 0.0, "{:?}", s.pos);
    }

    #[test]
    fn small_contribution_between_cancelling_corners_is_kept() {
        // Weights (0.5, 0.25, 0.25): vertices 0 and 2 contribute 2^59 and -2^59 to x and u, and
        // vertex 1 contributes 0.5, in either vertex order.
        let (a, b, c) = (2.0_f32.powi(60), 2.0_f32, -(2.0_f32.powi(61)));
        for order in [[a, b, c], [a, c, b]] {
            let m = Mesh {
                positions: order.map(|x| Vec3::new(x, 0.0, 0.0)).to_vec(),
                normals: vec![Vec3::Z; 3],
                tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 3],
                uvs: order.map(|x| Vec2::new(x, 0.0)).to_vec(),
                indices: vec![0, 1, 2],
                ..Mesh::default()
            };
            let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
            assert_eq!(s.pos.x, 0.5, "{order:?} {:?}", s.pos);
            assert_eq!(s.uv.x, 0.5, "{order:?} {:?}", s.uv);
        }
        // Weights that sum past one in `f64` keep a constant f32::MAX coordinate finite.
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 3],
            uvs: vec![Vec2::new(f32::MAX, 0.0); 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let s = surface_at(&m, 0, 0.01, 0.03).unwrap();
        assert_eq!(s.uv.x, f32::MAX, "{:?}", s.uv);
    }

    #[test]
    fn strict_hit_near_the_end_of_a_long_edge_keeps_its_small_weight() {
        // The center lies on the edge from vertex 1 to vertex 2, 0.625 from vertex 1 along an
        // edge 2^24 long, so the weight of vertex 2 is about 3.7e-8 and u interpolates to 0.5.
        let m = mesh_with_uvs([[-0.125, 1.5], [-0.125, 0.5], [2.0_f32.powi(24), 0.5]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert!(b2 > 0.0 && 1.0 - b1 - b2 >= 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() < 1e-3, "{:?}", s.uv);
    }

    #[test]
    fn large_finite_shading_normals_are_normalized() {
        // The interpolated normal is 2^80 * X: finite, but its `f32` squared length overflows.
        let m = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::X * 2.0_f32.powi(80); 3],
            tangents: vec![Vec4::new(0.0, 1.0, 0.0, 1.0); 3],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let s = surface_at(&m, 0, 0.25, 0.25).unwrap();
        assert_eq!(s.nrm, Vec3::X);
        assert!((s.tangent.truncate() - Vec3::Y).length() < 1e-6, "{}", s.tangent);
    }

    #[test]
    fn slack_only_hit_near_a_long_edge_corner_keeps_the_opposite_weight_zero() {
        // The center projects onto the edge from vertex 1 to vertex 2 close to vertex 1, so the
        // weight of vertex 0, opposite that edge, stays zero. The projected u is 0.5 to within one
        // `f32` step of the weights along an edge 2^26 long.
        let y = 0.5 + 2.0_f32.powi(-23);
        let far = 2.0_f32.powi(26);
        let m = mesh_with_uvs([[far, y + 2.0_f32.powi(-12)], [0.0, y], [far, y]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(1.0 - b1 - b2, 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() <= 4.0, "{:?}", s.uv);
        assert!(s.uv.y >= y && s.uv.y <= y + 2.0_f32.powi(-12), "{:?}", s.uv);
    }

    #[test]
    fn slack_only_hit_projects_onto_an_edge_the_center_lies_outside() {
        // The center lies outside the edge from vertex 0 to vertex 1 only, so the projection lands
        // on that edge and vertex 2 keeps a zero weight.
        let far = 2.0_f32.powi(64);
        let m = mesh_with_uvs([[0.25, 0.5 + 2.0_f32.powi(-23)], [far, 0.5], [far, 0.5 + 2.0_f32.powi(-12)]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(b2, 0.0, "{b1} {b2}");
    }
}

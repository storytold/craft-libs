//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

use std::{cmp::Ordering, collections::BTreeMap, ops::Range};

use glam::{DVec2, DVec3, Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::exact::{Expansion, orientation, orientation_value, two_product};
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
    /// not count, and an overlap of any width between their edges there does: the edges are
    /// compared exactly. Each texel counts once. The count stops at `u32::MAX`.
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
/// products ([`orientation_value`]), so corners far from `p` do not cancel the digits that place
/// `p` against the edge. The result has the sign of the exact value and is zero only when the
/// exact value is zero.
///
/// The plain `f64` value is returned first when the error bound of Shewchuk's orient2d filter
/// (under `4 · 2^-52` of the two products) is at most 1e-9 of it, so the exact sum is taken only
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
    (orientation_value(a, b, p), 0.0)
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
    if error > 0.0 && height_limits_slack { orientation_value(a, b, c) } else { area }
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
    /// Each boundary hit on a texel in the Boundary state.
    boundary: Vec<BoundaryHit>,
    overlaps: u32,
    shared_surfaces: bool,
}

impl BandTexels<'_> {
    /// Writes a hit whose center lies inside the triangle, or on the given part of its boundary.
    /// Every second write is an overlap, unless both triangles hold the center on their boundary:
    /// their [`Sector`]s decide that in [`settle`]. A texel counts once however many triangles
    /// write it.
    #[inline]
    fn write_inside(&mut self, hit: Hit, part: Option<BoundaryPart>, weights: [f32; 2]) -> Result<()> {
        let Some(&seen) = self.contact.get(hit.texel) else { return Ok(()) };
        let empty = self.tri.get(hit.texel) == Some(&NO_TRI);
        if !empty {
            self.note_shared_surfaces(hit);
        }
        let next = if empty || seen == Contact::Outside {
            if part.is_some() { Contact::Boundary } else { Contact::Interior }
        } else if seen == Contact::Counted || (seen == Contact::Boundary && part.is_some()) {
            seen
        } else {
            self.overlaps = self.overlaps.saturating_add(1);
            Contact::Counted
        };
        if let (Contact::Boundary, Some(part)) = (next, part) {
            self.boundary.try_reserve(1).map_err(boundary_memory)?;
            self.boundary.push(BoundaryHit { texel: hit.texel, triangle: hit.triangle, part });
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
    /// Every triangle holds the center on its boundary; the hits are in the band's list, which
    /// [`settle`] checks once the band's triangles are written.
    Boundary,
    /// The texel already counts as an overlap.
    Counted,
}

/// The part of a triangle's boundary that holds a texel center.
#[derive(Clone, Copy)]
enum BoundaryPart {
    /// The corner with this number.
    Corner(u8),
    /// The edge opposite the corner with this number, between its ends.
    Edge(u8),
}

/// A triangle that holds the center of a texel exactly on its boundary.
#[derive(Clone, Copy)]
struct BoundaryHit {
    /// The texel's index in its band.
    texel: usize,
    triangle: u32,
    part: BoundaryPart,
}

/// The error of a list of boundary hits that cannot grow.
fn boundary_memory(e: std::collections::TryReserveError) -> GeomError {
    GeomError::Invalid(format!("G-buffer boundary hits: {e}"))
}

/// The directions from a texel center into a triangle that holds it on its boundary, at most half
/// a turn. They run counterclockwise, with y up, from the ray `start` to the ray `end`. A ray is
/// two points of a line through the center: it leaves the center in the direction from the first
/// to the second, and the second lies on it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sector {
    start: [DVec2; 2],
    end: [DVec2; 2],
}

impl Sector {
    /// The sector of the triangle of `hit`, or `None` when the mesh does not hold its corners.
    fn of(hit: &BoundaryHit, mesh: &Mesh, size: DVec2) -> Option<Sector> {
        let vertices = mesh.tri(hit.triangle as usize)?;
        let p = |k: u8| Some(mesh.uvs.get(vertices[usize::from(k % 3)])?.as_dvec2() * size);
        Some(match hit.part {
            BoundaryPart::Corner(k) => Sector::corner(p(k)?, p(k + 1)?, p(k + 2)?),
            BoundaryPart::Edge(k) => Sector::edge(p(k + 1)?, p(k + 2)?, p(k)?),
        })
    }

    /// The sector of a triangle's corner at the center `v`, between its edges to `q` and `r`.
    fn corner(v: DVec2, q: DVec2, r: DVec2) -> Sector {
        let (from, to) = if orientation(v, q, r) > 0.0 { (q, r) } else { (r, q) };
        Sector { start: [v, from], end: [v, to] }
    }

    /// The sector around a center between the ends of the edge `e0`–`e1`, on the side of the
    /// corner `c`.
    fn edge(e0: DVec2, e1: DVec2, c: DVec2) -> Sector {
        let (from, to) = if orientation(e0, e1, c) > 0.0 { (e0, e1) } else { (e1, e0) };
        Sector { start: [from, to], end: [to, from] }
    }

    /// Whether the direction from the center to `p` lies strictly between the two rays.
    fn holds(&self, p: DVec2) -> bool {
        orientation(self.start[0], self.start[1], p) > 0.0 && orientation(self.end[0], self.end[1], p) < 0.0
    }

    /// Whether two sectors around one center share more than a ray. The part they share starts
    /// at the start of one of them, which the other then holds, or starts at as well.
    fn overlaps(&self, other: &Sector) -> bool {
        self.holds(other.start[1]) || other.holds(self.start[1]) || self.start_cmp(other).is_eq()
    }

    /// The order of the starting rays of two sectors around one center, counterclockwise from the
    /// direction -X, which comes first.
    fn start_cmp(&self, other: &Sector) -> Ordering {
        let in_second_half = |[from, to]: [DVec2; 2]| to.y > from.y || (to.y == from.y && to.x > from.x);
        in_second_half(self.start).cmp(&in_second_half(other.start)).then_with(|| {
            // Two rays of one half are less than half a turn apart.
            let turn = orientation(self.start[0], self.start[1], other.start[1]);
            0.0.partial_cmp(&turn).unwrap_or(Ordering::Equal)
        })
    }
}

/// Whether two of the sectors around one center overlap. When a sector reaches past the start of
/// another one, it also reaches past the start that follows its own in counterclockwise order, so
/// after sorting each sector is compared with the next one only.
fn sectors_overlap(sectors: &mut [Sector]) -> bool {
    sectors.sort_unstable_by(Sector::start_cmp);
    let wraps = matches!(sectors, [first, .., last] if last.overlaps(first));
    wraps || sectors.windows(2).any(|pair| pair[0].overlaps(&pair[1]))
}

/// Checks the sectors of each boundary texel, marks overlaps as counted, and returns their count.
/// Afterwards `hits` holds only texels still in the Boundary state.
fn settle(hits: &mut Vec<BoundaryHit>, contact: &mut [Contact], scratch: &mut Vec<Sector>, mesh: &Mesh, size: DVec2) -> Result<u32> {
    hits.sort_unstable_by_key(|hit| hit.texel);
    let mut overlaps = 0u32;
    for run in hits.chunk_by(|a, b| a.texel == b.texel) {
        let Some(first) = run.first() else { continue };
        let Some(seen) = contact.get_mut(first.texel) else { continue };
        if run.len() < 2 || *seen != Contact::Boundary {
            continue;
        }
        let sector = |hit| Sector::of(hit, mesh, size);
        let overlap = if let [a, b] = run {
            sector(a).zip(sector(b)).is_some_and(|(a, b)| a.overlaps(&b))
        } else {
            scratch.clear();
            scratch.try_reserve(run.len()).map_err(boundary_memory)?;
            scratch.extend(run.iter().filter_map(sector));
            sectors_overlap(scratch)
        };
        if overlap {
            overlaps = overlaps.saturating_add(1);
            *seen = Contact::Counted;
        }
    }
    hits.retain(|hit| contact.get(hit.texel) == Some(&Contact::Boundary));
    Ok(overlaps)
}

/// The fewest boundary hits a band holds before it is first settled. A band is settled again each
/// time its list doubles.
const SETTLE_AT: usize = 4_096;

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
    Expansion::<16>::of(products.into_iter().flat_map(|(x, y)| two_product(x, y))).value()
}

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
                let mut texels = BandTexels { mesh, size, tri, bary, contact, boundary: Vec::new(), overlaps: 0, shared_surfaces: false };
                let mut scratch = Vec::new();
                let mut settle_at = SETTLE_AT;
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
                                orientation_value(a, b, center) * area.signum()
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
                            // A triangle that holds a center on its boundary covers a sector of
                            // directions around it. Triangles whose sectors at a center do not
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
                            let part = match side.map(|v| v <= 0.0) {
                                [false, false, false] => None,
                                [true, false, false] => Some(BoundaryPart::Edge(0)),
                                [false, true, false] => Some(BoundaryPart::Edge(1)),
                                [false, false, true] => Some(BoundaryPart::Edge(2)),
                                [true, true, false] => Some(BoundaryPart::Corner(2)),
                                [true, false, true] => Some(BoundaryPart::Corner(1)),
                                _ => Some(BoundaryPart::Corner(0)),
                            };
                            texels.write_inside(hit, part, weights(true))?;
                        }
                    }
                    if texels.boundary.len() >= settle_at {
                        // Texels that already count as overlaps drop their hits, so stacked copies
                        // do not keep a hit per copy.
                        let settled = settle(&mut texels.boundary, &mut texels.contact, &mut scratch, mesh, size)?;
                        texels.overlaps = texels.overlaps.saturating_add(settled);
                        settle_at = texels.boundary.len().saturating_mul(2).max(SETTLE_AT);
                    }
                }
                // Each texel still in the Boundary state counts once when two of its sectors
                // overlap. The comparisons are exact, so the count is exact and does not depend
                // on the triangle order.
                let settled = settle(&mut texels.boundary, &mut texels.contact, &mut scratch, mesh, size)?;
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
                let area = orientation_value(q[0], q[1], q[2]);
                let mut inside = 0;
                for i in 0..200 * 160 {
                    let p = DVec2::new((i % 200) as f64 + 0.5, (i / 200) as f64 + 0.5);
                    let b = [(q[1], q[2]), (q[2], q[0]), (q[0], q[1])].map(|(a, b)| orientation_value(a, b, p) / area);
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
        // Stacked copies of a corner about 6e-8 wide overlap there too.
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
    }

    #[test]
    fn settling_two_boundary_hits_does_not_allocate_working_space() {
        // Triangles 0 and 1 lie on the two sides of the edge through (0.5, 0.5), and triangle 2
        // stacks on triangle 0.
        let uv = vec![Vec2::ZERO, Vec2::ONE, Vec2::Y, Vec2::X];
        let m = layout(&uv, vec![0, 1, 2, 1, 0, 3, 0, 1, 2]);
        let hit = |texel, triangle| BoundaryHit { texel, triangle, part: BoundaryPart::Edge(2) };
        let mut hits = vec![hit(1, 0), hit(0, 0), hit(1, 2), hit(0, 1)];
        let mut contact = [Contact::Boundary; 2];
        let mut scratch = Vec::new();
        assert_eq!(settle(&mut hits, &mut contact, &mut scratch, &m, DVec2::ONE).unwrap(), 1);
        assert_eq!(contact, [Contact::Boundary, Contact::Counted]);
        assert_eq!(hits.iter().map(|hit| (hit.texel, hit.triangle)).collect::<std::collections::BTreeSet<_>>(), [(0, 0), (0, 1)].into());
        assert_eq!(scratch.capacity(), 0);
    }

    /// The sector around the origin from the direction `from` counterclockwise to the direction
    /// `to`, at most half a turn.
    fn sector([from, to]: [[i32; 2]; 2]) -> Sector {
        let (from, to) = (DVec2::from(from.map(f64::from)), DVec2::from(to.map(f64::from)));
        if from == -to { Sector::edge(-from, from, from.perp()) } else { Sector::corner(DVec2::ZERO, from, to) }
    }

    /// Whether two of the sectors of `rays` share a direction, tested without a sort. The shared
    /// part lies between two of the rays, so it holds the sum of these two, or one of the two
    /// directions across them when they are opposite.
    fn share_a_direction(rays: &[[[i32; 2]; 2]]) -> bool {
        let cross = |[ax, ay]: [i32; 2], [bx, by]: [i32; 2]| ax * by - ay * bx;
        let ends = || rays.iter().flatten().copied();
        let mut directions: Vec<[i32; 2]> = ends().flat_map(|[ax, ay]| ends().map(move |[bx, by]| [ax + bx, ay + by])).collect();
        directions.extend(ends().flat_map(|[x, y]| [[-y, x], [y, -x]]));
        directions.iter().any(|&d| rays.iter().filter(|[from, to]| cross(*from, d) > 0 && cross(d, *to) > 0).count() > 1)
    }

    #[test]
    fn sorted_sectors_agree_with_every_direction_between_their_rays() {
        let mut state = 0x5eed_4582_u64;
        let mut next = |below: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) % below) as i32
        };
        let mut found = [0; 2];
        for round in 0..20_000 {
            // Rays on few directions, so that many of them are equal or opposite, and rays about
            // 2^-13 and 2^-14 from an axis or a diagonal.
            let mut ray = || loop {
                let (x, y) = (next(5) - 2, next(5) - 2);
                let [x, y] = if round % 2 == 0 { [x, y] } else { [x * 8_192 + y, y * 8_192 + (x + y) % 2] };
                if [x, y] != [0, 0] {
                    return [x, y];
                }
            };
            let count = 2 + round % 4;
            let mut rays = Vec::new();
            while rays.len() < count {
                let [from, to] = [ray(), ray()];
                let cross = from[0] * to[1] - from[1] * to[0];
                let opposite = from == to.map(|x| -x);
                if cross > 0 || opposite {
                    rays.push([from, to]);
                }
            }
            let mut sectors: Vec<Sector> = rays.iter().copied().map(sector).collect();
            let expected = share_a_direction(&rays);
            for _ in 0..count {
                rays.rotate_left(1);
                let mut sectors: Vec<Sector> = rays.iter().copied().map(sector).collect();
                assert_eq!(sectors_overlap(&mut sectors), expected, "{rays:?}");
            }
            sectors.truncate(2);
            let [a, b] = [sectors[0], sectors[1]];
            assert_eq!(a.overlaps(&b), b.overlaps(&a), "{rays:?}");
            assert!(a.overlaps(&a), "{rays:?}");
            found[usize::from(expected)] += 1;
        }
        assert!(found.iter().all(|&n| n > 1_000), "{found:?}");
    }

    #[test]
    fn sectors_across_the_first_direction_of_the_order_overlap() {
        // The order of the starting rays begins at -X. The first sector spans that direction and
        // is sorted last.
        let spanning = [[-1, 1], [-1, -1]];
        for (other, overlap) in [([[-1, 0], [0, -1]], true), ([[-2, -1], [0, -1]], true), ([[-1, -1], [0, -1]], false), ([[1, 1], [-1, 1]], false)] {
            for rays in [[spanning, other, [[1, 0], [2, 1]]], [[[1, 0], [2, 1]], other, spanning]] {
                assert_eq!(sectors_overlap(&mut rays.map(sector)), overlap, "{rays:?}");
            }
        }
    }

    #[test]
    fn a_large_fan_of_sectors_does_not_overlap() {
        // 100,000 rays (k, 1) turn clockwise with k, by about 1e-10 at the far end.
        let count = 100_000;
        let ray = |k: i32| [k, 1];
        let order = (0..count).map(|k| (i64::from(k) * 7_919 % i64::from(count)) as i32);
        let mut fan: Vec<Sector> = order.map(|k| sector([ray(k + 1), ray(k)])).collect();
        assert!(!sectors_overlap(&mut fan));
        // One more sector, across the ray that two of them share.
        fan.push(sector([ray(count - 9), ray(count - 11)]));
        assert!(sectors_overlap(&mut fan));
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
        // Each one's corner sweeps about 6e-10, and the whole fan about 4e-8. A copy of one fan
        // triangle overlaps it.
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
            assert_eq!((q - v).to_angle(), (r - v).to_angle());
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

    /// Asserts how many texels of a 1 × 1 buffer two triangles overlap on, listed in either order
    /// and with either winding. Both hold the only texel center on their boundary.
    fn assert_overlaps_at_the_center(a: [Vec2; 3], b: [Vec2; 3], overlaps: u32) {
        for indices in [[0, 1, 2, 3, 4, 5], [3, 4, 5, 0, 1, 2], [0, 2, 1, 3, 4, 5], [4, 3, 5, 2, 1, 0]] {
            let g = UvGBuffer::new(&mesh_with_wide_uvs([a, b].concat(), indices.to_vec()), 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, overlaps), "{a:?} {b:?} {indices:?}");
        }
    }

    #[test]
    fn a_narrow_overlap_at_a_center_is_told_from_a_touch() {
        // Every pair meets along the ray from the center to the right when `h` is 0. A step of
        // 2^-24 up at a distance of 1 is an angle of 6e-8.
        let center = Vec2::splat(0.5);
        let (h, right) = (2.0f32.powi(-24), |y: f32| Vec2::new(1.5, 0.5 + y));
        let corner_above = [center, right(0.0), right(1.0)];
        let edge_above = [Vec2::new(-0.5, 0.5), right(0.0), Vec2::new(0.5, 1.5)];
        for above in [corner_above, edge_above] {
            for (h, overlaps) in [(h, 1), (0.0, 0), (-h / 2.0, 0)] {
                assert_overlaps_at_the_center(above, [center, right(h), right(-1.0)], overlaps);
            }
        }
        // Two edges through the center cross there at any slope other than 0.
        for (h, overlaps) in [(h, 1), (0.0, 0), (-h, 1)] {
            assert_overlaps_at_the_center(edge_above, [Vec2::new(-0.5, 0.5 - h), right(h), Vec2::new(0.5, -0.5)], overlaps);
        }
    }

    #[test]
    fn narrow_corners_whose_angles_round_apart_are_compared_exactly() {
        // The points k (63, 35) 2^42 lie on one line through the origin, so their directions from
        // the center turn by less than an `f64` angle can hold, in the order of k:
        // (P - v) × (Q - v) = 14 · 2^42 · (q - p) for the points p and q.
        let p = |k: u8| Vec2::new(63.0, 35.0) * f32::from(k) * 2.0f32.powi(42);
        let corner = |[from, to]: [u8; 2]| [Vec2::splat(0.5), p(from), p(to)];
        for (a, b, overlaps) in [([16, 21], [17, 19], 1), ([16, 18], [17, 19], 1), ([16, 17], [17, 19], 0), ([16, 17], [18, 19], 0)] {
            assert_overlaps_at_the_center(corner(a), corner(b), overlaps);
        }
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
    fn collapsed_corners_keep_their_exact_order() {
        let mut indices: Vec<_> = (0..16).rev().flat_map(|k| [0, 2 * k + 1, 2 * k + 2]).collect();
        for _ in 0..16 {
            indices.rotate_left(3);
            let g = UvGBuffer::new(&collapsed_corner_mesh(indices.clone(), 32), 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        }
        // A wider corner intersects two of the disjoint corners.
        indices.extend([0, 10, 13]);
        let m = collapsed_corner_mesh(indices, 32);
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
    fn a_corner_sector_does_not_depend_on_the_edge_order() {
        // The corner at v turns left by a tiny angle less than pi, which rounds to pi.
        let v = DVec2::new(0.5, 0.5);
        let q = DVec2::new(2f64.powi(30), 0.5);
        let r = DVec2::new(-(2f64.powi(30)), 0.5 + 2f64.powi(-24));
        for (v, q, r) in [(v, q, r), (DVec2::ZERO, DVec2::X, DVec2::Y)] {
            let (forward, backward) = (Sector::corner(v, q, r), Sector::corner(v, r, q));
            assert_eq!(forward, Sector { start: [v, q], end: [v, r] });
            assert_eq!(forward, backward);
            assert!(forward.overlaps(&backward));
        }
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
        // The center projects onto the edge from vertex 1 to vertex 2 at 2^-27 of its length from
        // vertex 1, so the weight of vertex 1 rounds to 1. The weight of vertex 0, opposite that
        // edge, stays zero, which leaves 0 for vertex 2: a weight of 2^-27 there would need a
        // negative weight of vertex 0. The stored u is vertex 1's, 0.5 from the projected one.
        let y = 0.5 + 2.0_f32.powi(-23);
        let far = 2.0_f32.powi(26);
        let m = mesh_with_uvs([[far, y + 2.0_f32.powi(-12)], [0.0, y], [far, y]]);
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert!(g.covered(0));
        let [b1, b2] = g.bary[0];
        assert_eq!(1.0 - b1 - b2, 0.0, "{b1} {b2}");
        let s = g.surface(&m, 0).unwrap();
        assert!((s.uv.x - 0.5).abs() <= 0.5, "{:?}", s.uv);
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

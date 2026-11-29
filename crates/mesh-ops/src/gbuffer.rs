//! The UV-space G-buffer: which triangle (and where on it) each texel of a texture set maps
//! to. Painting, compositing, baking and padding all work from this one buffer, so they agree
//! on which texel is which surface point.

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
    /// Texels written by more than one triangle (overlapping UVs).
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

/// Where the triangles that wrote a texel hold its center.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Contact {
    /// A triangle holds the center farther than the tolerance from every edge.
    Interior,
    /// Every triangle holds the center within the tolerance of an edge; their wedges are in the
    /// band's map.
    Boundary,
    /// The texel already counts as an overlap.
    Counted,
}

/// The angular wedge a triangle covers around a texel center on its boundary, as its start and
/// end directions counterclockwise (at most a half turn): a half-plane on an edge, the corner's
/// angle on a corner. The directions are the triangle's edge vectors, so two triangles that
/// share an edge or a corner give exactly opposite or equal vectors there.
type Wedge = (DVec2, DVec2);

#[derive(Clone, Copy)]
struct BoundaryHit {
    wedge: Wedge,
    /// The hit triangle's corners; for a corner hit, the corner at the wedge comes first.
    triangle: [DVec2; 3],
    corner: bool,
}

impl BoundaryHit {
    fn overlaps(self, other: Self) -> bool {
        #[cfg(test)]
        BOUNDARY_WORK.with(|work| work.set(work.get() + 1));
        let shared_corner = self.corner && other.corner && self.triangle[0] == other.triangle[0];
        let directions = [self.wedge.0, self.wedge.1, other.wedge.0, other.wedge.1];
        let ambiguous = |a: DVec2, b: DVec2| cross(a, b).abs() <= 1e-15 * ((a.x * b.y).abs() + (a.y * b.x).abs());
        if shared_corner && !(0..4).any(|i| (i + 1..4).any(|j| ambiguous(directions[i], directions[j]))) {
            wedges_overlap(self.wedge, other.wedge)
        } else {
            triangles_intersect(&self.triangle, &other.triangle)
        }
    }
}

#[cfg(test)]
thread_local! {
    static BOUNDARY_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy)]
struct Direction(DVec2, DVec2);

impl Direction {
    fn start(hit: BoundaryHit) -> Self {
        let [v, q, r] = hit.triangle;
        Self(v, if orientation(v, q, r) >= 0.0 { q } else { r })
    }
}

impl PartialEq for Direction {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Direction {}

impl PartialOrd for Direction {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Direction {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let half = |v: DVec2| v.y < self.0.y || (v.y == self.0.y && v.x < self.0.x);
        half(self.1).cmp(&half(other.1)).then_with(|| {
            let sign = orientation(self.0, self.1, other.1);
            if sign > 0.0 {
                std::cmp::Ordering::Less
            } else if sign < 0.0 {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
    }
}

type CornerWedges = std::collections::BTreeMap<Direction, Vec<BoundaryHit>>;

#[derive(Default)]
struct BoundaryHits {
    first: Option<BoundaryHit>,
    extra: Option<Box<BoundaryExtras>>,
}

#[derive(Default)]
struct BoundaryExtras {
    second: Option<BoundaryHit>,
    corners: std::collections::HashMap<[u64; 2], CornerWedges>,
    edges: Vec<BoundaryHit>,
    spatial: Vec<Option<BoundaryTree>>,
    center: DVec2,
}

impl BoundaryHits {
    fn insert(&mut self, hit: BoundaryHit, center: DVec2) -> bool {
        if let Some(first) = self.first {
            if first.overlaps(hit) {
                return true;
            }
            let extra = self.extra.get_or_insert_with(|| Box::new(BoundaryExtras { center, ..BoundaryExtras::default() }));
            let Some(second) = extra.second else {
                extra.second = Some(hit);
                return false;
            };
            if second.overlaps(hit) {
                return true;
            }
            self.first = None;
            extra.second = None;
            extra.store(first);
            extra.store(second);
            extra.store(hit);
            return false;
        }
        if let Some(extra) = self.extra.as_mut() {
            extra.insert(hit)
        } else {
            self.first = Some(hit);
            false
        }
    }
}

impl BoundaryExtras {
    fn insert(&mut self, hit: BoundaryHit) -> bool {
        let key = (hit.triangle[0] + DVec2::ZERO).to_array().map(f64::to_bits);
        if let Some(wedges) = self.corners.get(&key).filter(|_| hit.corner) {
            let start = Direction::start(hit);
            let before = wedges.range(..=start).next_back().or_else(|| wedges.last_key_value());
            let after = wedges.range(start..).next().or_else(|| wedges.first_key_value());
            if before.into_iter().chain(after).flat_map(|(_, hits)| hits).any(|earlier| earlier.overlaps(hit)) {
                return true;
            }
        }
        let ranges = spatial_ranges(hit, self.center);
        if self.spatial.iter().flatten().any(|tree| tree.overlaps(hit, ranges)) {
            return true;
        }
        self.store(hit);
        false
    }

    fn store(&mut self, hit: BoundaryHit) {
        if hit.corner {
            let key = (hit.triangle[0] + DVec2::ZERO).to_array().map(f64::to_bits);
            self.corners.entry(key).or_default().entry(Direction::start(hit)).or_default().push(hit);
        } else {
            self.edges.push(hit);
        }
        let mut entries = vec![(spatial_ranges(hit, self.center), hit)];
        for level in &mut self.spatial {
            if let Some(tree) = level.take() {
                entries.extend(tree.entries);
            } else {
                *level = Some(BoundaryTree::new(entries));
                return;
            }
        }
        self.spatial.push(Some(BoundaryTree::new(entries)));
    }
}

type SpatialRanges = [(f64, f64); 2];

fn spatial_ranges(hit: BoundaryHit, center: DVec2) -> SpatialRanges {
    let sides = std::array::from_fn::<_, 3, _>(|i| orientation(hit.triangle[i], hit.triangle[(i + 1) % 3], center));
    let pi = std::f64::consts::PI;
    if sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0) {
        return [(-pi, pi); 2];
    }
    let mut angles = hit.triangle.map(|p| (p - center).y.atan2((p - center).x));
    angles.sort_unstable_by(f64::total_cmp);
    let margin = 32.0 * f64::EPSILON;
    for i in 0..2 {
        if angles[i + 1] - angles[i] > pi {
            return [(-pi, angles[i] + margin), (angles[i + 1] - margin, pi)];
        }
    }
    let (lo, hi) = (angles[0] - margin, angles[2] + margin);
    if lo < -pi {
        [(-pi, hi), (lo + std::f64::consts::TAU, pi)]
    } else if hi > pi {
        [(-pi, hi - std::f64::consts::TAU), (lo, pi)]
    } else {
        [(lo, hi); 2]
    }
}

struct BoundaryNode {
    ranges: SpatialRanges,
    corner: Option<[u64; 2]>,
    children: Option<(usize, usize)>,
    entry: usize,
}

struct BoundaryTree {
    entries: Vec<(SpatialRanges, BoundaryHit)>,
    nodes: Vec<BoundaryNode>,
}

impl BoundaryTree {
    fn new(mut entries: Vec<(SpatialRanges, BoundaryHit)>) -> Self {
        let mut nodes = Vec::with_capacity(entries.len() * 2);
        Self::build(&mut entries, 0, &mut nodes);
        Self { entries, nodes }
    }

    fn build(entries: &mut [(SpatialRanges, BoundaryHit)], offset: usize, nodes: &mut Vec<BoundaryNode>) -> usize {
        let mut ranges = entries[0].0;
        let key = |hit: BoundaryHit| hit.corner.then(|| (hit.triangle[0] + DVec2::ZERO).to_array().map(f64::to_bits));
        let mut corner = key(entries[0].1);
        for &(bounds, hit) in &entries[1..] {
            for i in 0..2 {
                ranges[i] = (ranges[i].0.min(bounds[i].0), ranges[i].1.max(bounds[i].1));
            }
            if corner != key(hit) {
                corner = None;
            }
        }
        let index = nodes.len();
        nodes.push(BoundaryNode { ranges, corner, children: None, entry: offset });
        if entries.len() > 1 {
            let mid = entries.len() / 2;
            entries.select_nth_unstable_by(mid, |a, b| (a.0[0].0 + a.0[0].1).total_cmp(&(b.0[0].0 + b.0[0].1)));
            let (left, right) = entries.split_at_mut(mid);
            let children = (Self::build(left, offset, nodes), Self::build(right, offset + mid, nodes));
            nodes[index].children = Some(children);
        }
        index
    }

    fn overlaps(&self, hit: BoundaryHit, ranges: SpatialRanges) -> bool {
        let corner = hit.corner.then(|| (hit.triangle[0] + DVec2::ZERO).to_array().map(f64::to_bits));
        let mut pending = vec![0];
        while let Some(index) = pending.pop() {
            let node = &self.nodes[index];
            if corner.is_some() && node.corner == corner {
                continue;
            }
            if !ranges.iter().any(|a| node.ranges.iter().any(|b| a.0 <= b.1 && b.0 <= a.1)) {
                continue;
            }
            if let Some((left, right)) = node.children {
                pending.extend([left, right]);
            } else if self.entries[node.entry].1.overlaps(hit) {
                return true;
            }
        }
        false
    }
}

fn cross(a: DVec2, b: DVec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// The wedge around a texel center on edge `e0`–`e1` on the side of corner `c`.
fn edge_wedge(e0: DVec2, e1: DVec2, c: DVec2) -> BoundaryHit {
    let start = if edge(e0, e1, c) > 0.0 { e1 - e0 } else { e0 - e1 };
    BoundaryHit { wedge: (start, -start), triangle: [e0, e1, c], corner: false }
}

/// The wedge of the triangle's corner at `v` between its edges toward `q` and `r`.
fn corner_wedge(v: DVec2, q: DVec2, r: DVec2) -> BoundaryHit {
    let (a, b) = (q - v, r - v);
    BoundaryHit { wedge: if cross(a, b) >= 0.0 { (a, b) } else { (b, a) }, triangle: [v, q, r], corner: true }
}

/// Whether direction `x` lies strictly inside the open wedge.
fn strictly_inside((s, e): Wedge, x: DVec2) -> bool {
    cross(s, x) > 0.0 && cross(x, e) > 0.0
}

/// Whether the open wedges share any direction. Exact contact (opposite sides of a shared edge,
/// neighbors in a fan around a shared corner) gives equal or opposite edge vectors, whose cross
/// products are exactly zero, so it never counts; any positive crossing angle does.
fn wedges_overlap(w1: Wedge, w2: Wedge) -> bool {
    let same_start = cross(w1.0, w2.0) == 0.0 && w1.0.dot(w2.0) > 0.0;
    same_start || strictly_inside(w1, w2.0) || strictly_inside(w2, w1.0)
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

fn edge(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// The exact sign of [`edge`]`(a, b, p)`: 1.0 when `p` is left of `a → b`, -1.0 when it is right,
/// 0.0 when the three points are collinear, NaN for non-finite input. The products and sums are
/// carried exactly, so the result does not depend on rounding. Correct while no product of two
/// coordinates overflows `f64`.
pub(crate) fn orientation(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let fast = edge(a, b, p);
    let magnitude = ((b.x - a.x) * (p.y - a.y)).abs() + ((b.y - a.y) * (p.x - a.x)).abs();
    if fast.is_nan() || !magnitude.is_finite() {
        return f64::NAN;
    }
    if fast.abs() > 1e-15 * magnitude {
        return fast.signum();
    }
    // edge = bx·py − bx·ay − ax·py − by·px + by·ax + ay·px
    exact_sign(&[(b.x, p.y), (-b.x, a.y), (-a.x, p.y), (-b.y, p.x), (b.y, a.x), (a.y, p.x)], 0.0)
}

/// Returns whether the triangles intersect with positive area, using exact orientation signs.
pub(crate) fn triangles_intersect(a: &[DVec2; 3], b: &[DVec2; 3]) -> bool {
    let area = |t: &[DVec2; 3]| orientation(t[0], t[1], t[2]);
    let (area_a, area_b) = (area(a), area(b));
    if area_a == 0.0 || area_b == 0.0 {
        return false;
    }
    for (triangle, other, sign) in [(a, b, area_a), (b, a, area_b)] {
        for edge in 0..3 {
            let (e0, e1) = (triangle[edge], triangle[(edge + 1) % 3]);
            if other.iter().all(|p| orientation(e0, e1, *p) * sign <= 0.0) {
                return false;
            }
        }
    }
    true
}

/// The exact sign of `constant` plus the sum of the products of up to six pairs: 1.0, -1.0 or
/// 0.0. Each product is split into its rounded value and its exact error, and the terms are summed
/// as a nonoverlapping expansion. Correct while no product overflows or underflows `f64`.
pub(crate) fn exact_sign(products: &[(f64, f64)], constant: f64) -> f64 {
    // Thirteen terms never need more than thirteen components.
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

fn unique_triangles(mesh: &Mesh, material: usize) -> Vec<usize> {
    let mut triangles = std::collections::BTreeSet::new();
    let count = mesh.triangle_count();
    for submesh in mesh.submeshes.iter().filter(|s| s.material == material) {
        let end = ((u64::from(submesh.start) + u64::from(submesh.count)) / 3).min(count as u64) as usize;
        triangles.extend((submesh.start / 3) as usize..end);
    }
    triangles.into_iter().collect()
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
        let bands = h.div_ceil(BAND) as usize;
        // Each triangle once, even when two of the material's submeshes list it; distinct
        // triangles with the same UVs still overlap.
        let triangles = unique_triangles(mesh, material);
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
        // The triangles of each band, in mesh order, as one list: band `i` holds
        // `bins[start[i]..start[i + 1]]`. A counting pass sizes the list before it is reserved.
        let mut start = vec![0usize; bands + 1];
        for &t in &triangles {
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
        for &t in &triangles {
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
                let mut contact: Vec<Contact> = vec![Contact::Interior; tri.len()];
                // Per texel, the wedges and edge lines of its boundary hits.
                let mut wedges: std::collections::HashMap<usize, BoundaryHits> = std::collections::HashMap::new();
                let row0 = bi as u32 * BAND;
                let rows = (tri.len() as u32) / w;
                let band = match (start.get(bi), start.get(bi + 1)) {
                    (Some(&s), Some(&e)) => bins.get(s..e).unwrap_or(&[]),
                    _ => &[],
                };
                for &t in band {
                    let Some([a, b, c]) = mesh.tri(t as usize) else { continue };
                    let (Some(&ua), Some(&ub), Some(&uc)) = (mesh.uvs.get(a), mesh.uvs.get(b), mesh.uvs.get(c)) else { continue };
                    // In f64, where the edge products of any finite f32 UVs neither overflow nor
                    // lose the triangle's area.
                    let dsize = size.as_dvec2();
                    let (pa, pb, pc) = (ua.as_dvec2() * dsize, ub.as_dvec2() * dsize, uc.as_dvec2() * dsize);
                    let area = edge(pa, pb, pc);
                    if area.abs() < 1e-12 {
                        continue;
                    }
                    let eps = -1e-6 * area.abs();
                    let x0 = pa.x.min(pb.x).min(pc.x).floor().max(0.0) as u32;
                    let x1 = (pa.x.max(pb.x).max(pc.x).ceil().min(f64::from(w)) as u32).min(w);
                    let y0 = (pa.y.min(pb.y).min(pc.y).floor().max(f64::from(row0)) as u32).max(row0);
                    let y1 = (pa.y.max(pb.y).max(pc.y).ceil().min(f64::from(row0 + rows)) as u32).min(row0 + rows);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let p = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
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
                            // triangles write it.
                            // Every edge within the tolerance contributes its wedge. Exact sides
                            // determine which triangle keeps the texel's surface attributes.
                            let side = |w: f64, e0: DVec2, e1: DVec2| if w <= -eps { orientation(e0, e1, p) * area.signum() } else { 1.0 };
                            let sides = [side(w0, pb, pc), side(w1, pc, pa), side(w2, pa, pb)];
                            let outside = sides.iter().any(|s| *s < 0.0);
                            let hit = match [w0, w1, w2].map(|w| w <= -eps) {
                                [false, false, false] => None,
                                [true, false, false] => Some(edge_wedge(pb, pc, pa)),
                                [false, true, false] => Some(edge_wedge(pc, pa, pb)),
                                [false, false, true] => Some(edge_wedge(pa, pb, pc)),
                                [true, true, false] => Some(corner_wedge(pc, pa, pb)),
                                [true, false, true] => Some(corner_wedge(pb, pc, pa)),
                                _ => Some(corner_wedge(pa, pb, pc)),
                            };
                            if let (Some(slot), Some(bw), Some(seen)) = (tri.get_mut(i), bary.get_mut(i), contact.get_mut(i)) {
                                let first = *slot == NO_TRI;
                                if first {
                                    *seen = match hit {
                                        Some(wedge) => {
                                            wedges.entry(i).or_default().insert(wedge, p);
                                            Contact::Boundary
                                        }
                                        None => Contact::Interior,
                                    };
                                } else if *seen != Contact::Counted {
                                    let conflict = match hit {
                                        None => true,
                                        Some(wedge) => *seen == Contact::Interior || wedges.entry(i).or_default().insert(wedge, p),
                                    };
                                    if conflict {
                                        overlaps += 1;
                                        *seen = Contact::Counted;
                                        wedges.remove(&i);
                                    }
                                }
                                // A triangle that holds the center keeps the texel.
                                if !first && outside {
                                    continue;
                                }
                                *slot = t;
                                let inv = 1.0 / area.abs();
                                *bw = [(w1 * inv) as f32, (w2 * inv) as f32];
                            }
                        }
                    }
                }
                overlaps
            })
            .sum();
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
    // In f64, so tiny and huge faces keep their normal instead of underflowing or overflowing.
    let (da, db, dc) = (pa.as_dvec3(), pb.as_dvec3(), pc.as_dvec3());
    let geo_nrm = (db - da).cross(dc - da).try_normalize().map_or(nrm, |n| n.as_vec3());
    let tan = *mesh.tangents.get(a)? * b0 + *mesh.tangents.get(b)? * b1 + *mesh.tangents.get(c)? * b2;
    let uv = *mesh.uvs.get(a)? * b0 + *mesh.uvs.get(b)? * b1 + *mesh.uvs.get(c)? * b2;
    let tdir = tan.truncate() - nrm * nrm.dot(tan.truncate());
    let tdir = tdir.try_normalize().unwrap_or_else(|| nrm.any_orthonormal_vector());
    let w = mesh.tangents.get(a).map(|t| if t.w < 0.0 { -1.0 } else { 1.0 }).unwrap_or(1.0);
    Some(Surface { pos, nrm, geo_nrm, tangent: tdir.extend(w), uv, tri: t })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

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
        // The same at a crossing angle of about 4e-8 radians.
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(-1.0, 0.5),
            Vec2::new(2.0, 0.5),
            Vec2::new(0.5, 1.0),
            Vec2::new(-1.0, 0.5 - d),
            Vec2::new(2.0, 0.5 + d),
            Vec2::new(0.5, 0.0),
        ];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
    }

    #[test]
    fn a_center_just_inside_one_triangle_and_on_anothers_edge_overlaps() {
        // The center (0.5, 0.5) lies on the first triangle's lower edge and 2^-24 inside the
        // second, under the inside test's tolerance.
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(-1.0, 0.5),
            Vec2::new(2.0, 0.5),
            Vec2::new(0.5, 1.0),
            Vec2::new(-1.0, 0.5 + d),
            Vec2::new(2.0, 0.5 + d),
            Vec2::new(0.5, 0.0),
        ];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv, vec![0, 1, 2, 3, 4, 5], "m").unwrap();
        assert_eq!(UvGBuffer::new(&m, 0, 1, 1).unwrap().overlaps, 1);
        // A shared edge 2^-24 from the center: the triangle the center lies outside of covers it
        // only within the tolerance, and the two do not overlap.
        let e = 0.5 - d;
        let uv = vec![Vec2::new(-1.0, e), Vec2::new(2.0, e), Vec2::new(0.5, 1.0), Vec2::new(0.5, 0.0)];
        for indices in [vec![0, 1, 2, 1, 0, 3], vec![1, 0, 3, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 4], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        }
        // Stacked copies that both hold the center only within the tolerance still overlap.
        let uv = vec![Vec2::new(-1.0, 0.5 + d), Vec2::new(2.0, 0.5 + d), Vec2::new(0.5, 1.0)];
        let m = Mesh::from_parts(vec![Vec3::ZERO; 3], None, uv, vec![0, 1, 2, 0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
        assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        // Collinear points are exact zeros; points on either side keep their sign.
        let (a, b) = (DVec2::new(-1.0, 0.5), DVec2::new(2.0, 0.5));
        assert_eq!(orientation(a, b, DVec2::new(0.5, 0.5)), 0.0);
        assert_eq!(orientation(a, b, DVec2::new(0.5, 0.5 + 2.0f64.powi(-50))), 1.0);
        assert_eq!(orientation(a, b, DVec2::new(0.5, 0.5 - 2.0f64.powi(-50))), -1.0);
        // An edge whose rounded difference is collinear with the point.
        let (a, b) = (DVec2::new(-1.0, 1.0 - 2.0f64.powi(-53)), DVec2::new(1.0, -1.0));
        assert_eq!(orientation(a, b, DVec2::ZERO), 1.0);
    }

    #[test]
    fn sloped_edges_across_a_narrow_gap_do_not_overlap() {
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(0.0, 0.5),
            Vec2::new(1.0, 0.5),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.0, 0.5 - 2.0 * d),
            Vec2::new(1.0, 0.5 - d),
            Vec2::new(0.5, 0.0),
        ];
        for indices in [vec![0, 1, 2, 3, 4, 5], vec![3, 4, 5, 0, 1, 2], vec![2, 1, 0, 5, 4, 3]] {
            for triangle in indices.as_chunks::<3>().0 {
                let single = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), triangle.to_vec(), "m").unwrap();
                assert_eq!(UvGBuffer::new(&single, 0, 1, 1).unwrap().covered_count(), 1);
            }
            let mesh = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            assert_eq!(UvGBuffer::new(&mesh, 0, 1, 1).unwrap().overlaps, 0);
        }
    }

    #[test]
    fn dense_grid_with_diagonals_through_every_center_rasterizes() {
        let side = 16u32;
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let base = uvs.len() as u32;
                let uv = |x: u32, y: u32| Vec2::new(x as f32 / side as f32, y as f32 / side as f32);
                uvs.extend([uv(x, y), uv(x + 1, y), uv(x + 1, y + 1), uv(x, y + 1)]);
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        let mesh = Mesh::from_parts(vec![Vec3::ZERO; uvs.len()], None, uvs, indices, "grid").unwrap();
        let buffer = UvGBuffer::new(&mesh, 0, side, side).unwrap();
        assert_eq!(buffer.covered_count(), (side * side) as usize);
        assert_eq!(buffer.overlaps, 0);
    }

    #[test]
    fn single_boundary_hit_entry_is_only_a_hit_and_pointer() {
        assert_eq!(std::mem::size_of::<BoundaryHits>(), std::mem::size_of::<BoundaryHit>() + std::mem::size_of::<Option<Box<BoundaryExtras>>>());
    }

    #[test]
    fn first_boundary_hit_stays_inline() {
        let center = DVec2::splat(0.5);
        for first in [corner_wedge(center, center + DVec2::X, center + DVec2::Y), edge_wedge(center, center + DVec2::X, center + DVec2::Y)] {
            let mut hits = BoundaryHits::default();
            assert!(!hits.insert(first, center));
            assert!(hits.first.is_some());
            assert!(hits.extra.is_none());
            assert!(hits.insert(first, center));
            assert!(hits.first.is_some());
            assert!(hits.extra.is_none());
        }
    }

    #[test]
    fn shared_edge_hits_allocate_collections_only_after_a_third_disjoint_hit() {
        let center = DVec2::splat(0.5);
        let first = edge_wedge(DVec2::ZERO, DVec2::ONE, DVec2::Y);
        let second = edge_wedge(DVec2::ZERO, DVec2::ONE, DVec2::X);
        let mut hits = BoundaryHits::default();
        assert!(!hits.insert(first, center));
        assert!(!hits.insert(second, center));
        let extra = hits.extra.as_ref().unwrap();
        assert_eq!(extra.corners.capacity(), 0);
        assert_eq!(extra.edges.capacity(), 0);
        assert_eq!(extra.spatial.capacity(), 0);
        assert!(hits.insert(first, center));
        assert!(hits.insert(second, center));
        assert_eq!(hits.extra.as_ref().unwrap().spatial.capacity(), 0);

        let mut hits = BoundaryHits::default();
        let corner = |a, b| corner_wedge(center, center + a, center + b);
        let first = corner(DVec2::X, DVec2::Y);
        let second = corner(DVec2::Y, -DVec2::X);
        let third = corner(-DVec2::X, -DVec2::Y);
        for hit in [first, second, third] {
            assert!(!hits.insert(hit, center));
        }
        assert!(!hits.extra.as_ref().unwrap().spatial.is_empty());
        for hit in [first, second, third] {
            assert!(hits.insert(hit, center));
        }
    }

    #[test]
    fn corner_candidates_use_exact_directions_after_promotion() {
        let center = DVec2::ONE;
        let end = DVec2::new(0.0, -2.0);
        let first = corner_wedge(center, DVec2::new(0.0, -1.5), end);
        let second = corner_wedge(center, end, DVec2::new(1.0, -2.0));
        let third = corner_wedge(center, DVec2::new(2.0, 1.0), DVec2::new(1.0, 2.0));
        let start = DVec2::new(5.0 * 2.0f64.powi(-56), -2.0 + 2.0f64.powi(-52));
        let query = corner_wedge(center, start, end);
        assert!(first.overlaps(query));
        assert!(!second.overlaps(query));
        assert!(!third.overlaps(query));
        let orders = [
            [first, second, third],
            [first, third, second],
            [second, first, third],
            [second, third, first],
            [third, first, second],
            [third, second, first],
        ];
        for order in orders {
            let mut hits = BoundaryHits::default();
            for hit in order {
                assert!(!hits.insert(hit, center));
            }
            assert!(hits.insert(query, center));
        }
    }

    #[test]
    fn rounded_wedge_starts_retain_every_boundary_hit() {
        let center = DVec2::splat(0.5 * 1023.0);
        let tiny = 2.0f64.powi(-58) * 1023.0;
        let first = corner_wedge(center, DVec2::ZERO, DVec2::new(0.0, tiny));
        let second = corner_wedge(center, DVec2::new(0.0, 2.0 * tiny), DVec2::new(0.0, 3.0 * tiny));
        let third = corner_wedge(center, DVec2::new(1023.0, 0.0), DVec2::splat(1023.0));
        assert!(Direction::start(first) != Direction::start(second));
        for order in [[first, second], [second, first]] {
            let mut hits = BoundaryHits::default();
            for hit in order {
                assert!(!hits.insert(hit, center));
            }
            assert!(hits.insert(first, center));
            assert!(hits.insert(second, center));
            assert!(!hits.insert(third, center));
            assert!(hits.insert(first, center));
            assert!(hits.insert(second, center));
        }
    }

    #[test]
    fn distinct_corner_fan_bounds_exact_boundary_comparisons() {
        let count = 512;
        let center = Vec2::splat(0.5);
        let step = std::f32::consts::TAU / count as f32;
        let direction = |angle: f32| Vec2::new(angle.cos(), angle.sin());
        let mut uvs = Vec::new();
        for i in 0..count {
            let angle = i as f32 * step;
            uvs.extend([
                center + direction(angle) * 0.001,
                center + direction(angle - step * 0.2) * 10_000.0,
                center + direction(angle + step * 0.2) * 10_000.0,
            ]);
        }
        let tips: std::collections::HashSet<_> = uvs.iter().step_by(3).map(|uv| uv.to_array().map(f32::to_bits)).collect();
        assert_eq!(tips.len(), count);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        for reverse in [false, true] {
            let mut mesh = Mesh {
                uvs: uvs.clone(),
                submeshes: vec![crate::SubMesh { name: "fan".into(), material: 0, start: 0, count: (count * 3) as u32 }],
                ..Mesh::default()
            };
            for k in (0..count).step_by(2).chain((1..count).step_by(2)) {
                let i = if reverse { count - 1 - k } else { k };
                mesh.indices.extend([i as u32 * 3, i as u32 * 3 + 1, i as u32 * 3 + 2]);
            }
            let (g, work) = pool.install(|| {
                BOUNDARY_WORK.with(|work| work.set(0));
                let g = UvGBuffer::new(&mesh, 0, 1, 1).unwrap();
                (g, BOUNDARY_WORK.with(std::cell::Cell::get))
            });
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
            assert!(work <= 2 * count, "{work} comparisons for {count} distinct tips");
            mesh.indices.extend([0, 1, 2]);
            mesh.submeshes[0].count += 3;
            assert_eq!(UvGBuffer::new(&mesh, 0, 1, 1).unwrap().overlaps, 1);
        }
    }

    #[test]
    fn shared_corner_fan_checks_only_neighboring_wedges() {
        let side = 1024;
        let mut rim = Vec::new();
        for i in 0..side {
            let x = -1.0 + 2.0 * f64::from(i) / f64::from(side);
            rim.push(DVec2::new(x, -1.0));
        }
        for i in 0..side {
            let y = -1.0 + 2.0 * f64::from(i) / f64::from(side);
            rim.push(DVec2::new(1.0, y));
        }
        for i in 0..side {
            let x = 1.0 - 2.0 * f64::from(i) / f64::from(side);
            rim.push(DVec2::new(x, 1.0));
        }
        for i in 0..side {
            let y = 1.0 - 2.0 * f64::from(i) / f64::from(side);
            rim.push(DVec2::new(-1.0, y));
        }
        let center = DVec2::splat(0.5);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        for reverse in [false, true] {
            let mut mesh = Mesh {
                uvs: std::iter::once(center.as_vec2()).chain(rim.iter().map(|p| (center + *p * 0.25).as_vec2())).collect(),
                submeshes: vec![crate::SubMesh { name: "fan".into(), material: 0, start: 0, count: (rim.len() * 3) as u32 }],
                ..Mesh::default()
            };
            for k in (0..rim.len()).step_by(2).chain((1..rim.len()).step_by(2)) {
                let i = if reverse { rim.len() - 1 - k } else { k };
                mesh.indices.extend([0, (i + 1) as u32, ((i + 1) % rim.len() + 1) as u32]);
            }
            let (g, work) = pool.install(|| {
                BOUNDARY_WORK.with(|work| work.set(0));
                let g = UvGBuffer::new(&mesh, 0, 1, 1).unwrap();
                (g, BOUNDARY_WORK.with(std::cell::Cell::get))
            });
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
            assert!(work <= 2 * rim.len(), "{work} comparisons for {} wedges", rim.len());
            mesh.indices.extend([0, 1, 2]);
            mesh.submeshes[0].count += 3;
            assert_eq!(UvGBuffer::new(&mesh, 0, 1, 1).unwrap().overlaps, 1);
        }
    }

    #[test]
    fn triangles_facing_away_across_a_narrow_gap_do_not_overlap() {
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(-1.0, 0.5 + d),
            Vec2::new(2.0, 0.5 + d),
            Vec2::new(0.5, 1.0),
            Vec2::new(-1.0, 0.5 - d),
            Vec2::new(2.0, 0.5 - d),
            Vec2::new(0.5, 0.0),
        ];
        for indices in [vec![0, 1, 2, 3, 4, 5], vec![3, 4, 5, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        }
    }

    #[test]
    fn triangles_with_disjoint_horizontal_bounds_do_not_overlap() {
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(0.0, 0.5 - 2.0 * d),
            Vec2::new(0.55, 0.5 - 2.0 * d),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.6, 0.5 - d),
            Vec2::new(1.0, 0.5 - d),
            Vec2::new(2.0f32.powi(21), 0.0),
        ];
        for indices in [vec![0, 1, 2], vec![3, 4, 5]] {
            let single = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            assert_eq!(UvGBuffer::new(&single, 0, 1, 1).unwrap().covered_count(), 1);
        }
        for indices in [vec![0, 1, 2, 3, 4, 5], vec![3, 4, 5, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 0));
        }
    }

    #[test]
    fn nearly_stacked_triangles_overlap_across_the_center() {
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(0.0, 0.5 - d),
            Vec2::new(1.0, 0.5 - d),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.0, 0.5 + d),
            Vec2::new(1.0, 0.5 + d),
            Vec2::new(0.5, 1.0),
        ];
        for indices in [vec![0, 1, 2, 3, 4, 5], vec![3, 4, 5, 0, 1, 2]] {
            let m = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        }
    }

    #[test]
    fn opposing_corner_tips_overlap_at_an_interior_center() {
        // Each tip reaches 2^-24 past the center, so both hits are corner hits with disjoint
        // wedges while the triangles overlap.
        let d = 2.0f32.powi(-24);
        let uv = vec![
            Vec2::new(0.5 - d, 0.5),
            Vec2::new(1.0, 0.25),
            Vec2::new(1.0, 0.75),
            Vec2::new(0.5 + d, 0.5),
            Vec2::new(0.0, 0.75),
            Vec2::new(0.0, 0.25),
        ];
        for indices in [vec![0, 1, 2, 3, 4, 5], vec![3, 4, 5, 0, 1, 2], vec![2, 1, 0, 5, 4, 3]] {
            let mesh = Mesh::from_parts(vec![Vec3::ZERO; 6], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&mesh, 0, 1, 1).unwrap();
            assert_eq!((g.covered_count(), g.overlaps), (1, 1));
        }
    }

    #[test]
    fn corners_meet_without_overlap_and_a_texel_counts_once() {
        // A 2×2 grid of quads at 3×3 puts the middle texel center on the shared grid vertex.
        let g = UvGBuffer::new(&crate::primitives::plane(2.0, 2), 0, 3, 3).unwrap();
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
    }

    #[test]
    fn a_triangle_listed_twice_is_rasterized_once() {
        let uv = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2], "m").unwrap();
        let once = m.submeshes[0].clone();
        m.submeshes.push(once);
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert!(g.covered_count() > 0);
        assert_eq!(g.overlaps, 0);
    }

    #[test]
    fn submesh_ranges_are_clamped_to_existing_triangles() {
        let mut m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, vec![Vec2::ZERO; 3], vec![0, 1, 2], "m").unwrap();
        m.submeshes[0].count = 30;
        assert_eq!(unique_triangles(&m, 0), vec![0]);
        m.submeshes[0].count = u32::MAX;
        assert_eq!(unique_triangles(&m, 0), vec![0]);
        m.submeshes[0].start = 3;
        assert!(unique_triangles(&m, 0).is_empty());
    }

    #[test]
    fn repeated_ranges_do_not_expand_the_triangle_allocation() {
        let mut m = primitives::plane(1.0, 1);
        let once = unique_triangles(&m, 0);
        let range = m.submeshes[0].clone();
        m.submeshes.extend(std::iter::repeat_n(range, 4096));
        m.validate().unwrap();
        let repeated = unique_triangles(&m, 0);
        assert_eq!(repeated, once);
        assert!(repeated.capacity() <= once.capacity().max(4));
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert!(g.covered_count() > 0);
        assert_eq!(g.overlaps, 0);
    }

    #[test]
    fn shared_corner_overlap_survives_rounded_wedge_directions() {
        let tiny = 2.0f32.powi(-58);
        let uv = vec![Vec2::ZERO, Vec2::new(0.0, 0.25), Vec2::splat(0.5), Vec2::new(0.0, tiny), Vec2::new(0.0, tiny * 2.0)];
        for (indices, inner_start) in [(vec![0, 1, 2, 3, 4, 2], 3), (vec![3, 4, 2, 0, 1, 2], 0)] {
            let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO, Vec3::X], None, uv.clone(), indices, "m").unwrap();
            let g = UvGBuffer::new(&m, 0, 1023, 1023).unwrap();
            let corner = 511 * 1023 + 511;
            assert!(g.covered(corner));
            let mut inner = m.clone();
            inner.submeshes[0].start = inner_start;
            inner.submeshes[0].count = 3;
            let covered = UvGBuffer::new(&inner, 0, 1023, 1023).unwrap().covered_count();
            assert!(covered > 0);
            assert_eq!(g.overlaps as usize, covered);
        }
    }

    #[test]
    fn large_finite_uvs_rasterize_without_overflow() {
        // Edge products of these UVs at 8 texels overflow f32.
        let uv = vec![Vec2::new(-1e37, -1e37), Vec2::new(3e37, -1e37), Vec2::new(-1e37, 3e37)];
        let m = Mesh::from_parts(vec![Vec3::ZERO, Vec3::X, Vec3::Y], None, uv, vec![0, 1, 2], "m").unwrap();
        let g = UvGBuffer::new(&m, 0, 8, 8).unwrap();
        assert_eq!(g.covered_count(), 64);
        for (i, [b1, b2]) in g.bary.iter().enumerate() {
            assert!(b1.is_finite() && b2.is_finite() && *b1 >= 0.0 && *b2 >= 0.0 && b1 + b2 <= 1.0, "texel {i}: {b1} {b2}");
        }
    }

    #[test]
    fn tiny_and_huge_triangles_keep_their_geometric_normal() {
        for s in [1e-20f32, 1e19] {
            let p = vec![Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(0.0, 0.0, -s)];
            let mut m = Mesh::from_parts(p, None, vec![Vec2::ZERO, Vec2::X, Vec2::Y], vec![0, 1, 2], "m").unwrap();
            m.normals = vec![Vec3::X; 3];
            let surface = surface_at(&m, 0, 0.25, 0.25).unwrap();
            assert!((surface.geo_nrm - Vec3::Y).length() < 1e-6, "scale {s}: {}", surface.geo_nrm);
        }
    }

    #[test]
    fn torus_surface_tangents_are_orthogonal_to_normals() {
        let m = primitives::torus(2.0, 0.5, 12, 8);
        let g = UvGBuffer::new(&m, 0, 64, 64).unwrap();
        assert!(g.covered_count() > 0);
        for i in 0..g.tri.len() {
            if let Some(s) = g.surface(&m, i) {
                assert!(s.nrm.dot(s.tangent.truncate()).abs() < 1e-4, "texel {i}: {s:?}");
            }
        }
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

//! Closed 2D contours grouped into outlines, and extruded, beveled meshes of outlines.
//!
//! Input contours are closed polylines (last point not repeated) in a plane with x right and y
//! down, as in a 2D layer. The mesh is in the same space: the front cap lies on the plane
//! (z = 0) and faces -z, the back cap lies at z = depth and faces +z. Each contour gets a ring of
//! vertices per profile step, inset from the contour by the bevel at a depth along the profile;
//! consecutive rings are joined by quads, and the caps are triangulated from the innermost front
//! and back rings with [`crate::triangulate::triangulate`]. Caps and walls share positions
//! exactly, so the mesh is closed when its vertices are welded by position. Positions are `f32`
//! in the outline's own coordinates.
//!
//! [`extrude`] and [`group_contours`] return an error for contours they cannot turn into a closed
//! solid. The `_best_effort` functions build a mesh from them, for callers that would rather draw
//! crossing, touching or folded contours than nothing.

use crate::triangulate::{
    Limits, MAX_OUTLINE_EXTENT, Work, check_limit, checked_polygon, cross, gather, is_over_limit, on_edge, over_limit, point_in, segments_cross,
    signed_area, triangulate_counted, try_collect, try_filled, try_vec,
};
use crate::{GeomError, Result};

type P = [f64; 2];

/// The profile of the bevel between a cap and the walls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BevelStyle {
    /// No bevel: the walls meet the caps at a right angle.
    #[default]
    None,
    /// A straight slope, in one step.
    Angular,
    /// A quarter circle scooped in, in six steps.
    Concave,
    /// A quarter circle bulging out towards the outline's corner, in six steps.
    Convex,
}

impl BevelStyle {
    pub const ALL: [BevelStyle; 4] = [BevelStyle::None, BevelStyle::Angular, BevelStyle::Concave, BevelStyle::Convex];

    /// (inset fraction 1 → 0, depth fraction 0 → 1) along the profile at `t` in 0..1.
    fn profile(self, t: f64) -> (f64, f64) {
        let th = t * std::f64::consts::FRAC_PI_2;
        match self {
            BevelStyle::None | BevelStyle::Angular => (1.0 - t, t),
            BevelStyle::Convex => (1.0 - th.sin(), 1.0 - th.cos()),
            // cos(pi / 2) is about 6e-17, not 0: end the profile on the wall exactly.
            BevelStyle::Concave if t >= 1.0 => (0.0, 1.0),
            BevelStyle::Concave => (th.cos(), th.sin()),
        }
    }

    fn steps(self) -> usize {
        match self {
            BevelStyle::None => 0,
            BevelStyle::Angular => 1,
            _ => 6,
        }
    }
}

/// How [`extrude`] shapes the outlines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtrudeParams {
    pub bevel: BevelStyle,
    /// Inset and depth of the bevel, in the outline's units: finite and 0 or more. A bevel deeper
    /// than half the extrusion is built at half the extrusion.
    pub bevel_depth: f64,
    /// Bevels of holes as a fraction of `bevel_depth`, from 0 to 1.
    pub hole_bevel: f64,
    /// Extrusion depth, in the outline's units: finite and greater than 0.
    pub depth: f64,
}

impl Default for ExtrudeParams {
    fn default() -> Self {
        ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 2.0, hole_bevel: 1.0, depth: 50.0 }
    }
}

impl ExtrudeParams {
    fn check(&self) -> Result<()> {
        let bad = |what: &str, v: f64, rule: &str| Err(GeomError::Invalid(format!("extrusion {what} {v} is not {rule}")));
        if !(self.depth.is_finite() && self.depth > 0.0) {
            return bad("depth", self.depth, "a finite positive number");
        }
        if !(self.bevel_depth.is_finite() && self.bevel_depth >= 0.0) {
            return bad("bevel depth", self.bevel_depth, "finite and 0 or more");
        }
        if !(0.0..=1.0).contains(&self.hole_bevel) {
            return bad("hole bevel", self.hole_bevel, "from 0 to 1");
        }
        Ok(())
    }
}

/// An outer contour with its holes.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub outer: Vec<P>,
    pub holes: Vec<Vec<P>>,
}

/// Groups closed contours into outlines by nesting depth: a contour inside an even number of
/// larger contours is an outer contour, and one inside an odd number is a hole of the innermost
/// containing outer contour. A larger contour counts as a container only when the whole contour
/// lies inside it or on its edges; overlapping contours that do not nest each count as a
/// container of what lies wholly inside them. Repeated consecutive points and a last point equal to the first are
/// removed, and contours left with fewer than three points or an area of 1e-9 or less are dropped.
///
/// A contour that touches a larger contour, at a point or along an edge, still counts as inside it,
/// so a hole can touch its outer contour. [`extrude`] and [`crate::triangulate::triangulate`]
/// reject contours that touch: such a hole has to be moved off its outer contour, or merged into
/// it, before the outline is extruded.
///
/// Overlapping contours can also give one outline a hole inside another of its holes: a contour
/// inside a hole and inside a second outer contour that overlaps the first is a hole of the
/// smallest outer contour holding it. [`extrude`] rejects nested holes, so the caller has to
/// resolve them first.
///
/// Where two contours have the same area after rounding, the one with the larger bounding box
/// is the larger. Where both the area and bounding box are equal, a contour that holds another
/// without being held by it is the larger.
///
/// Errors: `Invalid` for a non-finite point, for contours that together span more than 1e150
/// in x or y, past [`crate::triangulate::MAX_OUTLINE_VERTICES`] (the points of every contour),
/// past [`crate::triangulate::MAX_OUTLINE_CONTOURS`] (the contours left after dropping) and
/// past [`crate::triangulate::MAX_OUTLINE_WORK`]. [`group_largest_contours`] keeps the largest
/// contours instead of returning an error for too many.
pub fn group_contours<C: AsRef<[P]>>(contours: &[C]) -> Result<Vec<Outline>> {
    group(contours, &Limits::default(), false)
}

/// [`group_contours`], keeping the [`crate::triangulate::MAX_OUTLINE_CONTOURS`] largest contours
/// (by area) in their order when more are left after dropping. A hole that is kept always keeps
/// its larger container.
pub fn group_largest_contours<C: AsRef<[P]>>(contours: &[C]) -> Result<Vec<Outline>> {
    group(contours, &Limits::default(), true)
}

/// [`group_largest_contours`] for contours that may overlap: a contour counts as inside every
/// contour of larger area that holds its first point, even where the two cross. Of two contours
/// whose areas round to the same value, one counts as larger only when its bounding box holds the
/// other's and is not the same box. A hole goes to the smallest outer contour that holds its first
/// point, and is left out when no outer contour does. A first point on an edge counts as inside
/// when the contour's inside lies next to it towards larger x, or towards larger y on a level edge.
///
/// Contours that nest without crossing or touching give the outlines of
/// [`group_largest_contours`].
///
/// As in [`group_largest_contours`], contours with an area of 1e-9 or less are dropped. This
/// includes a contour that crosses itself and whose loops cancel out in its signed area.
///
/// Errors: `Invalid` for a non-finite point, for contours that together span more than 1e150 in x
/// or y, past [`crate::triangulate::MAX_OUTLINE_VERTICES`] (the points of every contour), and past
/// [`crate::triangulate::MAX_OUTLINE_WORK`]. A contour with no first points of smaller contours
/// in its bounding box skips its edges. Each scanned edge costs one step, plus one for each of
/// those first points at a height the edge spans.
pub fn group_contours_best_effort<C: AsRef<[P]>>(contours: &[C]) -> Result<Vec<Outline>> {
    group_by_first_point(contours, &Limits::best_effort())
}

/// The contours worth grouping: finite, without repeated points, with three points or more and
/// area above 1e-9.
fn cleaned<C: AsRef<[P]>>(contours: &[C], limits: &Limits) -> Result<Vec<Vec<P>>> {
    let total = contours.iter().try_fold(0usize, |n, c| n.checked_add(c.as_ref().len())).unwrap_or(usize::MAX);
    check_limit("outline vertex count", total, limits.max_outline_vertices)?;
    let mut cs = Vec::new();
    for c in contours {
        let c = c.as_ref();
        if !c.iter().flatten().all(|v| v.is_finite()) {
            return Err(GeomError::Invalid("a contour point is not finite".into()));
        }
        let c = without_repeats(c, |a, b| a == b)?;
        if c.len() < 3 {
            continue;
        }
        // The extent of each contour is checked before its area, whose products overflow to NaN
        // for a contour wider than the limit.
        let (lo, hi) = bounds_of(&c);
        let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        if extent > MAX_OUTLINE_EXTENT {
            return Err(GeomError::Invalid(format!("the contours span {extent:e}, over {MAX_OUTLINE_EXTENT:e}")));
        }
        // `signed_area` gives twice the area.
        if signed_area(&c).abs() > 2e-9 {
            cs.try_reserve(1).map_err(|_| GeomError::OutOfMemory("contours"))?;
            cs.push(c);
        }
    }
    let (lo, hi) = bounds_of(cs.iter().flatten());
    let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if extent > MAX_OUTLINE_EXTENT {
        return Err(GeomError::Invalid(format!("the contours span {extent:e}, over {MAX_OUTLINE_EXTENT:e}")));
    }
    Ok(cs)
}

/// The lowest and highest x and y of `points` (infinite for none).
fn bounds_of<'a>(points: impl IntoIterator<Item = &'a P>) -> (P, P) {
    points
        .into_iter()
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
}

/// The lowest and highest x and y of contour `c`. Adding 0.0 makes -0.0 equal to 0.0 under
/// `total_cmp`.
fn contour_bounds(c: &[P]) -> [P; 2] {
    let [lo, hi] =
        c.iter().fold([[f64::MAX; 2], [f64::MIN; 2]], |[lo, hi], p| [[lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]]);
    [[lo[0] + 0.0, lo[1] + 0.0], [hi[0] + 0.0, hi[1] + 0.0]]
}

/// Orders contours by size: by area, and where the rounded areas are equal, by bounding box,
/// lower corners lower and upper corners higher first. A contour that holds another of the same
/// rounded area has a bounding box at least as large on every side, so it never orders below it.
/// `Equal` for the same area and box.
fn size_order((area_a, [lo_a, hi_a]): (f64, [P; 2]), (area_b, [lo_b, hi_b]): (f64, [P; 2])) -> std::cmp::Ordering {
    area_a
        .total_cmp(&area_b)
        .then(lo_b[0].total_cmp(&lo_a[0]))
        .then(lo_b[1].total_cmp(&lo_a[1]))
        .then(hi_a[0].total_cmp(&hi_b[0]))
        .then(hi_a[1].total_cmp(&hi_b[1]))
}

/// The `keep` largest of `cs`, in their order. Containers rank before contours they strictly
/// hold when their rounded areas and bounding boxes are equal.
fn largest(cs: Vec<Vec<P>>, keep: usize, work: &mut Work) -> Result<Vec<Vec<P>>> {
    let size = try_collect(cs.iter().map(|c| (signed_area(c).abs(), contour_bounds(c))), "contour areas")?;
    let mut order = try_collect(0..cs.len(), "contour order")?;
    // Largest first, equal sizes in input order; an unstable sort allocates nothing.
    order.sort_unstable_by(|&a, &b| size_order(size[b], size[a]).then(a.cmp(&b)));
    let mut depth = try_filled(cs.len(), 0usize, "contour depths")?;
    let mut cuts = Vec::new();
    for tied in order.chunk_by_mut(|&a, &b| size_order(size[a], size[b]).is_eq()) {
        for (i, &a) in tied.iter().enumerate() {
            for &b in &tied[i + 1..] {
                work.add((cs[a].len() as u64).saturating_mul(cs[b].len() as u64).saturating_mul(6))?;
                let ab = holds(&cs[a], &cs[b], &mut cuts, work)?;
                let ba = holds(&cs[b], &cs[a], &mut cuts, work)?;
                if ab && !ba {
                    depth[b] += 1;
                } else if ba && !ab {
                    depth[a] += 1;
                }
            }
        }
        tied.sort_unstable_by_key(|&i| (depth[i], i));
    }
    order.truncate(keep);
    order.sort_unstable();
    let mut cs = try_collect(cs.into_iter().map(Some), "contours")?;
    let mut kept = try_vec(order.len(), "contours")?;
    kept.extend(order.into_iter().filter_map(|i| cs[i].take()));
    Ok(kept)
}

/// Contours with their areas and bounding boxes, for containment tests.
struct Nest {
    cs: Vec<Vec<P>>,
    area: Vec<f64>,
    bounds: Vec<[P; 2]>,
}

impl Nest {
    /// The larger contours that hold all of contour `i` and that `only` accepts: every point of
    /// `i` lies inside or on the larger contour, no edge of `i` crosses one of its edges, and
    /// each edge of `i`, cut at the larger contour's points that lie on it, has every piece inside
    /// the larger contour or along one of its edges. None of these tests depends on where `i`
    /// starts. The larger contour's bounding box has to hold `i`'s bounding box first.
    fn containers(&self, i: usize, only: impl Fn(usize) -> bool, work: &mut Work) -> Result<Vec<usize>> {
        let c = &self.cs[i];
        let [ilo, ihi] = self.bounds[i];
        work.add(self.cs.len() as u64)?;
        let mut out = Vec::new();
        let mut cuts = Vec::new();
        for j in 0..self.cs.len() {
            let [lo, hi] = self.bounds[j];
            let order = size_order((self.area[j], self.bounds[j]), (self.area[i], self.bounds[i]));
            if j == i || order.is_lt() || !only(j) || ilo[0] < lo[0] || ilo[1] < lo[1] || ihi[0] > hi[0] || ihi[1] > hi[1] {
                continue;
            }
            let d = &self.cs[j];
            // Each point of `i` against every edge of `d`, each edge of `i` against every edge
            // and every point of `d`; `holds` adds the pieces it tests. A contour of the same
            // rounded area and bounding box holds `i` only when `i` does not also hold it, so two
            // copies of one contour stay apart.
            work.add((c.len() as u64).saturating_mul(d.len() as u64).saturating_mul(if order.is_eq() { 6 } else { 3 }))?;
            if holds(d, c, &mut cuts, work)? && (order.is_gt() || !holds(c, d, &mut cuts, work)?) {
                out.try_reserve(1).map_err(|_| GeomError::OutOfMemory("contour containers"))?;
                out.push(j);
            }
        }
        Ok(out)
    }
}

/// Whether `p` lies inside the closed contour `c` or on one of its edges.
fn inside_or_on(p: P, c: &[P]) -> bool {
    let n = c.len();
    point_in(p, c) || (0..n).any(|k| on_edge(c[k], c[(k + 1) % n], p))
}

/// Whether the points of segment `p`-`q` just past `p` lie inside the closed contour `c`, by the
/// rule of [`point_in`] applied to `p + t (q - p)` for every `t` above 0 small enough. No point is
/// rounded: a vertex at `p`'s height counts as above when `q` is lower, and an edge whose line
/// passes through `p` takes the side of `q`. An edge whose line holds both `p` and `q` is not
/// counted.
fn leaves_inside(p: P, q: P, c: &[P]) -> bool {
    let n = c.len();
    let down = q[1] < p[1];
    let above = |v: P| if v[1] != p[1] { v[1] > p[1] } else { down };
    let mut inside = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (c[i], c[j]);
        if above(a) != above(b) {
            let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
            let s = cross(lo, hi, p);
            if (if s == 0.0 { cross(lo, hi, q) } else { s }) > 0.0 {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Whether contour `outer` holds all of contour `inner`, as [`Nest::containers`] tests it. An edge
/// of `inner` may meet `outer` at its vertices and run along its edges. Between two such contacts
/// the edge lies wholly inside `outer`, wholly outside it or along one of its edges. A piece whose
/// ends lie on one edge of `outer` runs along that edge; any other piece is tested just past its
/// first end ([`leaves_inside`]) without rounding a point onto it. `cuts` is scratch space for the
/// contacts along one edge.
fn holds(outer: &[P], inner: &[P], cuts: &mut Vec<(f64, P)>, work: &mut Work) -> Result<bool> {
    let (n, m) = (inner.len(), outer.len());
    let on_one_edge = |p: P, q: P| (0..m).any(|e| on_edge(outer[e], outer[(e + 1) % m], p) && on_edge(outer[e], outer[(e + 1) % m], q));
    for k in 0..n {
        let (a, b) = (inner[k], inner[(k + 1) % n]);
        if !inside_or_on(a, outer) || (0..m).any(|e| segments_cross(a, b, outer[e], outer[(e + 1) % m])) {
            return Ok(false);
        }
        // The points of `outer` on a-b, by where they lie along it, between a and b.
        let d = [b[0] - a[0], b[1] - a[1]];
        let along = |p: P| (p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1];
        cuts.clear();
        cuts.try_reserve(m + 2).map_err(|_| GeomError::OutOfMemory("contour containment"))?;
        cuts.push((f64::NEG_INFINITY, a));
        cuts.extend(outer.iter().filter(|&&v| v != a && v != b && on_edge(a, b, v)).map(|&v| (along(v), v)));
        cuts.push((f64::INFINITY, b));
        // Points that round to one projection keep their order along a-b: on one line, that is
        // the order of x in the direction of d, then of y in the direction of d.
        // Adding 0.0 makes -0.0 equal to 0.0 under `total_cmp`.
        let key = |p: P| [(if d[0] < 0.0 { -p[0] } else { p[0] }) + 0.0, (if d[1] < 0.0 { -p[1] } else { p[1] }) + 0.0];
        cuts.sort_unstable_by(|x, y| {
            x.0.total_cmp(&y.0).then_with(|| {
                let (kx, ky) = (key(x.1), key(y.1));
                kx[0].total_cmp(&ky[0]).then(kx[1].total_cmp(&ky[1]))
            })
        });
        work.add((cuts.len() as u64).saturating_mul(m as u64))?;
        for w in cuts.windows(2) {
            let (p, q) = (w[0].1, w[1].1);
            if p == q {
                continue;
            }
            if !on_one_edge(p, q) && !leaves_inside(p, q, outer) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn group<C: AsRef<[P]>>(contours: &[C], limits: &Limits, keep_largest: bool) -> Result<Vec<Outline>> {
    let mut cs = cleaned(contours, limits)?;
    let mut work = Work::new(limits);
    if cs.len() > limits.max_outline_contours {
        if !keep_largest {
            check_limit("outline contour count", cs.len(), limits.max_outline_contours)?;
        }
        cs = largest(cs, limits.max_outline_contours, &mut work)?;
    }
    let n = cs.len();
    let area = try_collect(cs.iter().map(|c| signed_area(c).abs()), "contour areas")?;
    let bounds = try_collect(cs.iter().map(|c| contour_bounds(c)), "contour bounds")?;
    let nest = Nest { cs, area, bounds };
    // Depth is the count of containers, so overlapping (non-nested) paths keep every container
    // they sit inside.
    let mut depth = try_vec(n, "contour depths")?;
    for i in 0..n {
        depth.push(nest.containers(i, |_| true, &mut work)?.len());
    }
    let even = |i: usize| depth[i] % 2 == 0;
    // A hole belongs to the innermost containing contour that is itself an outer contour: with
    // overlapping paths the smallest container can be a hole, which has no outline to take it.
    // Of containers that tie on size, the parent is the first in input order that strictly holds
    // none of the others, as the cutoff in [`largest`] ranks them.
    let size = |a: usize| (nest.area[a], nest.bounds[a]);
    let mut parent = try_vec(n, "contour parents")?;
    let mut cuts = Vec::new();
    for i in 0..n {
        if even(i) {
            parent.push(None);
            continue;
        }
        let found = nest.containers(i, even, &mut work)?;
        let Some(&least) = found.iter().min_by(|&&a, &&b| size_order(size(a), size(b))) else {
            parent.push(None);
            continue;
        };
        let mut tied = found;
        tied.retain(|&a| size_order(size(a), size(least)).is_eq());
        let mut pick = tied[0];
        'next: for &a in &tied {
            for &b in &tied {
                if a == b {
                    continue;
                }
                work.add((nest.cs[a].len() as u64).saturating_mul(nest.cs[b].len() as u64).saturating_mul(6))?;
                if holds(&nest.cs[a], &nest.cs[b], &mut cuts, &mut work)? && !holds(&nest.cs[b], &nest.cs[a], &mut cuts, &mut work)? {
                    continue 'next;
                }
            }
            pick = a;
            break;
        }
        parent.push(Some(pick));
    }
    assemble(nest.cs, &depth, &parent)
}

/// Which contours hold the first point of which: a bit per pair.
struct FirstPoints {
    /// `u64` words per contour.
    words: usize,
    /// Bit `j` of row `i` is set when contour `j` holds the first point of contour `i`.
    bits: Vec<u64>,
}

impl FirstPoints {
    /// Tests every contour of `cs` against the larger ones, by the rule of [`point_in`]. `size` has
    /// each contour's area and bounding box; of two with the same rounded area, one is larger when
    /// its box holds the other's and differs from it. For each contour, collect the first points
    /// of smaller contours in its bounding box in height order. Each edge costs one step plus one
    /// for each of those points it spans by height. Skip the edges if there are no such points.
    fn new(cs: &[Vec<P>], size: &[(f64, [P; 2])], work: &mut Work) -> Result<FirstPoints> {
        let larger = |j: usize, i: usize| {
            let ((a, [alo, ahi]), (b, [blo, bhi])) = (size[j], size[i]);
            a > b || (a == b && size[j].1 != size[i].1 && (0..2).all(|k| alo[k] <= blo[k] && ahi[k] >= bhi[k]))
        };
        let words = cs.len().div_ceil(64);
        let mut bits = try_filled(cs.len() * words, 0u64, "contour containment")?;
        let mut order = try_collect(0..cs.len(), "contour order")?;
        order.sort_unstable_by(|&a, &b| cs[a][0][1].total_cmp(&cs[b][0][1]).then(a.cmp(&b)));
        let mut candidates = try_vec(cs.len(), "contour candidates")?;
        for (j, c) in cs.iter().enumerate() {
            let [lo, hi] = size[j].1;
            candidates.clear();
            candidates.extend(order.iter().copied().filter(|&i| {
                let p = cs[i][0];
                (0..2).all(|axis| (lo[axis]..=hi[axis]).contains(&p[axis])) && larger(j, i)
            }));
            if candidates.is_empty() {
                continue;
            }
            for (k, &a) in c.iter().enumerate() {
                let b = c[(k + 1) % c.len()];
                let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
                let from = candidates.partition_point(|&i| cs[i][0][1] < lo[1]);
                let to = candidates.partition_point(|&i| cs[i][0][1] < hi[1]);
                work.add((to - from) as u64 + 1)?;
                for &i in &candidates[from..to] {
                    if cross(lo, hi, cs[i][0]) > 0.0 {
                        bits[i * words + j / 64] ^= 1u64 << (j % 64);
                    }
                }
            }
        }
        Ok(FirstPoints { words, bits })
    }

    fn row(&self, i: usize) -> &[u64] {
        &self.bits[i * self.words..(i + 1) * self.words]
    }

    /// How many contours hold the first point of contour `i`.
    fn depth(&self, i: usize) -> usize {
        self.row(i).iter().map(|word| word.count_ones() as usize).sum()
    }

    /// The contours that hold the first point of contour `i`, in input order.
    fn holders(&self, i: usize) -> impl Iterator<Item = usize> {
        let words = self.row(i).iter().enumerate().filter(|(_, word)| **word != 0);
        words.flat_map(|(w, &word)| (0..64usize).filter(move |&b| (word >> b) & 1 == 1).map(move |b| w * 64 + b))
    }
}

/// [`group_contours_best_effort`] with the given limits.
fn group_by_first_point<C: AsRef<[P]>>(contours: &[C], limits: &Limits) -> Result<Vec<Outline>> {
    let mut cs = cleaned(contours, limits)?;
    let mut size = try_collect(cs.iter().map(|c| (signed_area(c).abs(), contour_bounds(c))), "contour sizes")?;
    if cs.len() > limits.max_outline_contours {
        let mut order = try_collect(0..cs.len(), "contour order")?;
        // Largest first, equal sizes in input order; an unstable sort allocates nothing.
        order.sort_unstable_by(|&a, &b| size_order(size[b], size[a]).then(a.cmp(&b)));
        order.truncate(limits.max_outline_contours);
        order.sort_unstable();
        size = try_collect(order.iter().map(|&i| size[i]), "contour sizes")?;
        cs = try_collect(order.iter().map(|&i| std::mem::take(&mut cs[i])), "contours")?;
    }
    let held = FirstPoints::new(&cs, &size, &mut Work::new(limits))?;
    let depth = try_collect((0..cs.len()).map(|i| held.depth(i)), "contour depths")?;
    let smallest = |i: usize| held.holders(i).filter(|&j| depth[j] % 2 == 0).min_by(|&a, &b| size_order(size[a], size[b]));
    let parent = try_collect((0..cs.len()).map(|i| if depth[i] % 2 == 0 { None } else { smallest(i) }), "contour parents")?;
    assemble(cs, &depth, &parent)
}

/// The outlines of `cs`: contours of even `depth` are outer contours, and each of the others is a
/// hole of its `parent`, or left out without one.
fn assemble(cs: Vec<Vec<P>>, depth: &[usize], parent: &[Option<usize>]) -> Result<Vec<Outline>> {
    let n = cs.len();
    let even = |i: usize| depth[i].is_multiple_of(2);
    let mut outlines: Vec<Outline> = try_vec(n, "outlines")?;
    let mut slot = try_filled(n, usize::MAX, "outline slots")?;
    let mut order = try_collect(0..n, "contour order")?;
    // By depth, equal depths in input order; an unstable sort allocates nothing.
    order.sort_unstable_by_key(|&i| (depth[i], i));
    let mut cs = try_collect(cs.into_iter().map(Some), "contours")?;
    // Every outline gets its slot before any hole is attached.
    for &i in order.iter().filter(|&&i| even(i)) {
        slot[i] = outlines.len();
        outlines.push(Outline { outer: cs[i].take().unwrap_or_default(), holes: vec![] });
    }
    for &i in order.iter().filter(|&&i| !even(i)) {
        if let (Some(o), Some(h)) = (parent[i].and_then(|p| outlines.get_mut(slot[p])), cs[i].take()) {
            o.holes.try_reserve(1).map_err(|_| GeomError::OutOfMemory("outline holes"))?;
            o.holes.push(h);
        }
    }
    Ok(outlines)
}

struct Contour {
    pts: Vec<P>,
    /// Outward unit normal of edge i (pts[i] → pts[i+1]).
    edge_n: Vec<P>,
    /// Miter offset direction per vertex (outward, length ≥ 1).
    miter: Vec<P>,
    /// Smooth-shaded vertex (shallow corner).
    smooth: Vec<bool>,
    bevel: f64,
}

impl Contour {
    /// Whether the contour folds straight back at vertex `i`, or so nearly that the direction
    /// between its two edge normals can be made of rounding errors.
    fn folds_at(&self, i: usize) -> bool {
        let n = self.edge_n.len();
        let (n0, n1) = (self.edge_n[(i + n - 1) % n], self.edge_n[i]);
        (n0[0] + n1[0]).hypot(n0[1] + n1[1]) < 1e-12
    }
}

/// The points of `src` in the order of an outer contour or a hole, with their normals and offsets.
fn contour(src: &[P], outer: bool, bevel: f64) -> Result<Contour> {
    let mut pts = try_collect(src.iter().copied(), "contour points")?;
    // Outer counterclockwise (in x/y), holes clockwise: the outward normal is (dy, -dx).
    let ccw = signed_area(&pts) > 0.0;
    if ccw != outer {
        pts.reverse();
    }
    let n = pts.len();
    let edge_n = try_collect(
        (0..n).map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l = dx.hypot(dy).max(f64::MIN_POSITIVE);
            [dy / l, -dx / l]
        }),
        "contour normals",
    )?;
    let mut miter = try_filled(n, [0.0; 2], "contour miters")?;
    let mut smooth = try_filled(n, false, "contour shading")?;
    for i in 0..n {
        let (n0, n1) = (edge_n[(i + n - 1) % n], edge_n[i]);
        let d = n0[0] * n1[0] + n0[1] * n1[1];
        let s = [n0[0] + n1[0], n0[1] + n1[1]];
        let k = 1.0 + d;
        miter[i] = if k < 0.25 {
            // Very sharp corner: limit the miter (offset along the bisector, length 2.8).
            let l = s[0].hypot(s[1]).max(f64::MIN_POSITIVE);
            [s[0] / l * 2.8, s[1] / l * 2.8]
        } else {
            [s[0] / k, s[1] / k]
        };
        smooth[i] = d > 0.82; // < ~35° turn
    }
    Ok(Contour { pts, edge_n, miter, smooth, bevel })
}

/// Rings of a contour: (inset, z) from the front cap to the back cap.
fn rings(style: BevelStyle, bevel: f64, depth: f64) -> Result<Vec<(f64, f64)>> {
    let b = bevel.clamp(0.0, depth * 0.5);
    let steps = if b > 0.0 { style.steps() } else { 0 };
    let mut out = try_vec(2 * steps + 2, "contour rings")?;
    if steps == 0 {
        out.extend([(0.0, 0.0), (0.0, depth)]);
        return Ok(out);
    }
    out.extend((0..=steps).map(|k| {
        let (f, g) = style.profile(k as f64 / steps as f64);
        (b * f, b * g)
    }));
    // Skip a duplicate ring where the walls have zero height (bevel = depth / 2).
    let last = out[steps];
    let start = if (depth - last.1 - last.1).abs() <= 1e-12 * depth { 1 } else { 0 };
    for k in (0..=steps - start).rev() {
        let (i, z) = out[k];
        out.push((i, depth - z));
    }
    Ok(out)
}

/// Whether the profile segment from ring `k` to ring `k + 1` is a straight wall (no inset change).
fn is_wall(rs: &[(f64, f64)], k: usize) -> bool {
    rs[k].0 == rs[k + 1].0
}

/// A surface of an extruded mesh: the parts an app colors and shades separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutlineSurface {
    /// The front cap (on the plane, facing -z).
    Front,
    /// The beveled rings between the caps and the walls (front and back).
    Bevel,
    /// The straight walls.
    Side,
    /// The back cap.
    Back,
}

impl OutlineSurface {
    pub const ALL: [OutlineSurface; 4] = [OutlineSurface::Front, OutlineSurface::Bevel, OutlineSurface::Side, OutlineSurface::Back];

    /// Index into [`OutlineSurface::ALL`] (and into the meshes of [`extrude_surfaces`]).
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The triangles of an extruded outline. Normals are unit vectors; every UV is `(0, 0)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutlineMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl OutlineMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Reserves room for `vertices` and `triangles` more.
    fn reserve(&mut self, vertices: usize, triangles: usize) -> Result<()> {
        let ok = self.positions.try_reserve(vertices).is_ok()
            && self.normals.try_reserve(vertices).is_ok()
            && self.uvs.try_reserve(vertices).is_ok()
            && triangles.checked_mul(3).is_some_and(|i| self.indices.try_reserve(i).is_ok());
        if ok { Ok(()) } else { Err(GeomError::OutOfMemory("extruded mesh")) }
    }

    /// Adds a vertex; a position outside the `f32` range is an error.
    fn push(&mut self, pos: [f64; 3], n: [f64; 3]) -> Result<u32> {
        let p = pos.map(|v| v as f32);
        if !p.iter().all(|v| v.is_finite()) {
            return Err(GeomError::Invalid(format!("the extruded point {pos:?} is outside the f32 range")));
        }
        let l = n[0].hypot(n[1]).hypot(n[2]).max(f64::MIN_POSITIVE);
        self.positions.push(p);
        self.normals.push(n.map(|v| (v / l) as f32));
        self.uvs.push([0.0, 0.0]);
        // The vertex count was checked against `u32` before any vertex was added.
        Ok((self.positions.len() - 1) as u32)
    }
}

/// Builds the extruded mesh of `outlines`, as the module documentation describes.
///
/// Errors: `Invalid` for a parameter outside the range [`ExtrudeParams`] gives, an outline that
/// [`crate::triangulate::triangulate`] rejects, a bevel so wide that it turns a cap's contour
/// inside out or makes it cross itself or a hole, a point outside the `f32` range, neighboring
/// points that round to one `f32` position, contours that meet once rounded to `f32`, outlines
/// that are apart and meet once rounded to `f32`, a depth
/// that rounds to 0 in `f32`, a bevel step that rounds to no width in `f32`, a band triangle
/// that rounds to no area in `f32`, input past
/// [`crate::triangulate::MAX_OUTLINE_VERTICES`] (the points of every outline),
/// [`crate::triangulate::MAX_OUTLINE_CONTOURS`] (in one outline) or
/// [`crate::triangulate::MAX_OUTLINE_WORK`] (for the whole call), and an output of more than
/// [`crate::MAX_TRIANGLES`] vertices or triangles (counted before it is built).
pub fn extrude(outlines: &[Outline], p: &ExtrudeParams) -> Result<OutlineMesh> {
    Ok(build(outlines, p, &Limits::default(), false, 0.0)?.into_iter().next().unwrap_or_default())
}

/// [`extrude`] split by surface: one mesh per [`OutlineSurface`], in [`OutlineSurface::ALL`]
/// order. Together they hold the same triangles as [`extrude`].
pub fn extrude_surfaces(outlines: &[Outline], p: &ExtrudeParams) -> Result<[OutlineMesh; 4]> {
    let mut v = build(outlines, p, &Limits::default(), true, 0.0)?.into_iter();
    Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
}

/// Gap between stacked extrusions of one layer, in the outline's units: paint drawn later (a
/// stroke over its fill, an upper shape group) sits this much nearer the viewer per level, so
/// coplanar front caps do not fight in the depth buffer.
pub const STACK_GAP: f64 = 0.02;

/// [`extrude`] at stacking level `level` (0 = the bottom paint): the mesh moves
/// `level × STACK_GAP` towards -z. The largest level, `usize::MAX`, gives an offset near 3.7e17,
/// inside the `f32` range. The offset is added before the conversion to `f32`, and caps that it
/// rounds to one `f32` depth are an `Invalid` error.
pub fn extrude_stacked(outlines: &[Outline], p: &ExtrudeParams, level: usize) -> Result<OutlineMesh> {
    Ok(build(outlines, p, &Limits::default(), false, level as f64 * STACK_GAP)?.into_iter().next().unwrap_or_default())
}

/// [`extrude_surfaces`] at stacking level `level` (see [`extrude_stacked`]).
pub fn extrude_surfaces_stacked(outlines: &[Outline], p: &ExtrudeParams, level: usize) -> Result<[OutlineMesh; 4]> {
    let mut v = build(outlines, p, &Limits::default(), true, level as f64 * STACK_GAP)?.into_iter();
    Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
}

/// [`extrude_stacked`] for outlines whose contours may cross, touch, repeat points or fold, or
/// that a bevel is too wide for, such as small beveled text. The caps are triangulated with
/// [`crate::triangulate::triangulate_best_effort`], and every contour keeps its walls and bevels,
/// so the mesh can cross itself, have triangles without area or facing into the solid, and leave
/// edges open. `level` is the stacking level, 0 for a mesh that starts at z = 0. Caps that the
/// stacking offset rounds to one `f32` depth stay in the mesh. A contour whose bevel is less than
/// 1e-300 is built without a bevel.
///
/// For outlines that [`extrude_stacked`] accepts, the mesh is the same.
///
/// Of neighboring points that repeat or round to one `f32` position, the first is kept. A hole left
/// with fewer than three points is left out, and so is an outline whose outer contour is. A corner
/// where the contour folds straight back is not moved by the bevel, unless what is left of its
/// outline passes the checks of [`extrude_stacked`]. Past
/// [`crate::triangulate::MAX_OUTLINE_WORK`] steps for the caps of the whole call, they are built
/// from fans of triangles. The checks of outlines with such corners have a limit of the same size,
/// past which the corners are not moved.
///
/// Errors: `Invalid` for a parameter outside the range [`ExtrudeParams`] gives, a depth that is 0
/// in `f32`, a non-finite point, an outline wider or taller than 1e150, a point of the mesh
/// outside the `f32` range, input past [`crate::triangulate::MAX_OUTLINE_VERTICES`] (the points of
/// every outline) or [`crate::triangulate::MAX_OUTLINE_CONTOURS`] (in one outline), and an output
/// of more than [`crate::MAX_TRIANGLES`] vertices or triangles (counted before it is built).
/// Points of contours left out of the mesh are exempt from the `f32` range check.
pub fn extrude_best_effort(outlines: &[Outline], p: &ExtrudeParams, level: usize) -> Result<OutlineMesh> {
    Ok(build(outlines, p, &Limits::best_effort(), false, level as f64 * STACK_GAP)?.into_iter().next().unwrap_or_default())
}

/// [`extrude_best_effort`] split by surface: one mesh per [`OutlineSurface`], in
/// [`OutlineSurface::ALL`] order. Together they hold the same triangles as
/// [`extrude_best_effort`].
pub fn extrude_surfaces_best_effort(outlines: &[Outline], p: &ExtrudeParams, level: usize) -> Result<[OutlineMesh; 4]> {
    let mut v = build(outlines, p, &Limits::best_effort(), true, level as f64 * STACK_GAP)?.into_iter();
    Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
}

/// One outline's contours (outer first) with their rings.
struct Plan {
    cs: Vec<Contour>,
    rings: Vec<Vec<(f64, f64)>>,
}

impl Plan {
    /// Whether a bevel moves a corner where a contour folds straight back.
    fn moves_folds(&self) -> bool {
        self.cs.iter().zip(&self.rings).any(|(c, rs)| rs[0].0 > 0.0 && (0..c.pts.len()).any(|i| c.folds_at(i)))
    }

    /// Leaves every corner where a contour folds straight back where it is.
    fn keep_folds_in_place(&mut self) {
        for c in &mut self.cs {
            for i in 0..c.pts.len() {
                if c.folds_at(i) {
                    c.miter[i] = [0.0; 2];
                }
            }
        }
    }

    /// Vertices and triangles per [`OutlineSurface`].
    fn counts(&self) -> Option<[(usize, usize); 4]> {
        let mut out = [(0usize, 0usize); 4];
        let add = |slot: &mut (usize, usize), v: usize, t: usize| -> Option<()> {
            *slot = (slot.0.checked_add(v)?, slot.1.checked_add(t)?);
            Some(())
        };
        for (c, rs) in self.cs.iter().zip(&self.rings) {
            let n = c.pts.len();
            for k in 0..rs.len() - 1 {
                let s = if is_wall(rs, k) { OutlineSurface::Side } else { OutlineSurface::Bevel };
                add(&mut out[s.index()], n.checked_mul(4)?, n.checked_mul(2)?)?;
            }
        }
        // The caps' ring joins each hole through two extra points; ear clipping gives two
        // triangles fewer than its points.
        let points = self.cs.iter().try_fold(0usize, |s, c| s.checked_add(c.pts.len()))?;
        let tris = points.checked_add(2 * (self.cs.len() - 1))? - 2;
        add(&mut out[OutlineSurface::Front.index()], points, tris)?;
        add(&mut out[OutlineSurface::Back.index()], points, tris)?;
        Some(out)
    }
}

/// `c` without neighboring points that are the `same`, the last and first point included.
fn without_repeats(c: &[P], same: fn(P, P) -> bool) -> Result<Vec<P>> {
    let mut c = try_collect(c.iter().copied(), "contour")?;
    c.dedup_by(|b, a| same(*a, *b));
    while c.len() > 1 && c.first().zip(c.last()).is_some_and(|(a, b)| same(*a, *b)) {
        c.pop();
    }
    Ok(c)
}

/// Whether two points have the same `f32` position. Points outside the `f32` range have none.
fn same_in_f32(a: P, b: P) -> bool {
    a == b || a.iter().zip(&b).all(|(a, b)| *a as f32 == *b as f32 && (*a as f32).is_finite())
}

/// The contours of `o` that a best-effort call builds: finite, without neighboring points at one
/// `f32` position, whose edge would have a direction made of rounding errors, and with three
/// points or more. `None` when the outer contour is not one of them.
fn usable(o: &Outline, limits: &Limits) -> Result<Option<Outline>> {
    check_limit("outline contour count", o.holes.len().saturating_add(1), limits.max_outline_contours)?;
    let mut refs = try_vec(o.holes.len(), "outline holes")?;
    refs.extend(o.holes.iter().map(Vec::as_slice));
    gather(&o.outer, &refs, limits)?;
    let outer = without_repeats(&o.outer, same_in_f32)?;
    let mut holes = try_vec(o.holes.len(), "outline holes")?;
    for h in &o.holes {
        let h = without_repeats(h, same_in_f32)?;
        if h.len() >= 3 {
            holes.push(h);
        }
    }
    Ok(if outer.len() < 3 { None } else { Some(Outline { outer, holes }) })
}

/// Checks `o` and works out its contours and rings.
fn plan(o: &Outline, p: &ExtrudeParams, limits: &Limits, work: &mut Work) -> Result<Plan> {
    check_limit("outline contour count", o.holes.len().saturating_add(1), limits.max_outline_contours)?;
    if !limits.best_effort {
        let mut holes = try_vec(o.holes.len(), "outline holes")?;
        holes.extend(o.holes.iter().map(Vec::as_slice));
        checked_polygon(&o.outer, &holes, limits, work)?;
    }
    let mut cs = try_vec(o.holes.len() + 1, "outline contours")?;
    cs.push(contour(&o.outer, true, p.bevel_depth)?);
    for h in &o.holes {
        cs.push(contour(h, false, p.bevel_depth * p.hole_bevel)?);
    }
    let mut rings_of = try_vec(cs.len(), "contour rings")?;
    for c in &cs {
        // A bevel this small moves no point in f32, which a strict call rejects, and its profile
        // is too short to take a direction from.
        let bevel = if limits.best_effort && c.bevel < 1e-300 { 0.0 } else { c.bevel };
        rings_of.push(rings(p.bevel, bevel, p.depth)?);
    }
    let rings = rings_of;
    Ok(Plan { cs, rings })
}

/// Builds `plan` into a mesh that is dropped, with every check a strict call makes of one outline.
/// `limits` are strict, and the plan is within their vertex and triangle counts.
fn check_strictly(plan: &Plan, p: &ExtrudeParams, limits: &Limits, work: &mut Work, lift: f64) -> Result<()> {
    let Some((outer, holes)) = plan.cs.split_first() else { return Ok(()) };
    let mut refs = try_vec(holes.len(), "outline holes")?;
    refs.extend(holes.iter().map(|h| h.pts.as_slice()));
    checked_polygon(&outer.pts, &refs, limits, work)?;
    let (vertices, triangles) = plan.counts().unwrap_or_default().iter().fold((0, 0), |s, c| (s.0 + c.0, s.1 + c.1));
    let mut m = OutlineMesh::default();
    m.reserve(vertices, triangles)?;
    emit(&mut [m], false, plan, p, limits, work, lift)
}

/// Leaves the corners where a contour folds straight back in place in every plan that a strict
/// call rejects: the bevel would move them in a direction that can be made of rounding errors. A
/// plan that passes the strict checks keeps its corners, so its mesh is that of the strict call.
/// The checks have a work limit of their own, which a strict call for the same outlines would
/// also stay within.
fn settle_folds(plans: &mut [Plan], p: &ExtrudeParams, limits: &Limits, lift: f64) -> Result<()> {
    let strict = Limits { best_effort: false, ..*limits };
    let mut work = Work::new(&strict);
    for plan in plans.iter_mut().filter(|plan| plan.moves_folds()) {
        match check_strictly(plan, p, &strict, &mut work, lift) {
            Ok(()) => {}
            Err(GeomError::Invalid(_)) => plan.keep_folds_in_place(),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The extruded mesh in one piece (`split` false) or one per [`OutlineSurface`], moved `lift`
/// towards -z.
fn build(outlines: &[Outline], p: &ExtrudeParams, limits: &Limits, split: bool, lift: f64) -> Result<Vec<OutlineMesh>> {
    p.check()?;
    let total =
        outlines.iter().flat_map(|o| std::iter::once(&o.outer).chain(&o.holes)).try_fold(0usize, |n, c| n.checked_add(c.len())).unwrap_or(usize::MAX);
    check_limit("outline vertex count", total, limits.max_outline_vertices)?;
    let mut work = Work::new(limits);
    let mut plans = try_vec(outlines.len(), "outlines")?;
    if limits.best_effort {
        if !outlines.is_empty() && p.depth as f32 == 0.0 {
            return Err(GeomError::Invalid("the extrusion depth rounds to 0 in f32".into()));
        }
        for o in outlines {
            if let Some(o) = usable(o, limits)? {
                plans.push(plan(&o, p, limits, &mut work)?);
            }
        }
    } else {
        for o in outlines {
            plans.push(plan(o, p, limits, &mut work)?);
        }
        check_apart(outlines, &mut work)?;
    }
    let slot = |s: OutlineSurface| if split { s.index() } else { 0 };
    let mut counts = [(0usize, 0usize); 4];
    for plan in &plans {
        let c = plan.counts().ok_or_else(|| over_limit("vertex count", u64::MAX, limits.max_vertices as u64))?;
        for s in OutlineSurface::ALL {
            let (v, t) = (&mut counts[slot(s)], c[s.index()]);
            *v = (v.0.saturating_add(t.0), v.1.saturating_add(t.1));
        }
    }
    let vertices = counts.iter().fold(0usize, |s, c| s.saturating_add(c.0));
    check_limit("vertex count", vertices, limits.max_vertices.min(u32::MAX as usize))?;
    check_limit("triangle count", counts.iter().fold(0usize, |s, c| s.saturating_add(c.1)), limits.max_triangles)?;
    if limits.best_effort {
        settle_folds(&mut plans, p, limits, lift)?;
    }
    let mut out = try_vec(if split { 4 } else { 1 }, "extruded meshes")?;
    for &(v, t) in counts.iter().take(if split { 4 } else { 1 }) {
        let mut m = OutlineMesh::default();
        m.reserve(v, t)?;
        out.push(m);
    }
    for plan in &plans {
        emit(&mut out, split, plan, p, limits, &mut work, lift)?;
    }
    Ok(out)
}

/// Whether closed contours `a` and `b` touch: an edge of one crosses an edge of the other, or a
/// point of one lies on an edge of the other.
fn edges_meet(a: &[P], b: &[P]) -> bool {
    let (n, m) = (a.len(), b.len());
    let on = |p: P, c: &[P]| (0..c.len()).any(|k| on_edge(c[k], c[(k + 1) % c.len()], p));
    a.iter().any(|&p| on(p, b))
        || b.iter().any(|&p| on(p, a))
        || (0..n).any(|i| (0..m).any(|j| segments_cross(a[i], a[(i + 1) % n], b[j], b[(j + 1) % m])))
}

/// Whether the filled areas of outlines `a` and `b` meet: a contour of one touches a contour of
/// the other, or a point of one lies inside the other's outer contour and outside its holes.
fn outlines_meet(a: &Outline, b: &Outline) -> bool {
    fn contours(o: &Outline) -> impl Iterator<Item = &Vec<P>> {
        std::iter::once(&o.outer).chain(&o.holes)
    }
    let filled = |p: P, o: &Outline| point_in(p, &o.outer) && !o.holes.iter().any(|h| point_in(p, h));
    contours(a).any(|x| contours(b).any(|y| edges_meet(x, y)))
        || a.outer.first().is_some_and(|&p| filled(p, b))
        || b.outer.first().is_some_and(|&p| filled(p, a))
}

/// Rejects outlines that are apart in the input and meet once rounded to `f32`, where their walls
/// would share positions. Outlines that already meet or overlap in the input are left as they
/// are. Outlines are visited in order of their lowest stored x, and a pair is tested only when
/// their stored bounding boxes overlap.
fn check_apart(outlines: &[Outline], work: &mut Work) -> Result<()> {
    let round = |c: &[P]| try_collect(c.iter().map(|p| p.map(|v| f64::from(v as f32))), "stored contour");
    let stored = |o: &Outline| -> Result<Outline> {
        let mut holes = try_vec(o.holes.len(), "stored holes")?;
        for h in &o.holes {
            holes.push(round(h)?);
        }
        Ok(Outline { outer: round(&o.outer)?, holes })
    };
    let size = |o: &Outline| o.holes.iter().fold(o.outer.len() as u64, |s, h| s.saturating_add(h.len() as u64));
    let bounds = try_collect(outlines.iter().map(|o| contour_bounds(&o.outer).map(|p| p.map(|v| f64::from(v as f32)))), "outline bounds")?;
    let mut order = try_collect(0..outlines.len(), "outline order")?;
    order.sort_unstable_by(|&a, &b| bounds[a][0][0].total_cmp(&bounds[b][0][0]).then(a.cmp(&b)));
    for (k, &a) in order.iter().enumerate() {
        let [alo, ahi] = bounds[a];
        for &b in &order[k + 1..] {
            let [blo, bhi] = bounds[b];
            work.add(1)?;
            if blo[0] > ahi[0] {
                break;
            }
            if alo[1] > bhi[1] || blo[1] > ahi[1] {
                continue;
            }
            let (oa, ob) = (&outlines[a], &outlines[b]);
            // Each `outlines_meet` call tests every point of one outline against every edge of
            // the other in both directions, every edge pair for a crossing, and one point of each
            // against the other's contours: 3 * a * b + a + b steps, done twice.
            let (sa, sb) = (size(oa), size(ob));
            work.add(sa.saturating_mul(sb).saturating_mul(3).saturating_add(sa).saturating_add(sb).saturating_mul(2))?;
            if !outlines_meet(oa, ob) && outlines_meet(&stored(oa)?, &stored(ob)?) {
                return Err(GeomError::Invalid("outlines that are apart meet once rounded to f32".into()));
            }
        }
    }
    Ok(())
}

/// Adds one outline's walls, bevels and caps to `out`, moved `lift` towards -z.
fn emit(out: &mut [OutlineMesh], split: bool, plan: &Plan, p: &ExtrudeParams, limits: &Limits, work: &mut Work, lift: f64) -> Result<()> {
    let slot = |s: OutlineSurface| if split { s.index() } else { 0 };
    // Positions per contour per ring.
    let mut ring_pos: Vec<Vec<Vec<[f64; 3]>>> = try_vec(plan.cs.len(), "rings")?;
    for (c, rs) in plan.cs.iter().zip(&plan.rings) {
        let mut rings = try_vec(rs.len(), "rings")?;
        for &(inset, z) in rs {
            rings.push(try_collect(c.pts.iter().zip(&c.miter).map(|(q, m)| [q[0] - m[0] * inset, q[1] - m[1] * inset, z - lift]), "ring")?);
        }
        ring_pos.push(rings);
    }
    let tris = if limits.best_effort { cap_triangles(&ring_pos, limits, work)? } else { checked_cap_triangles(plan, &ring_pos, limits, work)? };
    let curved = matches!(p.bevel, BevelStyle::Concave | BevelStyle::Convex);
    for ((c, rs), pos) in plan.cs.iter().zip(&plan.rings).zip(&ring_pos) {
        for k in 0..rs.len() - 1 {
            let s = if is_wall(rs, k) { OutlineSurface::Side } else { OutlineSurface::Bevel };
            if let Some(m) = out.get_mut(slot(s)) {
                band(m, c, rs, pos, k, BandStyle { curved, best_effort: limits.best_effort })?;
            }
        }
    }
    for (front, nz) in [(true, -1.0), (false, 1.0)] {
        let Some(m) = out.get_mut(slot(if front { OutlineSurface::Front } else { OutlineSurface::Back })) else { continue };
        let base = m.positions.len() as u32;
        for pos in &ring_pos {
            let ring = if front { pos.first() } else { pos.last() };
            for &q in ring.into_iter().flatten() {
                m.push(q, [0.0, 0.0, nz])?;
            }
        }
        for t in &tris {
            let (a, b, c) = (base + t[0], base + t[1], base + t[2]);
            m.indices.extend(if front { [a, c, b] } else { [a, b, c] });
        }
    }
    Ok(())
}

/// The triangles of the caps, once every ring of the outline passes the checks of a strict call.
fn checked_cap_triangles(plan: &Plan, ring_pos: &[Vec<Vec<[f64; 3]>>], limits: &Limits, work: &mut Work) -> Result<Vec<[u32; 3]>> {
    let beveled = plan.rings.iter().any(|rs| rs[0].0 > 0.0);
    let too_wide = |e| match e {
        // A work-limit error keeps its own wording: the bevel's width did not cause it.
        GeomError::Invalid(why) if beveled && !is_over_limit(&why) => GeomError::Invalid(format!("the bevel is too wide for the outline: {why}")),
        e => e,
    };
    check_caps(&plan.cs, ring_pos, beveled, limits, work).map_err(too_wide)?;
    if beveled {
        check_bevel_rings(ring_pos, limits, work).map_err(too_wide)?;
    }
    check_f32_edges(&plan.rings, ring_pos)?;
    let tris = cap_triangles(ring_pos, limits, work)?;
    check_f32_walls(&plan.rings, ring_pos, limits, work)?;
    Ok(tris)
}

/// Rejects rings whose neighboring points round to one `f32` position, where the mesh would lose
/// an edge of the outline, caps whose planes round to one `f32` depth, any two rings of a
/// contour whose points round to the same `f32` positions, and bevel steps (`rings` changes the inset)
/// in which a point does not move in x or y once rounded to `f32`, whether or not it moved
/// before rounding. A wall step keeps its x and y.
fn check_f32_edges(rings: &[Vec<(f64, f64)>], ring_pos: &[Vec<Vec<[f64; 3]>>]) -> Result<()> {
    let f = |v: f64| v as f32;
    for (rs, pos) in rings.iter().zip(ring_pos) {
        let z = |r: Option<&Vec<[f64; 3]>>| r.and_then(|r| r.first()).map(|q| f(q[2]));
        if z(pos.first()) == z(pos.last()) {
            return Err(GeomError::Invalid("the extrusion depth rounds to 0 in f32".into()));
        }
        let flat = |a: &[f64; 3], b: &[f64; 3]| f(a[0]) == f(b[0]) && f(a[1]) == f(b[1]);
        // Any two rings, not only neighbors: rings from the front and back halves of a mirrored
        // bevel can round onto each other, and their bands would then cover the same surface.
        for (k, a) in pos.iter().enumerate() {
            if pos[k + 1..].iter().any(|b| a.iter().zip(b).all(|(p, q)| flat(p, q) && f(p[2]) == f(q[2]))) {
                return Err(GeomError::Invalid("two rings of the profile round to one f32 position".into()));
            }
        }
        for (k, pair) in pos.windows(2).enumerate() {
            if k + 1 < rs.len() && !is_wall(rs, k) && pair[0].iter().zip(&pair[1]).any(|(a, b)| flat(a, b)) {
                return Err(GeomError::Invalid("the bevel rounds to no width in f32".into()));
            }
        }
    }
    for ring in ring_pos.iter().flatten() {
        let n = ring.len();
        if (0..n).any(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a[0] as f32 == b[0] as f32 && a[1] as f32 == b[1] as f32
        }) {
            return Err(GeomError::Invalid("two neighboring outline points round to one f32 position".into()));
        }
    }
    Ok(())
}

/// The x and y of ring `k` of every contour (the last ring for a contour with fewer), rounded to
/// `f32` when `round` is set.
fn ring_contours(ring_pos: &[Vec<Vec<[f64; 3]>>], k: impl Fn(usize) -> usize, round: bool) -> Result<Vec<Vec<P>>> {
    let r = |v: f64| if round { f64::from(v as f32) } else { v };
    let mut contours: Vec<Vec<P>> = try_vec(ring_pos.len(), "contour rings")?;
    for (c, pos) in ring_pos.iter().enumerate() {
        let ring = pos.get(k(c)).or(pos.last()).map_or(&[][..], Vec::as_slice);
        contours.push(try_collect(ring.iter().map(|q| [r(q[0]), r(q[1])]), "contour ring")?);
    }
    Ok(contours)
}

/// An `Invalid` error from checking or triangulating the rounded contours, worded to say that
/// they meet once rounded to `f32`. A work-limit error keeps its own wording.
fn rounded_error(e: GeomError) -> GeomError {
    match e {
        GeomError::Invalid(why) if !is_over_limit(&why) => GeomError::Invalid(format!("the outline's contours meet once rounded to f32: {why}")),
        e => e,
    }
}

/// Rejects an outline whose wall contours (the ring with the least inset) cross or touch once
/// rounded to `f32`. When that ring is the front ring of every contour, [`cap_triangles`] has
/// checked it.
fn check_f32_walls(rings: &[Vec<(f64, f64)>], ring_pos: &[Vec<Vec<[f64; 3]>>], limits: &Limits, work: &mut Work) -> Result<()> {
    let wall = |c: usize| rings.get(c).and_then(|rs| rs.iter().enumerate().min_by(|a, b| a.1.0.total_cmp(&b.1.0))).map_or(0, |(k, _)| k);
    if (0..rings.len()).all(|c| wall(c) == 0) {
        return Ok(());
    }
    let contours = ring_contours(ring_pos, wall, true)?;
    let Some((outer, holes)) = contours.split_first() else { return Ok(()) };
    let mut refs = try_vec(holes.len(), "rounded holes")?;
    refs.extend(holes.iter().map(Vec::as_slice));
    checked_polygon(outer, &refs, limits, work).map_err(rounded_error)?;
    Ok(())
}

/// The triangles of the caps, from the front ring of every contour rounded to `f32`, the
/// positions the mesh stores, so every cap triangle faces the way its cap does once stored. A
/// rounded contour that winds the other way from its planned direction (outer counterclockwise,
/// holes clockwise) is an error: the walls keep the planned order, so the caps would face the
/// same way as the walls along their shared edges. A best-effort call accepts such a contour.
fn cap_triangles(ring_pos: &[Vec<Vec<[f64; 3]>>], limits: &Limits, work: &mut Work) -> Result<Vec<[u32; 3]>> {
    let contours = ring_contours(ring_pos, |_| 0, true)?;
    let Some((outer, holes)) = contours.split_first() else { return Ok(Vec::new()) };
    if !limits.best_effort && (signed_area(outer) <= 0.0 || holes.iter().any(|h| signed_area(h) >= 0.0)) {
        return Err(GeomError::Invalid("a cap contour turns inside out once rounded to f32".into()));
    }
    let mut refs = try_vec(holes.len(), "cap holes")?;
    refs.extend(holes.iter().map(Vec::as_slice));
    triangulate_counted(outer, &refs, limits, work).map_err(rounded_error)
}

/// Checks the caps at the outline's own precision: an inset edge that is reversed or has no
/// length (the bevel turns the contour inside out or collapses it) is an error, and with a bevel
/// the inset contours must not cross or touch.
fn check_caps(cs: &[Contour], ring_pos: &[Vec<Vec<[f64; 3]>>], beveled: bool, limits: &Limits, work: &mut Work) -> Result<()> {
    let contours = ring_contours(ring_pos, |_| 0, false)?;
    for (c, ring) in cs.iter().zip(&contours) {
        let n = c.pts.len();
        let turned = (0..n).any(|i| {
            let (a, b, p, q) = (c.pts[i], c.pts[(i + 1) % n], ring[i], ring[(i + 1) % n]);
            (b[0] - a[0]) * (q[0] - p[0]) + (b[1] - a[1]) * (q[1] - p[1]) <= 0.0
        });
        if turned {
            return Err(GeomError::Invalid("a cap contour turns inside out".into()));
        }
    }
    let Some((outer, holes)) = contours.split_first() else { return Ok(()) };
    if signed_area(outer) <= 0.0 || holes.iter().any(|h| signed_area(h) >= 0.0) {
        return Err(GeomError::Invalid("a cap contour turns inside out".into()));
    }
    if beveled {
        let mut refs = try_vec(holes.len(), "cap holes")?;
        refs.extend(holes.iter().map(Vec::as_slice));
        checked_polygon(outer, &refs, limits, work)?;
    }
    Ok(())
}

/// Rejects a ring between the caps that crosses or touches itself. When every contour has the
/// same number of rings, the rings at one step are checked together, so a ring that crosses
/// another contour's ring at the same step is rejected too. The caps are checked by
/// [`check_caps`].
fn check_bevel_rings(ring_pos: &[Vec<Vec<[f64; 3]>>], limits: &Limits, work: &mut Work) -> Result<()> {
    let steps = ring_pos.iter().map(Vec::len).max().unwrap_or(0);
    let same = ring_pos.iter().all(|r| r.len() == steps);
    for k in 1..steps.saturating_sub(1) {
        let contours = ring_contours(ring_pos, |_| k, false)?;
        if same {
            let Some((outer, holes)) = contours.split_first() else { return Ok(()) };
            let mut refs = try_vec(holes.len(), "bevel holes")?;
            refs.extend(holes.iter().map(Vec::as_slice));
            checked_polygon(outer, &refs, limits, work)?;
        } else {
            for (c, pos) in contours.iter().zip(ring_pos) {
                if k + 1 < pos.len() {
                    checked_polygon(c, &[], limits, work)?;
                }
            }
        }
    }
    Ok(())
}

/// Checks the two triangles of a band's quad as the mesh stores them and turns each corner normal
/// that points away from its triangle to the triangle's own normal. `outward` is the band's
/// outward direction there.
///
/// Errors: `Invalid` for a triangle without area, one that faces inward, and a corner normal that
/// no choice fits. The normals are unchanged after an error.
fn face_normals(m: &mut OutlineMesh, tris: [[u32; 3]; 2], outward: [f64; 3]) -> Result<()> {
    let face = |[a, b, c]: [[f64; 3]; 3]| {
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut faces = [[0.0; 3]; 2];
    for (t, g) in tris.iter().zip(&mut faces) {
        *g = face(t.map(|v| m.positions[v as usize].map(f64::from)));
        if *g == [0.0; 3] {
            return Err(GeomError::Invalid("a band triangle rounds to no area in f32".into()));
        }
        // A triangle whose winding turns once rounded to f32 would be drawn from inside the
        // solid.
        if dot(*g, outward) <= 0.0 {
            return Err(GeomError::Invalid("a band triangle turns inside out in f32".into()));
        }
    }
    let planned = tris.map(|t| t.map(|w| m.normals[w as usize]));
    // A corner normal that points away from its stored triangle takes the triangle's normal.
    for (t, g) in tris.iter().zip(faces) {
        for &w in t {
            let n = &mut m.normals[w as usize];
            if dot(n.map(f64::from), g) < 0.0 {
                let l = dot(g, g).sqrt();
                *n = g.map(|c| (c / l) as f32);
            }
        }
    }
    if tris.iter().zip(faces).any(|(t, g)| t.iter().any(|&w| dot(m.normals[w as usize].map(f64::from), g) < 0.0)) {
        for (&w, n) in tris.iter().flatten().zip(planned.iter().flatten()) {
            m.normals[w as usize] = *n;
        }
        return Err(GeomError::Invalid("a band triangle faces against its normals in f32".into()));
    }
    Ok(())
}

/// How [`band`] shades and checks its quads.
#[derive(Clone, Copy)]
struct BandStyle {
    /// Shade neighboring segments of the profile as one curve.
    curved: bool,
    /// Keep quads that fail [`face_normals`], with the normals of the planned surface.
    best_effort: bool,
}

/// The quads of one profile segment (ring `k` to ring `k + 1`) around contour `c`.
fn band(m: &mut OutlineMesh, c: &Contour, rs: &[(f64, f64)], pos: &[Vec<[f64; 3]>], k: usize, style: BandStyle) -> Result<()> {
    let wall = is_wall(rs, k);
    // Profile normal (outward weight, z weight) of segment k.
    let seg_n = |k: usize| -> (f64, f64) {
        let (i0, z0) = rs[k];
        let (i1, z1) = rs[k + 1];
        let (di, dz) = (i1 - i0, z1 - z0);
        let l = di.hypot(dz).max(f64::MIN_POSITIVE);
        (dz / l, di / l)
    };
    let base = seg_n(k);
    // Curved bevels: average with the neighboring bevel segments at shared rings.
    let blend = |k2: Option<usize>| -> (f64, f64) {
        match k2 {
            Some(k2) if style.curved && !wall && k2 < rs.len() - 1 && !is_wall(rs, k2) => {
                let o = seg_n(k2);
                (base.0 + o.0, base.1 + o.1)
            }
            _ => base,
        }
    };
    let (pa, pb) = (blend(k.checked_sub(1)), blend(Some(k + 1)));
    let n = c.pts.len();
    let vn = |v: usize, en: P| -> P {
        if c.smooth[v] {
            let m = c.miter[v];
            let l = m[0].hypot(m[1]).max(f64::MIN_POSITIVE);
            [m[0] / l, m[1] / l]
        } else {
            en
        }
    };
    let nrm = |xy: P, pr: (f64, f64)| [xy[0] * pr.0, xy[1] * pr.0, pr.1];
    for i in 0..n {
        let j = (i + 1) % n;
        let en = c.edge_n[i];
        let (ni, nj) = (vn(i, en), vn(j, en));
        // The outward normal of edge i-j in ring `r` as the mesh stores it, in f32. A smoothed
        // normal that points away from that face takes the face's normal instead, except in a
        // best-effort call whose bevel turned the edge around.
        let toward_face = |r: usize, v: P| -> P {
            let [a, b] = [pos[r][i], pos[r][j]].map(|p| [f64::from(p[0] as f32), f64::from(p[1] as f32)]);
            let f = [b[1] - a[1], a[0] - b[0]];
            let l = f[0].hypot(f[1]);
            let turned = style.best_effort && en[0] * f[0] + en[1] * f[1] <= 0.0;
            if l > 0.0 && !turned && v[0] * f[0] + v[1] * f[1] < 0.0 { [f[0] / l, f[1] / l] } else { v }
        };
        let ai = m.push(pos[k][i], nrm(toward_face(k, ni), pa))?;
        let aj = m.push(pos[k][j], nrm(toward_face(k, nj), pa))?;
        let bj = m.push(pos[k + 1][j], nrm(toward_face(k + 1, nj), pb))?;
        let bi = m.push(pos[k + 1][i], nrm(toward_face(k + 1, ni), pb))?;
        // The outward direction of this band: the edge's outward normal tilted by the profile.
        let checked = face_normals(m, [[ai, aj, bj], [ai, bj, bi]], nrm(en, base));
        if !style.best_effort {
            checked?;
        }
        m.indices.extend([ai, aj, bj, ai, bj, bi]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    // The public functions with the limits as a parameter, under the names the tests call.

    fn group_contours<C: AsRef<[P]>>(contours: &[C], limits: &Limits) -> Result<Vec<Outline>> {
        group(contours, limits, false)
    }

    fn group_largest_contours<C: AsRef<[P]>>(contours: &[C], limits: &Limits) -> Result<Vec<Outline>> {
        group(contours, limits, true)
    }

    fn extrude(outlines: &[Outline], p: &ExtrudeParams, limits: &Limits) -> Result<OutlineMesh> {
        Ok(build(outlines, p, limits, false, 0.0)?.into_iter().next().unwrap_or_default())
    }

    fn extrude_surfaces(outlines: &[Outline], p: &ExtrudeParams, limits: &Limits) -> Result<[OutlineMesh; 4]> {
        let mut v = build(outlines, p, limits, true, 0.0)?.into_iter();
        Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
    }

    fn extrude_stacked(outlines: &[Outline], p: &ExtrudeParams, level: usize, limits: &Limits) -> Result<OutlineMesh> {
        Ok(build(outlines, p, limits, false, level as f64 * STACK_GAP)?.into_iter().next().unwrap_or_default())
    }

    fn extrude_surfaces_stacked(outlines: &[Outline], p: &ExtrudeParams, level: usize, limits: &Limits) -> Result<[OutlineMesh; 4]> {
        let mut v = build(outlines, p, limits, true, level as f64 * STACK_GAP)?.into_iter();
        Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
    }

    /// Whether `r` is the `Invalid` error of a count over its limit, naming `what`.
    fn over<T>(r: &Result<T>, what: &str) -> bool {
        matches!(r, Err(GeomError::Invalid(why)) if why.starts_with(&format!("{what} ")) && why.contains("is over the limit of"))
    }

    #[test]
    fn the_public_functions_use_the_default_limits() {
        let sq = [square(10.0)];
        let p = ExtrudeParams::default();
        let l = Limits::default();
        assert_eq!(super::extrude(&sq, &p).unwrap(), extrude(&sq, &p, &l).unwrap());
        assert_eq!(super::extrude_surfaces(&sq, &p).unwrap(), extrude_surfaces(&sq, &p, &l).unwrap());
        assert_eq!(super::extrude_stacked(&sq, &p, 2).unwrap(), extrude_stacked(&sq, &p, 2, &l).unwrap());
        assert_eq!(super::extrude_surfaces_stacked(&sq, &p, 2).unwrap(), extrude_surfaces_stacked(&sq, &p, 2, &l).unwrap());
        let cs = [sq[0].outer.clone()];
        assert_eq!(super::group_contours(&cs).unwrap(), group_contours(&cs, &l).unwrap());
        assert_eq!(super::group_largest_contours(&cs).unwrap(), group_largest_contours(&cs, &l).unwrap());
    }

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    type EdgeUses = HashMap<(u32, u32), usize>;

    /// Edges of a mesh welded by position: (undirected edge → uses, directed edge → uses).
    fn edge_stats(m: &OutlineMesh) -> (EdgeUses, EdgeUses) {
        let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
        let ids: Vec<u32> = m
            .positions
            .iter()
            .map(|q| {
                let k = q.map(|v| (v + 0.0).to_bits());
                let n = weld.len() as u32;
                *weld.entry(k).or_insert(n)
            })
            .collect();
        let mut und = HashMap::new();
        let mut dir = HashMap::new();
        for t in m.indices.chunks(3) {
            let v = [ids[t[0] as usize], ids[t[1] as usize], ids[t[2] as usize]];
            if v[0] == v[1] || v[1] == v[2] || v[0] == v[2] {
                continue;
            }
            for k in 0..3 {
                let (a, b) = (v[k], v[(k + 1) % 3]);
                *und.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                *dir.entry((a, b)).or_insert(0) += 1;
            }
        }
        (und, dir)
    }

    fn assert_watertight(m: &OutlineMesh) {
        let (und, dir) = edge_stats(m);
        for (e, n) in &und {
            assert_eq!(*n, 2, "edge {e:?} used {n} times");
        }
        for (e, n) in &dir {
            assert_eq!(*n, 1, "directed edge {e:?} used {n} times (inconsistent winding)");
        }
    }

    /// Signed volume (positive when faces wind outward).
    fn volume(m: &OutlineMesh) -> f64 {
        m.indices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| m.positions[t[k] as usize].map(|v| v as f64));
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
            })
            .sum()
    }

    /// Vertex normals agree with the faces they belong to.
    fn assert_normals_outward(m: &OutlineMesh) {
        for t in m.indices.chunks(3) {
            let (a, b, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
            let f = cross3(sub(b, a), sub(c, a));
            if dot(f, f) < 1e-10 {
                continue;
            }
            for &i in t {
                let n = m.normals[i as usize];
                assert!((dot(n, n) - 1.0).abs() < 1e-3, "normal not unit");
                assert!(dot(f, n) > 0.0, "normal {n:?} faces away from triangle {f:?}");
            }
        }
    }

    fn z_range(m: &OutlineMesh) -> (f32, f32) {
        m.positions.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p[2]), hi.max(p[2])))
    }

    fn square(s: f64) -> Outline {
        Outline { outer: vec![[0.0, 0.0], [s, 0.0], [s, s], [0.0, s]], holes: vec![] }
    }

    fn ring_outline() -> Outline {
        let circle = |r: f64, n: usize| -> Vec<[f64; 2]> {
            (0..n).map(|i| (i as f64 / n as f64) * std::f64::consts::TAU).map(|a| [r * a.cos(), r * a.sin()]).collect()
        };
        Outline { outer: circle(100.0, 48), holes: vec![circle(50.0, 32)] }
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    /// A bar 100 long and 4 wide: a bevel over 2 turns its caps inside out.
    fn bar() -> Outline {
        Outline { outer: rect(0.0, 0.0, 100.0, 4.0), holes: vec![] }
    }

    #[test]
    fn best_effort_gives_the_strict_mesh_where_there_is_one() {
        let outlines = [ring_outline(), Outline { outer: rect(200.0, 0.0, 300.0, 100.0), holes: vec![rect(220.0, 20.0, 260.0, 60.0)] }];
        for bevel in BevelStyle::ALL {
            let p = ExtrudeParams { bevel, bevel_depth: 8.0, hole_bevel: 0.5, depth: 40.0 };
            assert_eq!(extrude_best_effort(&outlines, &p, 0).unwrap(), super::extrude(&outlines, &p).unwrap(), "{bevel:?}");
            assert_eq!(
                extrude_surfaces_best_effort(&outlines, &p, 3).unwrap(),
                super::extrude_surfaces_stacked(&outlines, &p, 3).unwrap(),
                "{bevel:?}"
            );
        }
    }

    #[test]
    fn best_effort_builds_a_bevel_wider_than_the_outline() {
        for bevel in [BevelStyle::Angular, BevelStyle::Concave, BevelStyle::Convex] {
            let narrow = ExtrudeParams { bevel, bevel_depth: 1.0, hole_bevel: 1.0, depth: 50.0 };
            let wide = ExtrudeParams { bevel_depth: 5.0, ..narrow };
            assert!(super::extrude(&[bar()], &wide).is_err(), "{bevel:?}");
            let (m, fits) = (extrude_best_effort(&[bar()], &wide, 0).unwrap(), super::extrude(&[bar()], &narrow).unwrap());
            assert_eq!((m.positions.len(), m.triangle_count()), (fits.positions.len(), fits.triangle_count()), "{bevel:?}");
            // The walls keep the outline.
            let x = m.positions.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| (lo.min(q[0]), hi.max(q[0])));
            assert_eq!(x, (0.0, 100.0), "{bevel:?}");
            assert!(m.normals.iter().all(|n| (dot(*n, *n) - 1.0).abs() < 1e-3), "{bevel:?}");
        }
    }

    #[test]
    fn a_folded_bevel_keeps_the_normals_of_its_slope() {
        let circle = |r: f64| (0..32).map(|i| f64::from(i) / 32.0 * std::f64::consts::TAU).map(|a| [r * a.cos(), r * a.sin()]).collect();
        let o = [Outline { outer: circle(3.0), holes: vec![] }];
        let fits = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 2.0, hole_bevel: 1.0, depth: 50.0 };
        let folds = ExtrudeParams { bevel_depth: 5.0, ..fits };
        assert!(super::extrude(&o, &folds).is_err());
        let bevel = OutlineSurface::Bevel.index();
        let (a, b) = (&extrude_surfaces_best_effort(&o, &folds, 0).unwrap()[bevel], &super::extrude_surfaces(&o, &fits).unwrap()[bevel]);
        assert_eq!(a.normals.len(), b.normals.len());
        assert!(a.normals.iter().zip(&b.normals).all(|(a, b)| dot(*a, *b) > 0.999));
    }

    #[test]
    fn best_effort_extrudes_contours_that_cross() {
        let p = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        // A slot that runs out through the bottom edge, and a hole that sticks out on the left.
        let slot = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [4.0, 10.0], [4.0, -2.0], [2.0, -2.0], [2.0, 10.0], [0.0, 10.0]];
        let notched = Outline { outer: rect(0.0, 0.0, 10.0, 10.0), holes: vec![rect(-2.0, 4.0, 3.0, 6.0)] };
        for o in [Outline { outer: slot, holes: vec![] }, notched] {
            let area = (signed_area(&o.outer).abs() - o.holes.iter().map(|h| signed_area(h).abs()).sum::<f64>()) * 0.5;
            assert!(super::extrude(std::slice::from_ref(&o), &p).is_err(), "{o:?}");
            let m = extrude_best_effort(std::slice::from_ref(&o), &p, 0).unwrap();
            assert!((volume(&m) - area * p.depth).abs() < 1e-3, "{} for {o:?}", volume(&m));
        }
    }

    #[test]
    fn best_effort_leaves_out_contours_without_three_points() {
        let p = ExtrudeParams::default();
        let sq = square(10.0);
        let repeats = vec![[0.0, 0.0], [0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        let messy = Outline { outer: repeats, holes: vec![vec![[1.0, 1.0], [2.0, 2.0], [2.0, 2.0]]] };
        let flat = Outline { outer: vec![[1.0, 1.0], [1.0, 1.0], [2.0, 2.0]], holes: vec![rect(0.0, 0.0, 1.0, 1.0)] };
        assert_eq!(extrude_best_effort(&[flat, messy], &p, 0).unwrap(), super::extrude(&[sq], &p).unwrap());
    }

    #[test]
    fn best_effort_takes_no_direction_from_rounding_errors() {
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 2.0, hole_bevel: 1.0, depth: 50.0 };
        // Two points a rounding error apart, in the middle of an edge and at the end of the list.
        let sq = |extra: &[(usize, P)]| {
            let mut outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [100.0, 100.0], [0.0, 100.0]];
            extra.iter().for_each(|&(at, q)| outer.insert(at, q));
            [Outline { outer, holes: vec![] }]
        };
        let doubled = sq(&[(3, [100.0 + 1e-9, 50.0]), (6, [-1e-60, 1e-60])]);
        assert!(super::extrude(&doubled, &p).is_err());
        assert_eq!(extrude_best_effort(&doubled, &p, 0).unwrap(), super::extrude(&sq(&[]), &p).unwrap());
        // A spike whose sides are not quite parallel once rounded: its tip stays where it is.
        let tip = [130.0, 77.0];
        let spike = [Outline {
            outer: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 47.0], tip, [100.0, 47.0 + 3e-14], [100.0, 100.0], [0.0, 100.0]],
            holes: vec![],
        }];
        let m = extrude_best_effort(&spike, &p, 0).unwrap();
        let right = m.positions.iter().map(|q| q[0]).fold(f32::MIN, f32::max);
        assert_eq!(right, tip[0] as f32);
        assert!(m.positions.iter().filter(|q| q[0] > 110.0).all(|q| q[1] == tip[1] as f32));
    }

    #[test]
    fn best_effort_keeps_the_miter_of_a_sharp_corner_that_the_strict_call_accepts() {
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 1e-15, hole_bevel: 1.0, depth: 1e-13 };
        let sharp = [Outline { outer: vec![[-1.0, 0.0], [0.0, 0.0], [-1.0, 1e-13]], holes: vec![] }];
        let strict = super::extrude(&sharp, &p).unwrap();
        // The bevel moves the tip of the caps inward.
        let tip = strict.positions.iter().zip(&strict.normals).filter(|(_, n)| n[2] == -1.0).map(|(q, _)| q[0]).fold(f32::MIN, f32::max);
        assert!(tip < 0.0, "{tip}");
        assert_eq!(extrude_best_effort(&sharp, &p, 0).unwrap(), strict);
        assert_eq!(extrude_surfaces_best_effort(&sharp, &p, 0).unwrap(), super::extrude_surfaces(&sharp, &p).unwrap());
    }

    #[test]
    fn normals_that_fit_no_choice_stay_as_planned() {
        // Two triangles that share the edge 0-2 and face away from each other, both a little
        // towards +z. The shared corners can face only one of them.
        let positions = vec![[0.0, 0.0, 0.0], [0.5, 0.0, -1.0], [0.0, 1.0, 0.0], [-0.5, 0.0, -1.0]];
        let planned = vec![[1.0, 0.0, 0.0]; 4];
        let mut m = OutlineMesh { positions, normals: planned.clone(), ..OutlineMesh::default() };
        let checked = face_normals(&mut m, [[0, 1, 2], [0, 2, 3]], [0.0, 0.0, 1.0]);
        assert_eq!(checked.unwrap_err().to_string(), "invalid mesh: a band triangle faces against its normals in f32");
        assert_eq!(m.normals, planned);
    }

    #[test]
    fn best_effort_keeps_the_parameter_and_size_checks() {
        let l = Limits::best_effort();
        let p = ExtrudeParams { bevel: BevelStyle::Angular, ..ExtrudeParams::default() };
        let invalid = |o: &[Outline], p: &ExtrudeParams| matches!(extrude_best_effort(o, p, 0), Err(GeomError::Invalid(_)));
        for bad in [
            ExtrudeParams { depth: 0.0, ..p },
            ExtrudeParams { depth: 1e-60, ..p },
            ExtrudeParams { bevel_depth: f64::NAN, ..p },
            ExtrudeParams { hole_bevel: 1.5, ..p },
        ] {
            assert!(invalid(&[bar()], &bad), "{bad:?}");
        }
        assert!(invalid(&[Outline { outer: vec![[0.0, 0.0], [f64::INFINITY, 0.0], [1.0, 1.0]], holes: vec![] }], &p));
        assert!(invalid(&[square(1e39)], &p));
        assert!(over(&extrude(&[bar()], &p, &Limits { max_outline_vertices: 3, ..l }), "outline vertex count"));
        assert!(over(&extrude(&[ring_outline()], &p, &Limits { max_outline_contours: 1, ..l }), "outline contour count"));
        assert!(over(&extrude(&[bar()], &p, &Limits { max_triangles: 10, ..l }), "triangle count"));
        // Without outlines there is nothing whose depth could round to 0.
        let none = ExtrudeParams { depth: 1e-60, ..p };
        assert_eq!(extrude_best_effort(&[], &none, 0).unwrap(), super::extrude(&[], &none).unwrap());
        // Bevels that move no point in f32 keep unit normals. Under 1e-300 there is no bevel.
        for (bevel_depth, triangles) in [(1e-60, 16), (1e-320, 0)] {
            let m = extrude_surfaces_best_effort(&[bar()], &ExtrudeParams { bevel_depth, ..p }, 0).unwrap();
            assert_eq!(m[OutlineSurface::Bevel.index()].triangle_count(), triangles, "{bevel_depth}");
            assert!(m.iter().flat_map(|m| &m.normals).all(|n| (dot(*n, *n) - 1.0).abs() < 1e-3), "{bevel_depth}");
        }
    }

    #[test]
    fn best_effort_keeps_caps_that_round_to_one_depth() {
        let thin = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 1e-7 };
        assert!(super::extrude_stacked(&[square(10.0)], &thin, 1000).is_err());
        let m = extrude_best_effort(&[square(10.0)], &thin, 1000).unwrap();
        let caps = |nz: f32| m.normals.iter().filter(|n| n[2] == nz).count();
        assert_eq!((m.triangle_count(), caps(-1.0), caps(1.0)), (12, 4, 4));
        assert!(m.positions.iter().all(|q| q[2] == m.positions[0][2]));
    }

    #[test]
    fn a_contour_past_the_work_limit_does_not_change_the_next_one() {
        let zig = (0..200).map(|i| [f64::from(i), f64::from(i % 2)]).chain([[199.0, -5.0], [0.0, -5.0]]).collect();
        let zig = Outline { outer: zig, holes: vec![] };
        let (p, tight) = (ExtrudeParams::default(), Limits { max_outline_work: 150, ..Limits::best_effort() });
        // The first contour uses none of the steps, and the ring's bridge takes 3 for each of its 48
        // outer points.
        let m = extrude_surfaces(&[zig.clone(), ring_outline()], &p, &tight).unwrap();
        assert!(over(&extrude(std::slice::from_ref(&zig), &p, &Limits { best_effort: false, ..tight }), "outline work"));
        assert_eq!(m[0].triangle_count(), 200 + 80);
        let sq = extrude_surfaces(&[square(10.0)], &p, &tight).unwrap();
        let both = extrude_surfaces(&[zig, square(10.0)], &p, &tight).unwrap();
        assert!(both[0].positions.ends_with(&sq[0].positions));
        let base = (both[0].positions.len() - sq[0].positions.len()) as u32;
        assert!(both[0].indices.ends_with(&sq[0].indices.iter().map(|i| i + base).collect::<Vec<_>>()));
    }

    #[test]
    fn best_effort_grouping_nests_by_the_first_point() {
        let nested = [rect(0.0, 0.0, 10.0, 10.0), rect(2.0, 2.0, 8.0, 8.0), rect(4.0, 4.0, 6.0, 6.0), rect(20.0, 0.0, 30.0, 10.0)];
        assert_eq!(group_contours_best_effort(&nested).unwrap(), super::group_contours(&nested).unwrap());
        // The second contour starts inside the first and leaves it.
        let (big, over) = (rect(0.0, 0.0, 10.0, 10.0), rect(5.0, 5.0, 15.0, 8.0));
        let crossing = [over.clone(), big.clone()];
        assert_eq!(super::group_contours(&crossing).unwrap().len(), 2);
        assert_eq!(group_contours_best_effort(&crossing).unwrap(), [Outline { outer: big.clone(), holes: vec![over.clone()] }]);
        // A first point on the left edge is inside, and one on the right edge is not.
        let touching = [big.clone(), rect(0.0, 4.0, 2.0, 6.0), vec![[10.0, 4.0], [10.0, 6.0], [8.0, 6.0], [8.0, 4.0]]];
        let right = Outline { outer: touching[2].clone(), holes: vec![] };
        assert_eq!(group_contours_best_effort(&touching).unwrap(), [Outline { outer: big.clone(), holes: vec![touching[1].clone()] }, right]);
        // Contours of one area stay apart, copies included.
        let equal = [big.clone(), rect(5.0, 5.0, 15.0, 15.0), big.clone()];
        assert!(group_contours_best_effort(&equal).unwrap().iter().zip(&equal).all(|(o, c)| o.outer == *c && o.holes.is_empty()));
        // A hole whose area rounds to that of its outer contour is still a hole.
        let e = 2f64.powi(-60);
        let snug = [rect(0.0, 0.0, 1.0, 1.0), rect(e, e, 1.0, 1.0)];
        assert_eq!(signed_area(&snug[0]), signed_area(&snug[1]));
        assert_eq!(group_contours_best_effort(&snug).unwrap(), [Outline { outer: snug[0].clone(), holes: vec![snug[1].clone()] }]);
        // A contour that starts inside a hole only has no outer contour to go to.
        let stray = [big.clone(), over.clone(), rect(12.0, 6.0, 13.0, 7.0)];
        assert_eq!(group_contours_best_effort(&stray).unwrap(), [Outline { outer: big, holes: vec![over] }]);
        assert!(matches!(group_contours_best_effort(&[[[0.0, f64::NAN], [1.0, 0.0], [1.0, 1.0]]]), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn best_effort_grouping_skips_edges_outside_disjoint_rectangles() {
        let sawtooth = (0..128).map(|i| [f64::from(i), 10.0 * f64::from(i % 2)]).chain([[127.0, -5.0], [0.0, -5.0]]).collect();
        let mut cs = vec![sawtooth];
        cs.extend((0..6).map(|i| {
            let x = 130.0 + 2.0 * f64::from(i);
            rect(x, 4.0, x + 1.0, 5.0)
        }));
        let limits = Limits { max_outline_work: 16, ..Limits::best_effort() };
        assert_eq!(group_by_first_point(&cs, &limits).unwrap(), super::group_contours(&cs).unwrap());
    }

    #[test]
    fn best_effort_grouping_handles_many_overlapping_contours() {
        let cs: Vec<Vec<P>> = (0..40).map(|i| rect(-f64::from(i) - 1.0, -f64::from(i) - 1.0, f64::from(i) + 1.0, f64::from(i) + 1.0)).collect();
        let l = Limits { max_outline_work: 10_000, ..Limits::best_effort() };
        assert!(over(&group_contours(&cs, &l), "outline work"));
        let outlines = group_by_first_point(&cs, &l).unwrap();
        assert_eq!(outlines, super::group_contours(&cs).unwrap());
        assert!(over(&group_by_first_point(&cs, &Limits { max_outline_work: 100, ..l }), "outline work"));
        // The largest contours are kept, in their order.
        let few = group_by_first_point(&cs, &Limits { max_outline_contours: 2, ..l }).unwrap();
        assert_eq!(few, [Outline { outer: cs[39].clone(), holes: vec![cs[38].clone()] }]);
        // Equal areas are ranked as `group_largest_contours` ranks them.
        let row = [rect(4.0, 0.0, 5.0, 1.0), rect(2.0, 0.0, 3.0, 1.0), rect(0.0, 0.0, 1.0, 1.0)];
        let two = Limits { max_outline_contours: 2, ..l };
        assert_eq!(group_by_first_point(&row, &two).unwrap(), group_largest_contours(&row, &two).unwrap());
        assert!(over(&group_by_first_point(&cs, &Limits { max_outline_vertices: 9, ..l }), "outline vertex count"));
    }

    #[test]
    fn contours_with_area_under_1e_9_are_dropped() {
        // Area 0.75e-9; `signed_area` gives 1.5e-9.
        let tiny = [[0.0, 0.0], [1e-3, 0.0], [0.0, 1.5e-6]];
        assert!(group_contours(&[tiny], &Limits::default()).unwrap().is_empty());
        let kept = [[0.0, 0.0], [1e-3, 0.0], [0.0, 3e-6]];
        assert_eq!(group_contours(&[kept], &Limits::default()).unwrap().len(), 1);
    }

    #[test]
    fn a_cap_that_turns_over_in_f32_is_an_error() {
        // In f32 the x offsets 0, 11 and 21 store as 0, 8 and 24, which reverses the triangle.
        let o = Outline { outer: vec![[100_000_000.0, 0.0], [100_000_011.0, 1.0], [100_000_021.0, 2.0]], holes: vec![] };
        let p = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        let e = extrude(std::slice::from_ref(&o), &p, &Limits::default());
        assert!(matches!(&e, Err(GeomError::Invalid(why)) if why.contains("inside out")), "{e:?}");
    }

    #[test]
    fn extrusion_is_watertight_with_outward_normals() {
        let l = Limits::default();
        for bevel in BevelStyle::ALL {
            for o in [square(100.0), ring_outline()] {
                let p = ExtrudeParams { bevel, bevel_depth: 8.0, hole_bevel: 0.5, depth: 40.0 };
                let m = extrude(std::slice::from_ref(&o), &p, &l).unwrap();
                assert_watertight(&m);
                assert_normals_outward(&m);
                assert!(volume(&m) > 0.0, "{bevel:?}: inward winding");
                let (lo, hi) = z_range(&m);
                assert!(lo.abs() < 1e-6 && (hi - 40.0).abs() < 1e-4);
            }
        }
        // Without a bevel the square block's volume is exact.
        let m = extrude(&[square(100.0)], &ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 }, &l).unwrap();
        assert!((volume(&m) - 100_000.0).abs() < 1e-2);
        // Front cap faces -z, back cap +z.
        assert!(m.normals.iter().any(|n| n[2] < -0.99) && m.normals.iter().any(|n| n[2] > 0.99));
    }

    #[test]
    fn holes_bridged_along_one_line_extrude_watertight() {
        let l = Limits::default();
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let h0 = vec![[5.0, 3.0], [7.0, 3.0], [7.0, 4.0], [5.0, 4.0]];
        let h1 = vec![[2.0, 3.0], [1.0, 3.0], [1.0, 1.0], [2.0, 1.0]];
        let outlines = group_contours(&[outer, h0, h1], &l).unwrap();
        assert_eq!(outlines.len(), 1);
        let m = extrude(&outlines, &ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 }, &l).unwrap();
        assert_watertight(&m);
        assert_normals_outward(&m);
        assert!((volume(&m) - 960.0).abs() < 1e-3, "{}", volume(&m));
    }

    #[test]
    fn bevels_shrink_the_caps() {
        let l = Limits::default();
        let sq = square(100.0);
        let m =
            extrude(std::slice::from_ref(&sq), &ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 10.0, hole_bevel: 1.0, depth: 50.0 }, &l)
                .unwrap();
        // Front cap vertices (z = 0) are inset by the bevel.
        let front: Vec<_> = m.positions.iter().filter(|p| p[2] == 0.0).collect();
        assert!(front.iter().all(|p| p[0] >= 9.999 && p[0] <= 90.001));
        // The widest ring (the walls) still reaches the outline.
        assert!(m.positions.iter().any(|p| p[0] == 0.0 && p[2] == 10.0));
        // Convex bevels have more profile steps than angular ones.
        let c = extrude(std::slice::from_ref(&sq), &ExtrudeParams { bevel: BevelStyle::Convex, bevel_depth: 10.0, hole_bevel: 1.0, depth: 50.0 }, &l)
            .unwrap();
        assert!(c.positions.len() > m.positions.len());
    }

    #[test]
    fn extrusions_split_into_front_bevel_side_and_back() {
        let l = Limits::default();
        let sq = square(100.0);
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 10.0, hole_bevel: 1.0, depth: 50.0 };
        let whole = extrude(std::slice::from_ref(&sq), &p, &l).unwrap();
        let parts = extrude_surfaces(std::slice::from_ref(&sq), &p, &l).unwrap();
        // The parts hold exactly the triangles of the whole mesh.
        assert_eq!(parts.iter().map(|m| m.triangle_count()).sum::<usize>(), whole.triangle_count());
        let [front, bevel, side, back] = &parts;
        // Caps: flat, at the plane (front, facing -z) and at the extrusion depth (back, +z).
        assert!(front.positions.iter().all(|q| q[2] == 0.0) && front.normals.iter().all(|n| n[2] < -0.99));
        assert!(back.positions.iter().all(|q| q[2] == 50.0) && back.normals.iter().all(|n| n[2] > 0.99));
        // Walls: the full outline, between the bevels (z 10..40), with sideways normals.
        assert!(side.positions.iter().all(|q| (10.0..=40.0).contains(&q[2])) && side.normals.iter().all(|n| n[2].abs() < 1e-6));
        assert!(side.positions.iter().any(|q| q[0] == 0.0));
        // Bevels: slanted between the caps and the walls, front and back.
        assert!(bevel.triangle_count() > 0 && bevel.normals.iter().all(|n| n[2].abs() > 0.1 && n[2].abs() < 0.99));
        assert!(bevel.positions.iter().any(|q| q[2] == 0.0) && bevel.positions.iter().any(|q| q[2] == 50.0));
        assert_eq!(OutlineSurface::ALL.map(OutlineSurface::index), [0, 1, 2, 3]);
        // Without a bevel there is nothing on the Bevel surface.
        let flat = extrude_surfaces(std::slice::from_ref(&sq), &ExtrudeParams { bevel: BevelStyle::None, ..p }, &l).unwrap();
        assert_eq!(flat[OutlineSurface::Bevel.index()].triangle_count(), 0);
        assert!(flat[OutlineSurface::Side.index()].triangle_count() > 0);
        // Stacked like `extrude_stacked`.
        let up = extrude_surfaces_stacked(std::slice::from_ref(&sq), &p, 2, &l).unwrap();
        assert!(up[0].positions.iter().all(|q| (q[2] + 2.0 * STACK_GAP as f32).abs() < 1e-6));
    }

    #[test]
    fn stacked_extrusions_move_towards_the_camera() {
        let l = Limits::default();
        let sq = square(10.0);
        let p = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        let base = extrude(std::slice::from_ref(&sq), &p, &l).unwrap();
        let up = extrude_stacked(std::slice::from_ref(&sq), &p, 3, &l).unwrap();
        assert_eq!(base.indices, up.indices);
        for (a, b) in base.positions.iter().zip(&up.positions) {
            assert!((a[2] - b[2] - 3.0 * STACK_GAP as f32).abs() < 1e-6);
            assert_eq!((a[0], a[1]), (b[0], b[1]));
        }
        // The largest level stays inside the f32 range.
        let deep = ExtrudeParams { depth: 1e12, ..p };
        let far = extrude_stacked(std::slice::from_ref(&sq), &deep, usize::MAX, &l).unwrap();
        assert!(far.positions.iter().all(|q| q[2].is_finite() && q[2] < 0.0));
        // Caps that the offset rounds onto one f32 depth are an error, not a flat mesh.
        // Near z = -20 at level 1000, f32 steps by about 1.9e-6.
        let thin = ExtrudeParams { depth: 1e-7, ..p };
        assert!(extrude_stacked(std::slice::from_ref(&sq), &thin, 0, &l).is_ok());
        assert!(matches!(extrude_stacked(std::slice::from_ref(&sq), &thin, 1000, &l), Err(GeomError::Invalid(_))));
        assert!(matches!(extrude_surfaces_stacked(std::slice::from_ref(&sq), &thin, 1000, &l), Err(GeomError::Invalid(_))));
        assert!(matches!(extrude_stacked(std::slice::from_ref(&sq), &p, usize::MAX, &l), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn extrusion_counts_its_output_before_building() {
        let l = Limits::default();
        let p = ExtrudeParams::default();
        let m = extrude(&[ring_outline()], &p, &l).unwrap();
        let parts = extrude_surfaces(&[ring_outline()], &p, &l).unwrap();
        let (v, t) = (m.positions.len(), m.triangle_count());
        assert_eq!(parts.iter().map(|m| m.positions.len()).sum::<usize>(), v);
        assert_eq!(m.normals.len(), v);
        assert_eq!(m.uvs.len(), v);
        assert!(extrude(&[ring_outline()], &p, &Limits { max_vertices: v, max_triangles: t, ..l }).is_ok());
        let too_large = |r: Result<OutlineMesh>, what: &str| assert!(over(&r, what), "{what}: {r:?}");
        too_large(extrude(&[ring_outline()], &p, &Limits { max_vertices: v - 1, ..l }), "vertex count");
        too_large(extrude(&[ring_outline()], &p, &Limits { max_triangles: t - 1, ..l }), "triangle count");
        too_large(extrude(&[ring_outline()], &p, &Limits { max_outline_vertices: 79, ..l }), "outline vertex count");
        too_large(extrude(&[ring_outline()], &p, &Limits { max_outline_work: 100, ..l }), "outline work");
        // Nothing to extrude gives an empty mesh.
        assert_eq!(extrude(&[], &p, &l).unwrap(), OutlineMesh::default());
    }

    #[test]
    fn a_work_limit_error_keeps_its_wording_on_a_bevel() {
        // Every work limit below the one the extrusion needs stops it with the limit's own error,
        // in whichever check the work runs out, the bevel and rounded-wall checks included.
        let l = Limits::default();
        for bevel in [BevelStyle::Angular, BevelStyle::Concave] {
            let p = ExtrudeParams { bevel, ..ExtrudeParams::default() };
            let mut w = 1u64;
            loop {
                match extrude(&[ring_outline()], &p, &Limits { max_outline_work: w, ..l }) {
                    Ok(_) => break,
                    r => assert!(over(&r, "outline work"), "{bevel:?} at {w}: {r:?}"),
                }
                w += w / 100 + 1;
            }
        }
    }

    #[test]
    fn a_concave_profile_ends_on_the_wall() {
        assert_eq!(BevelStyle::Concave.profile(1.0), (0.0, 1.0));
        assert_eq!(BevelStyle::Concave.profile(0.0), (1.0, 0.0));
        let rs = rings(BevelStyle::Concave, 2.0, 50.0).unwrap();
        assert_eq!(rs.len(), 14);
        assert_eq!(rs[6], (0.0, 2.0));
        assert_eq!(rs[7], (0.0, 48.0));
        assert!(is_wall(&rs, 6));
        // A bevel of half the depth leaves no wall and no repeated ring.
        assert_eq!(rings(BevelStyle::Concave, 25.0, 50.0).unwrap().len(), 13);
        assert_eq!(rings(BevelStyle::None, 2.0, 50.0).unwrap(), [(0.0, 0.0), (0.0, 50.0)]);
    }

    #[test]
    fn extrusion_rejects_invalid_parameters() {
        let l = Limits::default();
        let sq = [square(10.0)];
        let ok = ExtrudeParams::default();
        for p in [
            ExtrudeParams { depth: f64::NAN, ..ok },
            ExtrudeParams { depth: f64::INFINITY, ..ok },
            ExtrudeParams { depth: 0.0, ..ok },
            ExtrudeParams { depth: -1.0, ..ok },
            ExtrudeParams { bevel_depth: f64::NAN, ..ok },
            ExtrudeParams { bevel_depth: f64::INFINITY, ..ok },
            ExtrudeParams { bevel_depth: -1.0, ..ok },
            ExtrudeParams { hole_bevel: f64::NAN, ..ok },
            ExtrudeParams { hole_bevel: 1.5, ..ok },
            ExtrudeParams { hole_bevel: -0.1, ..ok },
        ] {
            assert!(matches!(extrude(&sq, &p, &l), Err(GeomError::Invalid(_))), "{p:?}");
        }
        // A depth that leaves the f32 range, and an outline outside it.
        assert!(matches!(extrude(&sq, &ExtrudeParams { depth: 1e39, ..ok }, &l), Err(GeomError::Invalid(_))));
        let far = Outline { outer: vec![[1e39, 0.0], [2e39, 0.0], [2e39, 1e39], [1e39, 1e39]], holes: vec![] };
        assert!(matches!(extrude(&[far], &ok, &l), Err(GeomError::Invalid(_))));
        // f32 steps by 8 near 1e8: a square of side 1 there loses its edges, one of side 16 keeps them.
        let at = |x: f64, s: f64| Outline { outer: vec![[x, 0.0], [x + s, 0.0], [x + s, s], [x, s]], holes: vec![] };
        assert!(matches!(extrude(&[at(1e8, 1.0)], &ok, &l), Err(GeomError::Invalid(_))));
        assert!(extrude(&[at(1e8, 16.0)], &ExtrudeParams { bevel_depth: 0.0, ..ok }, &l).is_ok());
        // A depth that rounds to 0 in f32 would put both caps on one plane.
        assert!(matches!(extrude(&sq, &ExtrudeParams { depth: 1e-50, ..ok }, &l), Err(GeomError::Invalid(_))));
        // A bevel deeper than half the extrusion is built at half the extrusion.
        let m =
            extrude(&[square(100.0)], &ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 30.0, hole_bevel: 1.0, depth: 20.0 }, &l).unwrap();
        assert!(m.positions.iter().filter(|q| q[2] == 0.0).all(|q| q[0] >= 9.999 && q[0] <= 90.001));
    }

    #[test]
    fn bevels_are_built_at_any_scale() {
        let l = Limits::default();
        for s in [1e-8, 1.0, 1e6] {
            let p = ExtrudeParams { bevel: BevelStyle::Concave, bevel_depth: s * 0.01, hole_bevel: 1.0, depth: s * 0.5 };
            let [front, bevel, side, back] = extrude_surfaces(&[square(s)], &p, &l).unwrap();
            assert_eq!(bevel.triangle_count(), 2 * 6 * 4 * 2, "{s}: six steps of four quads at each end");
            assert!(side.triangle_count() == 8 && front.triangle_count() == 2 && back.triangle_count() == 2, "{s}");
            assert!(side.normals.iter().all(|n| n[2] == 0.0), "{s}: walls stay walls");
            let whole = extrude(&[square(s)], &p, &l).unwrap();
            assert_watertight(&whole);
        }
        // A bevel under 1e-12 units is still a bevel when f32 can hold it at the outline's size.
        let tiny = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 1e-13, hole_bevel: 1.0, depth: 1e-8 };
        assert_eq!(extrude_surfaces(&[square(1e-8)], &tiny, &l).unwrap()[1].triangle_count(), 2 * 4 * 2);
        // Normals stay unit length on a very thin extrusion.
        let thin = extrude(&[square(1.0)], &ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 1e-30 }, &l).unwrap();
        assert!(thin.normals.iter().all(|n| (n[0].hypot(n[1]).hypot(n[2]) - 1.0).abs() < 1e-6), "{:?}", thin.normals);
        // A bevel narrower than the f32 step near 1e8 would leave no bevel in the mesh.
        let far = Outline { outer: vec![[1e8, 1e8], [1e8 + 64.0, 1e8], [1e8 + 64.0, 1e8 + 64.0], [1e8, 1e8 + 64.0]], holes: vec![] };
        let narrow = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 1.0, hole_bevel: 1.0, depth: 10.0 };
        assert!(matches!(extrude(&[far], &narrow, &l), Err(GeomError::Invalid(_))));
        // A hole 1 unit inside the outer wall near 1e8 meets that wall once rounded to f32.
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let near = Outline { outer: sq(1e8, 1e8, 64.0), holes: vec![sq(1e8 + 1.0, 1e8 + 8.0, 16.0)] };
        let flat = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        assert!(matches!(extrude(std::slice::from_ref(&near), &flat, &l), Err(GeomError::Invalid(_))));
        let apart = Outline { outer: sq(1e8, 1e8, 64.0), holes: vec![sq(1e8 + 16.0, 1e8 + 8.0, 16.0)] };
        assert!(extrude(&[apart], &flat, &l).is_ok());
    }

    #[test]
    fn malformed_outlines_and_wide_bevels_are_errors() {
        let l = Limits::default();
        let angular = |b: f64| ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: b, hole_bevel: 1.0, depth: 50.0 };
        let bow_tie = Outline { outer: vec![[0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]], holes: vec![] };
        assert!(matches!(extrude(&[bow_tie], &ExtrudeParams::default(), &l), Err(GeomError::Invalid(_))));
        let crossing = Outline { outer: square(10.0).outer, holes: vec![vec![[5.0, 5.0], [15.0, 5.0], [15.0, 6.0], [5.0, 6.0]]] };
        assert!(matches!(extrude(&[crossing], &ExtrudeParams::default(), &l), Err(GeomError::Invalid(_))));
        // An inset of 4 leaves a 2 × 2 cap; 5 collapses it and 6 turns it inside out.
        assert!(extrude(&[square(10.0)], &angular(4.0), &l).is_ok());
        for b in [5.0, 6.0, 10.0] {
            match extrude(&[square(10.0)], &angular(b), &l) {
                Err(GeomError::Invalid(why)) => assert!(why.contains("bevel"), "{why}"),
                other => panic!("bevel {b}: {other:?}"),
            }
        }
        // A hole's bevel that grows it into the outer contour's cap.
        let near = Outline { outer: square(10.0).outer, holes: vec![vec![[2.0, 2.0], [2.0, 8.0], [8.0, 8.0], [8.0, 2.0]]] };
        assert!(extrude(std::slice::from_ref(&near), &angular(0.5), &l).is_ok());
        assert!(matches!(extrude(&[near], &angular(1.5), &l), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn contours_group_into_outlines_by_nesting() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        // "O" (outer + hole) next to an island inside another hole.
        let g =
            group_contours(&[sq(0.0, 0.0, 10.0), sq(2.0, 2.0, 6.0), sq(20.0, 0.0, 10.0), sq(22.0, 2.0, 6.0), sq(24.0, 4.0, 2.0)], &Limits::default())
                .unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g.iter().map(|o| o.holes.len()).sum::<usize>(), 2);
    }

    #[test]
    fn overlapping_contours_keep_every_container_in_their_depth() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        // A and B overlap without nesting; C crosses A and lies wholly inside B, so only B holds
        // it: C is a hole of B, wherever C starts.
        let (a, b) = (rect(0.0, 0.0, 10.0, 10.0), rect(5.0, -2.0, 13.0, 8.0));
        let c = rect(9.0, 1.0, 12.0, 2.0);
        for start in 0..c.len() {
            let mut rotated = c.clone();
            rotated.rotate_left(start);
            let g = group_contours(&[a.clone(), b.clone(), rotated.clone()], &Limits::default()).unwrap();
            assert_eq!(g.len(), 2, "start {start}");
            let o = g.iter().find(|o| o.outer == b).unwrap();
            assert_eq!(o.holes, vec![rotated], "start {start}");
        }
        // A square whose first point lies inside an L but which crosses its notch, inside the
        // L's bounding box: the L does not hold it, so both are outer contours.
        let l_shape = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]];
        let g = group_contours(&[l_shape, rect(3.0, 3.0, 6.0, 6.0)], &Limits::default()).unwrap();
        assert_eq!(g.len(), 2);
        assert!(g.iter().all(|o| o.holes.is_empty()));
        // A contour that lies inside both of two overlapping contours is two deep: an outer
        // contour, not a hole.
        let d = rect(6.0, 1.0, 8.0, 2.0);
        let g = group_contours(&[a, b, d], &Limits::default()).unwrap();
        assert_eq!(g.len(), 3);
        assert_eq!(g.iter().map(|o| o.holes.len()).sum::<usize>(), 0);
    }

    #[test]
    fn an_edge_that_leaves_through_two_outer_vertices_is_not_held() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        // Each candidate's top edge runs through two vertices of the outer contour and leaves it
        // between them, while its ends and middle stay inside.
        let notch =
            vec![[0.0, 0.0], [12.0, 0.0], [12.0, 10.0], [4.0, 10.0], [4.0, 6.0], [4.0, 4.0], [2.0, 4.0], [2.0, 6.0], [2.0, 10.0], [0.0, 10.0]];
        let vee = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [9.0, 10.0], [9.0, 5.0], [8.0, 4.0], [7.0, 5.0], [7.0, 10.0], [0.0, 10.0]];
        for (outer, inner) in [(notch, rect(1.0, 3.0, 11.0, 6.0)), (vee, rect(1.0, 3.0, 9.5, 5.0))] {
            for start in 0..inner.len() {
                let mut rotated = inner.clone();
                rotated.rotate_left(start);
                let g = group_contours(&[outer.clone(), rotated], &Limits::default()).unwrap();
                assert_eq!(g.len(), 2, "start {start}");
                assert!(g.iter().all(|o| o.holes.is_empty()), "start {start}");
            }
        }
        // A hole whose edge runs along part of the outer contour's edge is still held.
        let g = group_contours(&[rect(0.0, 0.0, 10.0, 10.0), rect(0.0, 2.0, 4.0, 4.0)], &Limits::default()).unwrap();
        assert_eq!(g.iter().map(|o| o.holes.len()).collect::<Vec<_>>(), [1]);
        // Extrusion rejects a hole that touches its outer contour, as the grouping docs say.
        assert!(matches!(extrude(&g, &ExtrudeParams::default(), &Limits::default()), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn a_piece_between_adjacent_coordinates_is_tested_without_its_rounded_middle() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        // A notch one coordinate step wide: the middle of the candidate's edge across it rounds onto
        // a vertex of the outer contour, at 2^53 and near 1.
        let big = 2f64.powi(53);
        let near_one = 1.0 + f64::EPSILON;
        let cases = [(1.0, near_one, [0.0, 0.0, 3.0, 3.0], [1.0, 2.0]), (big, big + 2.0, [big - 4.0, 0.0, big + 12.0, 10.0], [4.0, 6.0])];
        for (x0, x1, [left, top, right, bottom], [y0, y1]) in cases {
            let outer =
                vec![[left, top], [right, top], [right, bottom], [x1, bottom], [x1, y1], [x1, y0], [x0, y0], [x0, y1], [x0, bottom], [left, bottom]];
            assert_eq!([x0 * 0.5 + x1 * 0.5, y1], [x0, y1], "the middle rounds onto a vertex");
            let (in_left, in_right) = ((left + x0) * 0.5, (x1 + right) * 0.5);
            // The edge at y1 crosses the notch: not held, wherever the candidate starts.
            let crossing = rect(in_left, top + (y0 - top) * 0.5, in_right, y1);
            // The edge at y0 runs along the notch's bottom and touches its two corners: held.
            let touching = rect(in_left, top + (y0 - top) * 0.5, in_right, y0);
            for start in 0..4 {
                let mut rotated = crossing.clone();
                rotated.rotate_left(start);
                let g = group_contours(&[outer.clone(), rotated], &Limits::default()).unwrap();
                assert_eq!(g.len(), 2, "x0 {x0}, start {start}");
                assert!(g.iter().all(|o| o.holes.is_empty()), "x0 {x0}, start {start}");
                let mut rotated = touching.clone();
                rotated.rotate_left(start);
                let g = group_contours(&[outer.clone(), rotated.clone()], &Limits::default()).unwrap();
                assert_eq!(g, [Outline { outer: outer.clone(), holes: vec![rotated] }], "x0 {x0}, start {start}");
            }
        }
    }

    #[test]
    fn a_contour_is_kept_wherever_it_starts() {
        // Relative to (-1e20, -1e20), the other two points round to one difference.
        let mut tri = vec![[-1e20, -1e20], [0.0, 0.0], [1.0, 0.0]];
        for start in 0..3 {
            let g = group_contours(&[tri.clone()], &Limits::default()).unwrap();
            assert_eq!(g.len(), 1, "start {start}");
            tri.rotate_left(1);
        }
    }

    #[test]
    fn small_features_at_large_coordinates_and_large_features_near_the_origin_group_and_extrude() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let l = Limits::default();
        // A unit square near 1e6 holding a square 1e-3 wide, and a square 2e6 wide around the
        // origin holding two squares 1e-3 wide near the origin.
        let near = group_contours(&[sq(1e6, 1e6, 1.0), sq(1e6 + 0.5, 1e6 + 0.5, 1e-3)], &l).unwrap();
        assert_eq!(near.iter().map(|o| o.holes.len()).collect::<Vec<_>>(), [1]);
        let far = group_contours(&[sq(-1e6, -1e6, 2e6), sq(1e-3, 1e-3, 1e-3), sq(-2e-3, -2e-3, 1e-3)], &l).unwrap();
        assert_eq!(far.iter().map(|o| o.holes.len()).collect::<Vec<_>>(), [2]);
        // f32 steps by 0.0625 near 1e6, so the small hole there rounds away: an error, not a mesh.
        let flat = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        assert!(matches!(extrude(&near, &flat, &l), Err(GeomError::Invalid(_))));
        // Near the origin f32 keeps the holes: the mesh is closed and faces outward.
        let m = extrude(&far, &flat, &l).unwrap();
        assert_watertight(&m);
        assert_normals_outward(&m);
        assert!(volume(&m) > 0.0);
    }

    #[test]
    fn a_contour_wider_than_the_limit_is_invalid_before_its_area_is_taken() {
        // The products of one shoelace term overflow, so the area is NaN.
        let r = group_contours(&[vec![[0.0, 0.0], [1e160, 1e160], [1e160, 2e160]]], &Limits::default());
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("span")), "{r:?}");
    }

    #[test]
    fn caps_face_their_way_once_rounded_to_f32() {
        // The first ear turns left in f64 and right once its x near 1e8 is rounded to f32.
        let outer = vec![[100_000_011.0, 1.0], [100_000_021.0, 2.0], [100_000_000.0, 4.0], [100_000_000.0, 0.0]];
        let m = extrude(&[Outline { outer, holes: vec![] }], &ExtrudeParams::default(), &Limits::default()).unwrap();
        assert_normals_outward(&m);
    }

    #[test]
    fn rings_that_round_to_one_position_are_invalid() {
        // At stacking level 1000 the two wall rings, at depths 1 and 1.0000001, both round to
        // -19.
        let sq = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 1.0, depth: 2.000_000_1, ..ExtrudeParams::default() };
        let o = [Outline { outer: sq.clone(), holes: vec![] }];
        let r = extrude_stacked(&o, &p, 1000, &Limits::default());
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("round to one f32 position")), "{r:?}");
        // At level 0 the depths stay apart.
        extrude_stacked(&o, &p, 0, &Limits::default()).unwrap();
    }

    #[test]
    fn a_bevel_lost_before_rounding_is_invalid() {
        // At 1e8 an inset of 1e-10 is lost in f64, while the bevel's depth step survives in f32.
        let (x, s) = (1e8, 64.0);
        let sq = vec![[x, x], [x + s, x], [x + s, x + s], [x, x + s]];
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 1e-10, depth: 1e-8, ..ExtrudeParams::default() };
        let r = extrude(&[Outline { outer: sq, holes: vec![] }], &p, &Limits::default());
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("no width")), "{r:?}");
    }

    #[test]
    fn a_contour_inside_a_hole_takes_the_innermost_outline_not_the_hole() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        // A and B overlap; C lies in A only (a hole of A); D lies in A, B and C (three deep, a hole).
        // The smallest container of D is the hole C, which has no outline of its own: D goes to B.
        let g = group_contours(
            &[rect(0.0, 0.0, 10.0, 10.0), rect(5.0, -2.0, 13.0, 8.0), rect(1.0, 1.0, 9.0, 9.0), rect(6.0, 2.0, 7.0, 3.0)],
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g.iter().map(|o| o.holes.len()).collect::<Vec<_>>(), [1, 1], "C is a hole of A, D a hole of B (not dropped)");
    }

    #[test]
    fn a_hole_whose_outline_is_deeper_than_it_is_still_attached() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        // D is three deep and goes to its innermost outline A. The large square and the long strip
        // cross A without holding it, so A is two deep.
        let a = rect(0.0, 0.0, 10.0, 10.0);
        let g = group_contours(
            &[
                a.clone(),
                rect(-1.0, -1.0, 20.0, 20.0),
                rect(-2.0, -2.0, 25.0, 25.0),
                rect(5.0, 5.0, 6.0, 6.0),
                rect(-100.0, -100.0, 3.0, 3.0),
                rect(-0.5, -1000.0, 0.5, 1000.0),
            ],
            &Limits::default(),
        )
        .unwrap();
        let o = g.iter().find(|o| o.outer == a).expect("A is an outline");
        assert_eq!(o.holes.len(), 1, "D is a hole of A");
    }

    #[test]
    fn contour_grouping_is_bounded() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let l = Limits::default();
        assert_eq!(l.max_outline_contours, 10_000);
        let n = l.max_outline_contours + 1;
        let cs: Vec<Vec<[f64; 2]>> = (0..n).map(|i| sq(i as f64 * 2.0, 0.0, 1.0)).collect();
        let g = group_largest_contours(&cs, &l).unwrap();
        assert_eq!(g.len(), l.max_outline_contours);
        assert!(g.iter().all(|o| o.holes.is_empty()));
        assert!(over(&group_contours(&cs, &l), "outline contour count"));
        // The largest are kept, in their order.
        let few = Limits { max_outline_contours: 2, ..l };
        let g = group_largest_contours(&[sq(0.0, 0.0, 1.0), sq(10.0, 0.0, 3.0), sq(20.0, 0.0, 2.0)], &few).unwrap();
        assert_eq!(g.iter().map(|o| o.outer[0][0]).collect::<Vec<_>>(), [10.0, 20.0]);
        // Points and work are capped as well.
        assert!(over(&group_contours(&cs, &Limits { max_outline_vertices: 4 * n - 1, ..l }), "outline vertex count"));
        assert!(over(&group_contours(&cs[..100], &Limits { max_outline_work: 1_000, ..l }), "outline work"));
    }

    #[test]
    fn grouping_cleans_and_checks_contours() {
        let l = Limits::default();
        // Repeated points and a closing point are removed; contours without area are dropped.
        let g = group_contours(
            &[
                vec![[0.0, 0.0], [0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]],
                vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]],
                vec![[1.0, 1.0]],
            ],
            &l,
        )
        .unwrap();
        assert_eq!(g, [Outline { outer: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]], holes: vec![] }]);
        assert!(group_contours::<Vec<P>>(&[], &l).unwrap().is_empty());
        assert!(matches!(group_contours(&[vec![[0.0, 0.0], [f64::NAN, 0.0], [1.0, 1.0]]], &l), Err(GeomError::Invalid(_))));
        // Contours spanning more than 1e150 together are refused, as triangulate refuses them,
        // so containment tests do not overflow.
        let big = vec![[0.0, 0.0], [1e160, 0.0], [0.0, 1e160]];
        let small = vec![[8e159, 8e159], [8e159 + 1e146, 8e159], [8e159, 8e159 + 1e146]];
        assert!(matches!(group_contours(&[big, small.clone()], &l), Err(GeomError::Invalid(_))));
        // Far from the origin, a small extent is accepted.
        assert_eq!(group_contours(&[small], &l).unwrap().len(), 1);
        assert!(!point_in([0.0, 0.0], &[]));
    }

    #[test]
    fn a_container_with_the_same_rounded_area_still_holds_its_hole() {
        let e = 2f64.powi(-56);
        let (outer, inner) = (vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], vec![[e, 0.0], [1.0, 0.0], [1.0, 1.0], [e, 1.0]]);
        assert_eq!(signed_area(&outer), signed_area(&inner));
        for contours in [[outer.clone(), inner.clone()], [inner.clone(), outer.clone()]] {
            let g = group_contours(&contours, &Limits::default()).unwrap();
            assert_eq!(g, vec![Outline { outer: outer.clone(), holes: vec![inner.clone()] }]);
        }
        // Keeping only the largest keeps the container, in either order.
        let one = Limits { max_outline_contours: 1, ..Limits::default() };
        for contours in [[outer.clone(), inner.clone()], [inner.clone(), outer.clone()]] {
            assert_eq!(group_largest_contours(&contours, &one).unwrap(), vec![Outline { outer: outer.clone(), holes: vec![] }]);
        }
        // The same contour twice stays two outer contours.
        assert_eq!(group_contours(&[outer.clone(), outer.clone()], &Limits::default()).unwrap().len(), 2);
    }

    #[test]
    fn a_bevel_ring_that_crosses_itself_is_rejected() {
        // The caps and walls are simple, but edges 0 and 4 cross on the first ring inside the
        // convex bevel.
        let o = Outline { outer: vec![[3.0, 0.0], [12.0, 8.0], [-18.0, 5.0], [-2.0, -17.0], [1.0, -1.0], [6.0, -3.0]], holes: vec![] };
        let p = ExtrudeParams { bevel: BevelStyle::Convex, bevel_depth: 2.5, hole_bevel: 1.0, depth: 10.0 };
        let r = extrude(&[o], &p, &Limits::default());
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("bevel")), "{r:?}");
    }

    #[test]
    fn a_container_with_the_same_rounded_area_and_bounds_holds_a_clipped_copy() {
        // Clipping a corner 2^-30 wide changes twice the area by 2^-60, which rounds away at 2.
        let e = 2f64.powi(-30);
        let square = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let clipped = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [e, 1.0], [0.0, 1.0 - e]];
        assert_eq!(signed_area(&square), signed_area(&clipped));
        for contours in [[square.clone(), clipped.clone()], [clipped.clone(), square.clone()]] {
            let g = group_contours(&contours, &Limits::default()).unwrap();
            assert_eq!(g, vec![Outline { outer: square.clone(), holes: vec![clipped.clone()] }]);
        }
    }

    #[test]
    fn mirrored_bevel_rings_that_round_together_are_rejected() {
        let l = Limits::default();
        let sq = square(1e-4);
        let p = ExtrudeParams { bevel: BevelStyle::Concave, bevel_depth: 2f64.powi(-19), hole_bevel: 1.0, depth: 2f64.powi(-18) };
        assert!(extrude_stacked(std::slice::from_ref(&sq), &p, 0, &l).is_ok());
        assert!(matches!(extrude_stacked(std::slice::from_ref(&sq), &p, 1000, &l), Err(GeomError::Invalid(_))));
    }

    #[test]
    fn band_triangles_that_round_to_a_line_are_rejected() {
        let s = 2f64.powi(-24);
        let outer = [[15.0, 0.0], [-5.0, 9.0], [-2.0, -3.0]].map(|p| [1.0 + p[0] * s, 1.0 + p[1] * s]).to_vec();
        let o = [Outline { outer, holes: vec![] }];
        let p = ExtrudeParams { bevel: BevelStyle::Angular, bevel_depth: 2.3 * s, depth: 1.0, ..ExtrudeParams::default() };
        let r = extrude_stacked(&o, &p, 1000, &Limits::default());
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("rounds to no area in f32")), "{r:?}");
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn band_triangles_never_face_against_their_normals() {
        let x = 100_000_000.0;
        let outer = vec![[x - 603.0, 200.0], [x - 3.0, 0.0], [x + 3.0, 1.0], [x + 603.0, -199.0], [x + 603.0, 1000.0], [x - 603.0, 1000.0]];
        let o = [Outline { outer, holes: vec![] }];
        let mut rejected = 0;
        for bevel in [BevelStyle::Angular, BevelStyle::Convex, BevelStyle::Concave] {
            let p = ExtrudeParams { bevel, bevel_depth: 100.0, hole_bevel: 1.0, depth: 8192.0 };
            let m = match extrude_stacked(&o, &p, 100 << 34, &Limits::default()) {
                Ok(m) => m,
                Err(GeomError::Invalid(e)) if e.contains("band triangle") => {
                    rejected += 1;
                    continue;
                }
                Err(e) => panic!("{bevel:?}: {e:?}"),
            };
            assert!(!m.indices.is_empty());
            for t in m.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|v| m.positions[v as usize].map(f64::from));
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let g = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                for &i in t {
                    let n = m.normals[i as usize].map(f64::from);
                    assert!(g[0] * n[0] + g[1] * n[1] + g[2] * n[2] >= 0.0, "{bevel:?}: triangle {t:?} faces against its normals");
                }
            }
        }
        // At least one profile has a band that rounding turns against its normals.
        assert!(rejected >= 1);
    }

    #[test]
    fn largest_keeps_a_container_with_equal_rounded_area_and_bounds() {
        let e = 2f64.powi(-30);
        let square = square(1.0).outer;
        let clipped = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [e, 1.0], [0.0, 1.0 - e]];
        let one = Limits { max_outline_contours: 1, ..Limits::default() };
        for contours in [[clipped.clone(), square.clone()], [square.clone(), clipped.clone()]] {
            assert_eq!(group_largest_contours(&contours, &one).unwrap(), [Outline { outer: square.clone(), holes: vec![] }]);
            let r = group_largest_contours(&contours, &Limits { max_outline_work: 1, ..one });
            assert!(over(&r, "outline work"), "{r:?}");
        }
    }

    #[test]
    fn largest_treats_negative_zero_as_zero() {
        // Two unit squares that differ only in the sign of zero on their left edges tie, so the
        // first one in input order is kept.
        let plus = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let minus = vec![[-0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [-0.0, 1.0]];
        let one = Limits { max_outline_contours: 1, ..Limits::default() };
        let negative = |o: &[Outline]| o.iter().flat_map(|o| &o.outer).any(|p| p[0].is_sign_negative());
        assert!(!negative(&group_largest_contours(&[plus.clone(), minus.clone()], &one).unwrap()));
        assert!(negative(&group_largest_contours(&[minus, plus], &one).unwrap()));
    }

    #[test]
    fn outlines_that_meet_only_in_f32_are_an_error() {
        // In f32 the left edge of the second rectangle, at X + 17, stores at X + 16, on the
        // first rectangle's right edge.
        let x = 100_000_000.0;
        let rect = |lo: f64, hi: f64| Outline { outer: vec![[lo, 0.0], [hi, 0.0], [hi, 16.0], [lo, 16.0]], holes: vec![] };
        let p = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        let e = extrude(&[rect(x, x + 16.0), rect(x + 17.0, x + 33.0)], &p, &Limits::default());
        assert!(matches!(&e, Err(GeomError::Invalid(why)) if why.contains("apart meet")), "{e:?}");
        // Rectangles that already touch in the input, and ones that stay apart in f32, extrude.
        assert!(extrude(&[rect(x, x + 16.0), rect(x + 16.0, x + 32.0)], &p, &Limits::default()).is_ok());
        assert!(extrude(&[rect(x, x + 16.0), rect(x + 24.0, x + 40.0)], &p, &Limits::default()).is_ok());
        // An island in a hole whose left wall, at X + 16, the island's left edge at X + 17
        // rounds onto.
        let framed = Outline {
            outer: vec![[x, -16.0], [x + 64.0, -16.0], [x + 64.0, 32.0], [x, 32.0]],
            holes: vec![vec![[x + 16.0, -8.0], [x + 16.0, 24.0], [x + 48.0, 24.0], [x + 48.0, -8.0]]],
        };
        let e = extrude(&[framed.clone(), rect(x + 17.0, x + 33.0)], &p, &Limits::default());
        assert!(matches!(&e, Err(GeomError::Invalid(why)) if why.contains("apart meet")), "{e:?}");
        assert!(extrude(&[framed, rect(x + 24.0, x + 40.0)], &p, &Limits::default()).is_ok());
    }

    #[test]
    fn a_hole_goes_to_the_innermost_of_tied_parents() {
        // A is the unit square; Q and B clip its top-left corner by 2^-30 and 2^-29, which keeps
        // the bounding box and the rounded area. Two larger squares hold the chain, and D sits
        // inside B, so A, Q, B and D have depths 2, 3, 4 and 5, and both A and B can take D.
        let square = |lo: f64, hi: f64| vec![[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        let clipped = |e: f64| vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [e, 1.0], [0.0, 1.0 - e]];
        let (a, q, b, d) = (square(0.0, 1.0), clipped(2f64.powi(-30)), clipped(2f64.powi(-29)), square(0.25, 0.75));
        let outlines = group_contours(&[a.clone(), b.clone(), q, d.clone(), square(-2.0, 3.0), square(-1.0, 2.0)], &Limits::default()).unwrap();
        let holes_of = |c: &[P]| outlines.iter().find(|o| o.outer.len() == c.len() && c.iter().all(|p| o.outer.contains(p))).map(|o| o.holes.len());
        assert_eq!(holes_of(&b), Some(1), "{outlines:?}");
        assert_eq!(holes_of(&a), Some(1), "{outlines:?}");
        assert!(outlines.iter().any(|o| o.holes.iter().any(|h| h.len() == d.len() && d.iter().all(|p| h.contains(p)))));
    }

    #[test]
    fn a_smoothed_wall_normal_follows_the_stored_face() {
        // The corner at (X, 0) is smooth and its miter points toward -x, but both ends of the
        // next edge store with x = X in f32, so that wall faces +x.
        let x = 100_000_000.0;
        let o = Outline { outer: vec![[x - 10.0, 3.0], [x, 0.0], [x + 3.0, 0.5], [x + 16.0, 5.0], [x - 16.0, 5.0]], holes: vec![] };
        let p = ExtrudeParams { bevel: BevelStyle::None, bevel_depth: 0.0, hole_bevel: 1.0, depth: 10.0 };
        let m = extrude(std::slice::from_ref(&o), &p, &Limits::default()).unwrap();
        for t in m.indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|v| m.positions[v as usize].map(f64::from));
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            for &k in t {
                let n = m.normals[k as usize].map(f64::from);
                assert!(n[0] * f[0] + n[1] * f[1] + n[2] * f[2] >= 0.0, "vertex {k} normal {n:?} points into face {f:?}");
            }
        }
    }
}

//! The shortest gap between two paths: [`closest_points`] finds a point on each outline with no
//! two points of the outlines nearer each other within the subdivision tolerance.

use craft_geom::PathData;
use kurbo::{CubicBez, ParamCurve, ParamCurveNearest, Point, Rect};

use super::crossings::control_box;

/// Most segments the two paths of [`closest_points`] may have together.
pub const MAX_GAP_SEGMENTS: usize = super::crossings::MAX_CROSSING_SEGMENTS;
/// Outlines nearer each other than this (pt) touch: their gap is 0.
pub const TOUCHING: f64 = 1e-6;
/// Most bounds pairs and curve-piece pairs one [`closest_points`] call looks into; past it the gap is
/// [`GapError::Unresolved`].
const MAX_STEPS: usize = 1_000_000;
/// Rounds of moving each point to the other piece's nearest point, for each pair of pieces.
const PIECE_ROUNDS: usize = 2;
/// Most times a pair of pieces is halved.
const MAX_DEPTH: u32 = 160;
/// A piece whose control box is at most this wide and tall (pt) is not halved again.
const SMALL: f64 = 1e-7;
/// Base distance tolerance (pt) for pruning a pair of pieces.
const SLACK: f64 = 1e-9;
/// Most rounds of refining the nearest pair of points.
const MAX_REFINE: usize = 200;
/// A refining round that moves the start point less than this (pt) ends the refining.
const SETTLED: f64 = 1e-13;

/// The shortest gap between two paths: from a point on the first path's outline to the point on
/// the second's nearest it, `distance` apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub from: Point,
    pub to: Point,
    pub distance: f64,
}

/// Why [`closest_points`] can't measure a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapError {
    /// A path has no anchors.
    Empty,
    /// The paths have more than [`MAX_GAP_SEGMENTS`] segments together.
    TooComplex,
    /// The search for the shortest gap took more than its limit of steps.
    Unresolved,
    /// A coordinate or the computed distance is not finite.
    NotFinite,
}

/// The outline of `path` as pieces of curve: its segments, and a point (a segment that stays at
/// its anchor) for each subpath of one anchor.
fn pieces(path: &PathData, limit: usize) -> Result<Vec<CubicBez>, GapError> {
    let mut out = vec![];
    for sp in &path.subpaths {
        if sp.segment_count() == 0 {
            if sp.anchors.len() == 1
                && let Some(only) = sp.anchors.first()
            {
                out.push(CubicBez::new(only.p, only.p, only.p, only.p));
            }
        } else if out.len() + sp.segment_count() > limit {
            return Err(GapError::TooComplex);
        } else {
            out.extend((0..sp.segment_count()).map(|i| sp.segment(i)));
        }
        if out.len() > limit {
            return Err(GapError::TooComplex);
        }
    }
    if out.iter().any(|c| ![c.p0, c.p1, c.p2, c.p3].iter().all(|p| p.x.is_finite() && p.y.is_finite())) {
        return Err(GapError::NotFinite);
    }
    if out.is_empty() {
        return Err(GapError::Empty);
    }
    Ok(out)
}

/// How far apart boxes `a` and `b` lie (0 when they meet).
fn box_gap(a: Rect, b: Rect) -> f64 {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1).max(0.0);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0);
    dx.hypot(dy)
}

/// The point of `c` nearest `p`: (t, point). A piece that stays at one point is that point.
fn nearest_on_piece(c: &CubicBez, p: Point) -> (f64, Point) {
    if c.p0 == c.p1 && c.p0 == c.p2 && c.p0 == c.p3 {
        return (0.0, c.p0);
    }
    let t = c.nearest(p, 1e-12).t;
    if (0.0..=1.0).contains(&t) {
        let q = c.eval(t);
        if q.x.is_finite() && q.y.is_finite() {
            return (t, q);
        }
    }
    if c.p0.distance(p) <= c.p3.distance(p) { (0.0, c.p0) } else { (1.0, c.p3) }
}

/// The point of `pieces` nearest `p`: (piece, t, point). Of points at the same distance, the first
/// piece's wins.
fn nearest_on(pieces: &[(CubicBez, Rect)], p: Point) -> Option<(usize, f64, Point)> {
    let mut best: Option<(usize, f64, Point, f64)> = None;
    for (k, (c, r)) in pieces.iter().enumerate() {
        if best.is_some_and(|b| box_gap(*r, Rect::from_points(p, p)) > b.3) {
            continue;
        }
        let (t, q) = nearest_on_piece(c, p);
        let d = q.distance(p);
        if best.is_none_or(|b| d < b.3) {
            best = Some((k, t, q, d));
        }
    }
    best.map(|(k, t, q, _)| (k, t, q))
}

/// The straight stretch a piece of curve lies along and how far it strays from it: the piece's
/// chord, lengthened to take in every control point's projection onto it, and the farthest a
/// control point lies off it. The piece lies inside its control points' hull, so within that
/// distance of the stretch. A piece whose ends meet is measured along the direction to its control
/// point farthest from them, and a piece at one point is that point. `None` when a coordinate is
/// so large that the lengths overflow.
fn stretch(c: &CubicBez) -> Option<(Point, Point, f64)> {
    let far = [c.p1, c.p2, c.p3].into_iter().map(|p| p - c.p0).max_by(|x, y| x.x.hypot(x.y).total_cmp(&y.x.hypot(y.y)))?;
    let end = c.p3 - c.p0;
    let chord = if end.x.hypot(end.y) > 1e-12 { end } else { far };
    let len = chord.x.hypot(chord.y);
    let far_len = far.x.hypot(far.y);
    if !len.is_finite() || !far_len.is_finite() {
        return None;
    }
    if len <= 1e-12 {
        return Some((c.p0, c.p0, far_len));
    }
    let u = chord / len;
    let (mut lo, mut hi, mut off) = (0.0_f64, 0.0_f64, 0.0_f64);
    for p in [c.p1, c.p2, c.p3] {
        let v = p - c.p0;
        (lo, hi, off) = (lo.min(v.dot(u)), hi.max(v.dot(u)), off.max(u.cross(v).abs()));
    }
    Some((c.p0 + u * lo, c.p0 + u * hi, off))
}

/// The point of the segment `a`–`b` nearest `p`.
fn point_on_segment(p: Point, a: Point, b: Point) -> Point {
    let ab = b - a;
    // Kurbo's vector length squares the components first. Use the scalar hypot and
    // component-wise division (the vector's division multiplies by a reciprocal).
    let len = ab.x.hypot(ab.y);
    if len == 0.0 {
        return a;
    }
    let delta = p - a;
    let along = delta.x * (ab.x / len) + delta.y * (ab.y / len);
    a + ab * (along / len).clamp(0.0, 1.0)
}

/// The nearest points of the segments `a0`–`a1` and `b0`–`b1`: (on the first, on the second), one
/// point twice where they cross.
fn segment_closest((a0, a1): (Point, Point), (b0, b1): (Point, Point)) -> (Point, Point) {
    let (da, db) = (a1 - a0, b1 - b0);
    let den = da.cross(db);
    if den != 0.0 {
        let w = b0 - a0;
        let (s, u) = (w.cross(db) / den, w.cross(da) / den);
        if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&u) {
            let x = a0 + da * s;
            return (x, x);
        }
    }
    [(a0, point_on_segment(a0, b0, b1)), (a1, point_on_segment(a1, b0, b1)), (point_on_segment(b0, a0, a1), b0), (point_on_segment(b1, a0, a1), b1)]
        .into_iter()
        .min_by(|x, y| x.0.distance(x.1).total_cmp(&y.0.distance(y.1)))
        .unwrap_or((a0, b0))
}

/// What the straight stretches of pieces `a` and `b` give: no two points of the pieces lie nearer
/// each other than the gap between their control boxes, or than the gap between their stretches
/// less how far they stray from them; and, when both have a stretch, the nearest points of the
/// stretches and the roundoff allowance deducted from that estimate. A box-only bound has no
/// stretch allowance.
fn bound(a: &CubicBez, b: &CubicBez) -> (f64, Option<(Point, Point)>, f64) {
    let (ra, rb) = (control_box(a), control_box(b));
    let boxes = box_gap(ra, rb);
    match (stretch(a), stretch(b)) {
        (Some((a0, a1, fa)), Some((b0, b1, fb))) => {
            // The segment intersection uses products of coordinate differences.
            // Keep its result out of the bound when those products can overflow.
            let bounds = ra.union(rb);
            let scale = bounds.x0.abs().max(bounds.x1.abs()).max(bounds.y0.abs()).max(bounds.y1.abs());
            if scale > f64::MAX.sqrt() / 8.0 {
                return (boxes, None, 0.0);
            }
            let (p, q) = segment_closest((a0, a1), (b0, b1));
            // Subtract a roundoff allowance for the stretch calculation. Even finite
            // projections can lose the entire small gap when their coordinates are huge.
            let rounding = scale * (32.0 * f64::EPSILON);
            let stretch_lower = p.distance(q) - fa - fb - rounding;
            if stretch_lower > boxes { (stretch_lower, Some((p, q)), rounding) } else { (boxes, Some((p, q)), 0.0) }
        }
        _ => (boxes, None, 0.0),
    }
}

/// The nearest pair of points found so far: their distance and (piece, t) on each path.
#[derive(Clone, Copy)]
struct Best {
    distance: f64,
    a: (usize, f64),
    b: (usize, f64),
}

/// A bound rules out a materially shorter gap only if it also rules out a change
/// from a positive gap to touching.
fn can_prune(lower: f64, best: f64, rounding: f64) -> bool {
    lower >= best - (SLACK + rounding) && !might_touch(lower, best)
}

fn might_touch(lower: f64, best: f64) -> bool {
    lower < TOUCHING && best >= TOUCHING
}

/// Look into pieces `ka` of `a` and `kb` of `b` for a pair of points nearer than `best`, halving
/// whichever piece is larger while they could hold one. Each pair of pieces looked into starts
/// pairs of points at their middles and at the nearest points of their straight stretches, and
/// moves each point in turn to the other segment's point nearest it. A pair is pruned when its
/// lower bound certifies the best gap within [`SLACK`] plus its stretch roundoff allowance.
/// `None` when `steps`
/// runs out, or when a pair of pieces that could hold a shorter gap is halved [`MAX_DEPTH`] times
/// or cannot be halved further, and the size or touching classification is still unresolved.
fn search(a: &CubicBez, b: &CubicBez, (ka, kb): (usize, usize), best: &mut Best, steps: &mut usize) -> Option<()> {
    let mut stack = vec![(0.0, 1.0, 0.0, 1.0, 0u32)];
    while let Some((a0, a1, b0, b1, depth)) = stack.pop() {
        *steps = steps.checked_sub(1)?;
        let (pa, pb) = (a.subsegment(a0..a1), b.subsegment(b0..b1));
        let (lower, stretches, rounding) = bound(&pa, &pb);
        if can_prune(lower, best.distance, rounding) {
            continue;
        }
        let mid = ((a0 + a1) / 2.0, (b0 + b1) / 2.0);
        let near = stretches.map(|(p, q)| (nearest_on_piece(a, p).0, nearest_on_piece(b, q).0));
        for (mut ta, mut tb) in std::iter::once(mid).chain(near) {
            for round in 0..=PIECE_ROUNDS {
                let d = a.eval(ta).distance(b.eval(tb));
                if d < best.distance {
                    *best = Best { distance: d, a: (ka, ta), b: (kb, tb) };
                }
                if round < PIECE_ROUNDS {
                    tb = nearest_on_piece(b, a.eval(ta)).0;
                    ta = nearest_on_piece(a, b.eval(tb)).0;
                }
            }
        }
        if can_prune(lower, best.distance, rounding) {
            continue;
        }
        let (ta, tb) = mid;
        let (ra, rb) = (control_box(&pa), control_box(&pb));
        let (wa, wb) = (ra.width().max(ra.height()), rb.width().max(rb.height()));
        if wa.max(wb) <= SMALL && !might_touch(lower, best.distance) {
            continue;
        }
        let can_halve = if wa >= wb { a0 < ta && ta < a1 } else { b0 < tb && tb < b1 };
        if depth >= MAX_DEPTH || !can_halve {
            return None;
        }
        if wa >= wb {
            stack.extend([(a0, ta, b0, b1, depth + 1), (ta, a1, b0, b1, depth + 1)]);
        } else {
            stack.extend([(a0, a1, b0, tb, depth + 1), (a0, a1, tb, b1, depth + 1)]);
        }
    }
    Some(())
}

/// A balanced hierarchy over control boxes, with leaf indices into the reordered pieces.
struct BoundsTree {
    bounds: Rect,
    children: BoundsChildren,
}

enum BoundsChildren {
    Leaf(usize),
    Split(Box<[BoundsTree; 2]>),
}

impl BoundsTree {
    fn build(pieces: &mut [(CubicBez, Rect)], start: usize) -> Option<Self> {
        let bounds = pieces.iter().map(|(_, bounds)| *bounds).reduce(|a, b| a.union(b))?;
        let children = if pieces.len() == 1 {
            BoundsChildren::Leaf(start)
        } else {
            let horizontal = bounds.width() >= bounds.height();
            let mid = pieces.len() / 2;
            pieces.select_nth_unstable_by(mid, |(_, a), (_, b)| {
                let center = |r: &Rect| if horizontal { r.x0.midpoint(r.x1) } else { r.y0.midpoint(r.y1) };
                center(a).total_cmp(&center(b))
            });
            let (left, right) = pieces.split_at_mut(mid);
            BoundsChildren::Split(Box::new([Self::build(left, start)?, Self::build(right, start + mid)?]))
        };
        Some(Self { bounds, children })
    }
}

fn ordered_bounds<'a>(first: (&'a BoundsTree, &'a BoundsTree), second: (&'a BoundsTree, &'a BoundsTree)) -> [(&'a BoundsTree, &'a BoundsTree); 2] {
    let lower = |(a, b): (&BoundsTree, &BoundsTree)| box_gap(a.bounds, b.bounds);
    if lower(first) <= lower(second) { [second, first] } else { [first, second] }
}

fn search_bounds(
    a: &[(CubicBez, Rect)],
    b: &[(CubicBez, Rect)],
    roots: (&BoundsTree, &BoundsTree),
    best: &mut Best,
    steps: &mut usize,
) -> Option<()> {
    let mut stack = vec![roots];
    while let Some((left, right)) = stack.pop() {
        *steps = steps.checked_sub(1)?;
        if can_prune(box_gap(left.bounds, right.bounds), best.distance, 0.0) {
            continue;
        }
        match (&left.children, &right.children) {
            (BoundsChildren::Leaf(ka), BoundsChildren::Leaf(kb)) => {
                search(&a.get(*ka)?.0, &b.get(*kb)?.0, (*ka, *kb), best, steps)?;
            }
            (BoundsChildren::Split(children), BoundsChildren::Leaf(_)) => {
                let [first, second] = children.as_ref();
                stack.extend(ordered_bounds((first, right), (second, right)));
            }
            (BoundsChildren::Split(left_children), BoundsChildren::Split(right_children)) => {
                if left.bounds.width().max(left.bounds.height()) >= right.bounds.width().max(right.bounds.height()) {
                    let [first, second] = left_children.as_ref();
                    stack.extend(ordered_bounds((first, right), (second, right)));
                } else {
                    let [first, second] = right_children.as_ref();
                    stack.extend(ordered_bounds((left, first), (left, second)));
                }
            }
            (BoundsChildren::Leaf(_), BoundsChildren::Split(children)) => {
                let [first, second] = children.as_ref();
                stack.extend(ordered_bounds((left, first), (left, second)));
            }
        }
    }
    Some(())
}

/// The shortest gap between the outlines of `a` and `b` (their segments, not their strokes or
/// fills), from a point on `a` to the point on `b` nearest it. Every subpath counts; a subpath of
/// one anchor is that point. Outlines that cross or touch, or come nearer each other than
/// `TOUCHING` (1e-6 pt), are 0 apart, with `from` and `to` at one point of `a` where they meet. Of several
/// gaps of the same length, which one is found is left open. The subdivision stops when both
/// control boxes are at most `1e-7` pt wide and tall or the lower bound is within `1e-9` pt of
/// the best gap plus any roundoff allowance in that bound's straight-stretch calculation
/// (32 times machine epsilon times the largest absolute control coordinate in the pair).
/// Both stopping conditions require the bound to settle whether the outlines touch. A search that
/// exceeds its work limit returns [`GapError::Unresolved`].
pub fn closest_points(a: &PathData, b: &PathData) -> Result<Gap, GapError> {
    let pa = pieces(a, MAX_GAP_SEGMENTS)?;
    let pb = pieces(b, MAX_GAP_SEGMENTS - pa.len())?;
    let boxed = |pieces: &[CubicBez]| -> Vec<(CubicBez, Rect)> { pieces.iter().map(|c| (*c, control_box(c))).collect() };
    let (mut ba, mut bb) = (boxed(&pa), boxed(&pb));
    let a_bounds = BoundsTree::build(&mut ba, 0).ok_or(GapError::Empty)?;
    let b_bounds = BoundsTree::build(&mut bb, 0).ok_or(GapError::Empty)?;

    // Two linear endpoint scans give an on-curve upper bound before the bounded tree search.
    let mut best = Best { distance: f64::INFINITY, a: (0, 0.0), b: (0, 0.0) };
    let seed_a = ba.first().ok_or(GapError::Empty)?.0.p0;
    let seed_b = bb.first().ok_or(GapError::Empty)?.0.p0;
    for (ka, (ca, _)) in ba.iter().enumerate() {
        for (ta, p) in [(0.0, ca.p0), (1.0, ca.p3)] {
            let distance = p.distance(seed_b);
            if distance < best.distance {
                best = Best { distance, a: (ka, ta), b: (0, 0.0) };
            }
        }
    }
    for (kb, (cb, _)) in bb.iter().enumerate() {
        for (tb, q) in [(0.0, cb.p0), (1.0, cb.p3)] {
            let distance = seed_a.distance(q);
            if distance < best.distance {
                best = Best { distance, a: (0, 0.0), b: (kb, tb) };
            }
        }
    }
    let mut steps = MAX_STEPS;
    search_bounds(&ba, &bb, (&a_bounds, &b_bounds), &mut best, &mut steps).ok_or(GapError::Unresolved)?;
    if !best.distance.is_finite() {
        return Err(GapError::NotFinite);
    }
    // Refine the pair: the end moves to the point of `b` nearest the start, then the start to the
    // point of `a` nearest that, which never lengthens the gap, until the start stops moving.
    let at = |pieces: &[(CubicBez, Rect)], (k, t): (usize, f64)| pieces.get(k).map_or(Point::ORIGIN, |(c, _)| c.eval(t));
    let (mut p, mut q) = (at(&ba, best.a), at(&bb, best.b));
    for _ in 0..MAX_REFINE {
        if let Some((_, _, q2)) = nearest_on(&bb, p)
            && p.distance(q2) < p.distance(q)
        {
            q = q2;
        }
        let Some((_, _, p2)) = nearest_on(&ba, q) else { break };
        if p2.distance(q) > p.distance(q) || p2.distance(p) <= SETTLED {
            break;
        }
        p = p2;
    }
    let distance = p.distance(q);
    if !distance.is_finite() {
        return Err(GapError::NotFinite);
    }
    if distance < TOUCHING {
        return Ok(Gap { from: p, to: p, distance: 0.0 });
    }
    Ok(Gap { from: p, to: q, distance })
}

#[cfg(test)]
mod tests {
    use craft_geom::{Anchor, PathData, SubPath};
    use kurbo::Point;

    use super::*;

    fn poly(pts: &[(f64, f64)], closed: bool) -> PathData {
        PathData::single(SubPath::polyline(&pts.iter().map(|&(x, y)| Point::new(x, y)).collect::<Vec<_>>(), closed))
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
        poly(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], true)
    }

    fn close(a: Point, b: Point) -> bool {
        a.distance(b) < 1e-9
    }

    #[test]
    fn a_large_stretch_does_not_overstate_the_curve_gap() {
        let c = CubicBez::new((0.0, 0.0), (-1e154, 0.0), (1e154, 0.0), (1.0, 0.0));
        let p = Point::new(1e153, 1.0);
        let projected = point_on_segment(p, Point::new(0.0, 0.0), Point::new(2e154, 0.0));
        assert!((projected.x / p.x - 1.0).abs() < 1e-15 && projected.y.abs() < 1e-15, "{projected:?}");
        let (lower, closest, rounding) = bound(&c, &CubicBez::new(p, p, p, p));
        assert!(closest.is_none(), "extreme coordinates use only the control-box bound");
        assert!(rounding.abs() < f64::EPSILON);
        assert!(lower > 0.999 && lower <= 1.0, "{lower}");
    }

    #[test]
    fn stretch_roundoff_does_not_relax_the_touching_guard() {
        let lower = TOUCHING - SLACK;
        let best = TOUCHING + SLACK;
        assert!(!can_prune(lower, best, 2.0 * SLACK));
        assert!(can_prune(TOUCHING, best, 2.0 * SLACK));
    }

    #[test]
    fn a_gap_within_slack_still_finds_the_touching_pair() {
        let points = |[first, second]: [f64; 2]| {
            PathData::new(vec![SubPath::polyline(&[Point::new(0.0, first)], false), SubPath::polyline(&[Point::new(10.0, second)], false)])
        };
        let a = points([0.0, 0.0]);
        let b = points([TOUCHING + SLACK * 0.4, TOUCHING - SLACK * 0.4]);
        let gap = closest_points(&a, &b).unwrap();
        assert!(gap.distance.abs() < 1e-15 && close(gap.from, Point::new(10.0, 0.0)), "{gap:?}");
    }

    /// Two rectangles side by side are as far apart as the space between their facing sides, and
    /// the gap runs straight across it.
    #[test]
    fn rectangles_side_by_side_are_the_space_between_their_sides_apart() {
        let g = closest_points(&rect(100.0, 100.0, 200.0, 200.0), &rect(230.0, 120.0, 300.0, 180.0)).unwrap();
        assert!((g.distance - 30.0).abs() < 1e-9, "{g:?}");
        assert!((g.from.x - 200.0).abs() < 1e-9 && (g.to.x - 230.0).abs() < 1e-9, "{g:?}");
        assert!((g.from.y - g.to.y).abs() < 1e-9 && (120.0..=180.0).contains(&g.from.y), "{g:?}");
    }

    /// The gap from a curve to a line is measured at the curve's nearest point, between the
    /// segments' ends: a curve that dips to 30 pt above a line is 30 pt from it.
    #[test]
    fn a_curve_is_as_far_from_a_line_as_its_nearest_point() {
        // The parabola from (0, 50) through (50, 30) to (100, 50), as a cubic.
        let (h1, h2) = (Point::new(100.0 / 3.0, 70.0 / 3.0), Point::new(200.0 / 3.0, 70.0 / 3.0));
        let curve = SubPath::new(
            vec![
                Anchor::with_handles(Point::new(0.0, 50.0), Point::new(0.0, 50.0), h1),
                Anchor::with_handles(Point::new(100.0, 50.0), h2, Point::new(100.0, 50.0)),
            ],
            false,
        );
        let curve = PathData::single(curve);
        let line = poly(&[(-20.0, 0.0), (120.0, 0.0)], false);
        let g = closest_points(&curve, &line).unwrap();
        assert!((g.distance - 30.0).abs() < 1e-9, "{g:?}");
        assert!(close(g.from, Point::new(50.0, 30.0)) && close(g.to, Point::new(50.0, 0.0)), "{g:?}");
        // Measured the other way, the gap is as long and runs back.
        let back = closest_points(&line, &curve).unwrap();
        assert!((back.distance - 30.0).abs() < 1e-9 && close(back.from, g.to) && close(back.to, g.from), "{back:?}");
    }

    /// The nearest points can be the ends of open paths.
    #[test]
    fn open_ends_can_be_nearest() {
        let g = closest_points(&poly(&[(0.0, 0.0), (10.0, 0.0)], false), &poly(&[(13.0, 4.0), (20.0, 10.0)], false)).unwrap();
        assert!((g.distance - 5.0).abs() < 1e-9, "{g:?}");
        assert!(close(g.from, Point::new(10.0, 0.0)) && close(g.to, Point::new(13.0, 4.0)), "{g:?}");
    }

    /// A path inside another is as far from it as the narrowest space between their outlines.
    #[test]
    fn a_path_inside_another_is_measured_to_its_outline() {
        let g = closest_points(&rect(0.0, 0.0, 100.0, 100.0), &rect(20.0, 30.0, 60.0, 70.0)).unwrap();
        assert!((g.distance - 20.0).abs() < 1e-9, "{g:?}");
        assert!(g.from.x.abs() < 1e-9 && (g.to.x - 20.0).abs() < 1e-9, "{g:?}");
    }

    /// Outlines that cross are 0 apart where they cross, and so are outlines that lie along each
    /// other.
    #[test]
    fn crossing_and_touching_outlines_are_zero_apart() {
        let g = closest_points(&poly(&[(0.0, 0.0), (100.0, 100.0)], false), &poly(&[(0.0, 100.0), (100.0, 0.0)], false)).unwrap();
        assert_eq!(g.distance, 0.0);
        assert!(close(g.from, Point::new(50.0, 50.0)) && g.from == g.to, "{g:?}");
        // Long straight segments with handles that cross at a shallow angle.
        let straight = |p0: Point, p3: Point| {
            let (h1, h2) = (p0.lerp(p3, 1.0 / 3.0), p0.lerp(p3, 2.0 / 3.0));
            PathData::single(SubPath::new(vec![Anchor::with_handles(p0, p0, h1), Anchor::with_handles(p3, h2, p3)], false))
        };
        let a = straight(Point::new(0.0, 0.0), Point::new(1_000_000.0, 0.0));
        let b = straight(Point::new(0.0, -1234.56789), Point::new(1_000_000.0, 8765.43211));
        let g = closest_points(&a, &b).unwrap();
        assert_eq!(g.distance, 0.0, "{g:?}");
        assert!((g.from.x - 123_456.789).abs() < 1e-3 && g.from.y.abs() < 1e-6, "{g:?}");
        let g = closest_points(&rect(0.0, 0.0, 50.0, 50.0), &rect(50.0, 10.0, 80.0, 40.0)).unwrap();
        assert!(g.distance < 1e-9 && (g.from.x - 50.0).abs() < 1e-9, "{g:?}");
    }

    /// An open end that stops short of another path is measured to it: a gap of 0.0005 pt is not 0.
    #[test]
    fn an_end_just_short_of_a_path_is_not_touching_it() {
        let g = closest_points(&poly(&[(0.0, 0.0), (10.0, 0.0)], false), &poly(&[(10.0005, -1.0), (10.0005, 1.0)], false)).unwrap();
        assert!((g.distance - 0.0005).abs() < 1e-12, "{g:?}");
        assert!(close(g.from, Point::new(10.0, 0.0)) && close(g.to, Point::new(10.0005, 0.0)), "{g:?}");
    }

    /// Long slanted sides that run side by side are measured exactly, and a shorter gap in a later
    /// subpath is still found.
    #[test]
    fn long_slanted_sides_side_by_side_and_a_later_shorter_gap() {
        let a = poly(&[(0.0, 0.0), (1000.0, 1000.0)], false);
        let side = poly(&[(30.0, 0.0), (1030.0, 1000.0)], false);
        let g = closest_points(&a, &side).unwrap();
        assert!((g.distance - 30.0 / 2.0_f64.sqrt()).abs() < 1e-9, "{g:?}");
        let mut both = side.clone();
        both.subpaths.push(SubPath::polyline(&[Point::new(505.0, 495.0), Point::new(510.0, 490.0)], false));
        let g = closest_points(&a, &both).unwrap();
        assert!((g.distance - 50.0_f64.sqrt()).abs() < 1e-9 && close(g.to, Point::new(505.0, 495.0)), "{g:?}");
    }

    #[test]
    fn translated_long_slanted_sides_keep_their_gap() {
        let o = 1_000_000.0;
        let a = poly(&[(o, o), (o + 1000.0, o + 1000.0)], false);
        let b = poly(&[(o + 30.0, o), (o + 1030.0, o + 1000.0)], false);
        let g = closest_points(&a, &b).unwrap();
        assert!((g.distance - 30.0 / 2.0_f64.sqrt()).abs() < SLACK, "{g:?}");
        assert!((g.from.x - g.from.y).abs() < SLACK, "{g:?}");
        assert!((g.to.x - g.to.y - 30.0).abs() < SLACK, "{g:?}");
    }

    /// A path of one anchor is measured as that point, and every subpath of a compound path counts.
    #[test]
    fn points_and_every_subpath_count() {
        let point = PathData::single(SubPath::new(vec![Anchor::corner(Point::new(150.0, 40.0))], false));
        let two = PathData::new(vec![
            SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0)], false),
            SubPath::polyline(&[Point::new(140.0, 0.0), Point::new(160.0, 0.0)], false),
        ]);
        let g = closest_points(&point, &two).unwrap();
        assert!((g.distance - 40.0).abs() < 1e-9 && close(g.to, Point::new(150.0, 0.0)), "{g:?}");
        // A point beside a long slanted line is measured straight across to it.
        let point = PathData::single(SubPath::new(vec![Anchor::corner(Point::new(0.0, 10000.0))], false));
        let g = closest_points(&point, &poly(&[(-10000.0, -10000.0), (10000.0, 10000.0)], false)).unwrap();
        assert!((g.distance - 10000.0 / 2.0_f64.sqrt()).abs() < 1e-7 && close(g.to, Point::new(5000.0, 5000.0)), "{g:?}");
    }

    #[test]
    fn an_overflowing_nearest_search_does_not_report_an_endpoint_gap() {
        let line = poly(&[(0.0, 0.0), (2e153, 0.0)], false);
        let point = poly(&[(5e152, 1.0)], false);
        match closest_points(&line, &point) {
            Ok(gap) => assert!((gap.distance - 1.0).abs() <= SLACK, "{gap:?}"),
            Err(error) => assert_eq!(error, GapError::Unresolved),
        }
    }

    #[test]
    fn separated_long_paths_prune_at_the_root() {
        let row = |y| {
            let points: Vec<_> = (0..=MAX_GAP_SEGMENTS / 2).map(|x| Point::new(x as f64, y)).collect();
            PathData::single(SubPath::polyline(&points, false))
        };
        let gap = closest_points(&row(0.0), &row(10.0)).unwrap();
        assert!((gap.distance - 10.0).abs() < 1e-9, "{gap:?}");
    }

    #[test]
    fn empty_huge_and_unfinite_paths_are_refused() {
        let line = poly(&[(0.0, 0.0), (1.0, 0.0)], false);
        assert_eq!(closest_points(&PathData::new(vec![]), &line), Err(GapError::Empty));
        let many: Vec<(f64, f64)> = (0..=MAX_GAP_SEGMENTS).map(|i| (i as f64, (i % 2) as f64)).collect();
        assert_eq!(closest_points(&poly(&many, false), &line), Err(GapError::TooComplex));
        assert_eq!(closest_points(&poly(&[(0.0, 0.0), (f64::NAN, 1.0)], false), &line), Err(GapError::NotFinite));
        let left = poly(&[(-f64::MAX, 0.0)], false);
        let right = poly(&[(f64::MAX, 0.0)], false);
        assert_eq!(closest_points(&left, &right), Err(GapError::NotFinite));
    }
}

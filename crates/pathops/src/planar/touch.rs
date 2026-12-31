//! Places where two outlines touch without crossing.
//!
//! The sweep cuts paths where they cross. Two curves that only touch at a point, or a corner that
//! stands on another path, can come out of it uncut when rounding leaves them a little apart, so
//! the area their contact closes off stays open to the outside. [`join_touches`] gives both paths
//! one anchor at each such contact before the sweep, and [`contacts`] finds the contacts.

use std::f64::consts::{FRAC_PI_2, PI};

use super::index::SHEAR;
use super::live_paint::{boxes_meet, coordinate_bits, segment_key};
use super::*;

/// How many sweep tolerances apart two outlines that touch can lie: the distance within which the
/// planar map takes the copies of one edge as one.
const TOUCH_STEPS: f64 = 16.0;

/// The distance within which outlines touch, for a sweep tolerance of `eps`.
pub(super) fn touch_tolerance(eps: f64) -> f64 {
    TOUCH_STEPS * eps
}

/// The distance within which the gap search leaves outlines that touch to the map's shared
/// anchors: two steps less than [`touch_tolerance`], as distances are up to 1/62 longer in the
/// sweep's frame, and [`snap_horizontals`] can add almost a step there.
pub(super) fn gap_contact(eps: f64) -> f64 {
    (TOUCH_STEPS - 2.0) * eps
}

/// The work [`contacts`] may do for paths of `segments` segments. It bounds art whose curves run
/// beside each other in many places.
pub(super) fn touch_work(segments: usize) -> usize {
    (1 << 21) + 256 * segments
}

/// Do outlines of `shapes` touch at a point, so that [`join_touches`] may part an area there? True
/// as well when there are too many places to look at.
pub(crate) fn outlines_touch(shapes: &[Shape]) -> bool {
    let mut paths = BezPath::new();
    for sp in shapes.iter().flat_map(|s| &s.path.subpaths).filter(|sp| sp.anchors.len() >= 2) {
        sp.to_bezpath_into(&mut paths);
    }
    // The map searches the paths in the sweep's frame, with nearly equal heights made equal, and
    // takes its tolerance from every control point there. It has no map of paths that have none.
    paths.apply_affine(SHEAR);
    let Ok(eps) = eps_for([&paths]) else { return false };
    snap_horizontals(&mut [&mut paths], eps);
    let mut segs = Distinct::default();
    for s in paths.segments() {
        segs.add(s);
    }
    contacts(&segs.segs, Reach::of(eps), &mut touch_work(segs.segs.len())).map_or(true, |c| !c.is_empty())
}

/// The most pairs of pieces [`Search::smooth`] looks at for one pair of segments. The contacts
/// found up to there count, and the search goes on with the next pair: two curves that run along
/// each other must not leave the rest of the art without its shared anchors.
const PIECE_PAIRS: usize = 1024;

/// The directions a segment runs in: an angle, and how far to either side of it they turn.
#[derive(Clone, Copy)]
pub(super) struct Turning {
    angle: f64,
    half: f64,
}

impl Turning {
    /// The directions of `s`, which lie among those between its control points. `None` when they
    /// can span half a turn or more, or `s` has no length.
    pub(super) fn of(s: &PathSeg) -> Option<Self> {
        let c = s.to_cubic();
        Self::among(&[c.p1 - c.p0, c.p2 - c.p1, c.p3 - c.p2])
    }

    /// The directions square to the ways from a point in box `a` to one in box `b`. `None` when
    /// they can span half a turn or more, as when the boxes meet.
    pub(super) fn across(a: kurbo::Rect, b: kurbo::Rect) -> Option<Self> {
        let (x, y) = ([b.x0 - a.x1, b.x1 - a.x0], [b.y0 - a.y1, b.y1 - a.y0]);
        let apart = x[0] > 0.0 || x[1] < 0.0 || y[0] > 0.0 || y[1] < 0.0;
        let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| kurbo::Vec2::new(-y[j], x[i]));
        if apart { Self::among(&corners) } else { None }
    }

    /// The directions between those of `ways`.
    fn among(ways: &[kurbo::Vec2]) -> Option<Self> {
        let dirs: Vec<kurbo::Vec2> = ways.iter().filter(|v| v.hypot2() > 0.0).map(|&v| v / v.hypot()).collect();
        let mean = dirs.iter().fold(kurbo::Vec2::ZERO, |a, &v| a + v);
        // Opposite directions cancel out, and control points far out can overflow.
        if mean.hypot().partial_cmp(&1e-9) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let half = dirs.iter().map(|v| mean.cross(*v).abs().atan2(mean.dot(*v))).fold(0.0, f64::max);
        (half < FRAC_PI_2).then(|| Self { angle: mean.atan2(), half })
    }
}

/// Can a segment that turns through `a` run parallel to one that turns through `b` somewhere, in
/// the same or the opposite direction, to within `slack` radians?
pub(super) fn can_be_parallel(a: Option<Turning>, b: Option<Turning>, slack: f64) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return true };
    let off = (a.angle - b.angle).rem_euclid(PI);
    off.min(PI - off) <= a.half + b.half + slack
}

/// The distances [`contacts`] looks for, each from and to.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    /// Between two curves that run in the same direction where they are nearest, negative where
    /// they overlap by that much.
    pub(super) smooth: (f64, f64),
    /// Between an anchor and another path.
    pub(super) corner: (f64, f64),
}

impl Reach {
    /// Where [`join_touches`] joins outlines, for a sweep tolerance of `eps`. The sweep joins an
    /// anchor to a path a rounding error away, and cuts curves that overlap by more than its
    /// tolerance where they cross.
    fn of(eps: f64) -> Self {
        let tol = touch_tolerance(eps);
        Self { smooth: (-4.0 * eps, tol), corner: (eps / 64.0, tol) }
    }
}

/// A place on a segment: its index and the parameter.
pub(super) type On = (usize, f64);

/// Two segments' places that touch, and the points there.
#[derive(Clone, Copy, Debug)]
pub(super) struct Contact {
    pub(super) at: [On; 2],
    pub(super) points: [Point; 2],
    /// Whether an anchor lies nearer the other path than the reach starts.
    pub(super) held: bool,
}

/// The places where two of `segs` touch at a single point within `reach`: where two curves run
/// side by side for a moment, and where an end of one lies beside another. Segments that follow
/// each other for a stretch, such as two copies of one edge, touch only at their ends. Anchors
/// nearer another path than the reach starts are listed too, as `held`, unless they are an anchor
/// of it as well. Segments less than 8 times as long as the farthest reach only give those. Each
/// pair of segments compared costs `left`, as does the search along curves, which stops after
/// [`PIECE_PAIRS`] pairs of pieces of two segments.
pub(super) fn contacts(segs: &[PathSeg], reach: Reach, left: &mut usize) -> Result<Vec<Contact>, TooManyPieces> {
    let far = reach.smooth.1.max(reach.corner.1);
    let items: Vec<(kurbo::Rect, usize)> = segs.iter().enumerate().map(|(i, s)| (s.bounding_box(), i)).filter(|(b, _)| b.is_finite()).collect();
    let mut search = Search { segs, reach, far, left, out: vec![] };
    Tree::new(items).pairs(far, &mut search)?;
    Ok(search.out)
}

struct Search<'a> {
    segs: &'a [PathSeg],
    reach: Reach,
    far: f64,
    left: &'a mut usize,
    out: Vec<Contact>,
}

impl Search<'_> {
    fn spend(&mut self, amount: usize) -> Result<(), TooManyPieces> {
        *self.left = self.left.checked_sub(amount).ok_or(TooManyPieces)?;
        Ok(())
    }

    fn pair(&mut self, i: usize, j: usize) -> Result<(), TooManyPieces> {
        let (Some(&a), Some(&b)) = (self.segs.get(i), self.segs.get(j)) else { return Ok(()) };
        let [long_a, long_b] = [a, b].map(|s| extent(&s) >= 8.0 * self.far);
        if !long_a && !long_b {
            return Ok(());
        }
        if long_a && long_b && !matches!((a, b), (PathSeg::Line(_), PathSeg::Line(_))) {
            self.smooth((i, a), (j, b))?;
        }
        let from = self.out.len();
        if long_b {
            self.corners((i, a), (j, b), true)?;
        }
        if long_a {
            self.corners((j, b), (i, a), !long_b)?;
        }
        if !(long_a && long_b) {
            // Only the anchors that lie on the other: moving one could turn a short segment round.
            let short = self.out.split_off(from);
            self.out.extend(short.into_iter().filter(|c| c.held));
        }
        Ok(())
    }

    /// The ends of `a` that lie beside `b`. Two ends beside each other count once, with
    /// `both_ends`.
    fn corners(&mut self, (i, a): (usize, PathSeg), (j, b): (usize, PathSeg), both_ends: bool) -> Result<(), TooManyPieces> {
        use kurbo::ParamCurveNearest;
        let (min, max) = self.reach.corner;
        let bounds = b.bounding_box().inflate(max, max);
        for (s, p) in [(0.0, a.start()), (1.0, a.end())] {
            if !boxes_meet(bounds, kurbo::Rect::from_points(p, p)) {
                continue;
            }
            let ends = [(0.0, b.start()), (1.0, b.end())];
            let end = ends.into_iter().min_by(|x, y| x.1.distance_squared(p).total_cmp(&y.1.distance_squared(p)));
            let (t, q) = match end {
                Some(end) if end.1.distance(p) <= max => {
                    if !both_ends {
                        continue;
                    }
                    end
                }
                _ => {
                    self.spend(16)?;
                    let t = b.nearest(p, 1e-12).t;
                    (t, b.eval(t))
                }
            };
            let d = p.distance(q);
            if p != q && d > min && d <= max {
                self.out.push(Contact { at: [(i, s), (j, t)], points: [p, q], held: false });
            } else if d <= min && !(p == q && (t == 0.0 || t == 1.0)) {
                self.out.push(Contact { at: [(i, s), (j, t)], points: [p, q], held: true });
            }
        }
        Ok(())
    }

    /// The places where `a` and `b` run parallel right beside each other and turn away from each
    /// other on both sides. The pieces of both are halved until each turns little, leaving out
    /// pairs that lie apart or can't be parallel; what is left is solved from the middle.
    fn smooth(&mut self, (i, a): (usize, PathSeg), (j, b): (usize, PathSeg)) -> Result<(), TooManyPieces> {
        let far = self.far;
        let whole = (0.0, 1.0);
        let mut pending = vec![(whole, whole)];
        let mut looked = 0;
        while let Some((ra, rb)) = pending.pop() {
            looked += 1;
            if looked > PIECE_PAIRS {
                break;
            }
            self.spend(4)?;
            let (pa, pb) = (a.subsegment(ra.0..ra.1), b.subsegment(rb.0..rb.1));
            if !boxes_meet(pa.bounding_box().inflate(far, far), pb.bounding_box()) {
                continue;
            }
            let (ta, tb) = (Turning::of(&pa), Turning::of(&pb));
            if !can_be_parallel(ta, tb, 1e-9) {
                continue;
            }
            if let (Some(ta), Some(tb)) = (ta, tb)
                && part_at_an_end((&pa, ta), (&pb, tb))
            {
                continue;
            }
            let half = |t: Option<Turning>| t.map_or(PI, |t| t.half);
            let turn = half(ta) + half(tb);
            if turn < 0.3 {
                self.spend(16)?;
                if let Some((s, t)) = side_by_side(a, b, ra, rb) {
                    self.settle((i, a, s), (j, b, t))?;
                }
                // A piece that bends both ways can run beside the other in two places. A straight
                // one can seem to by a rounding error, far less than the reach.
                let bends = |s: &PathSeg, t: Option<Turning>| half(t) * extent(s) > 1e-3 * far && bends_both_ways(s);
                if turn < 0.05 && !(bends(&pa, ta) || bends(&pb, tb)) || extent(&pa).max(extent(&pb)) < 8.0 * far {
                    continue;
                }
            }
            if half(ta) >= half(tb) {
                let mid = ra.0.midpoint(ra.1);
                pending.extend([((mid, ra.1), rb), ((ra.0, mid), rb)]);
            } else {
                let mid = rb.0.midpoint(rb.1);
                pending.extend([(ra, (mid, rb.1)), (ra, (rb.0, mid))]);
            }
        }
        Ok(())
    }

    /// Keeps the place where `a` and `b` run side by side when they are within reach there and
    /// bend apart within their length, so that it is a single point. Where they bend apart more
    /// slowly, it is left out if an end of one lies within reach of the other: the two share that
    /// anchor, or [`corners`](Self::corners) gives it.
    fn settle(&mut self, (i, a, s): (usize, PathSeg, f64), (j, b, t): (usize, PathSeg, f64)) -> Result<(), TooManyPieces> {
        use kurbo::ParamCurveNearest;
        let (p, q) = (a.eval(s), b.eval(t));
        let gap = q - p;
        let [(da, dda), (db, ddb)] = [slopes(a, s), slopes(b, t)];
        let across = kurbo::Vec2::new(-da.y, da.x) / da.hypot();
        let across = if gap.dot(across) < 0.0 { -across } else { across };
        // How fast `b` bends away from `a` towards its own side.
        let bend = ddb.dot(across) / db.hypot2() - dda.dot(across) / da.hypot2();
        let apart = if bend > 0.0 { gap.hypot() } else { -gap.hypot() };
        // How far along the curves get another `room` apart.
        let run = |room: f64| (2.0 * room / bend.abs()).sqrt();
        let size = extent(&a).min(extent(&b));
        let slow = run(self.far) > size;
        // An end of the shorter one is at most half its length away, 0.71 times the extent.
        if bend.is_nan() || slow && run(self.far - apart.max(0.0)) >= 0.75 * size {
            return Ok(());
        }
        let (min, max) = self.reach.smooth;
        // Halves of a piece can give the place that the whole piece gave.
        let mut pair = self.out.iter().rev().take_while(|c| (c.at[0].0, c.at[1].0) == (i, j));
        let found = pair.any(|c| (c.at[0].1 - s).abs().max((c.at[1].1 - t).abs()) < 1e-6);
        if apart < min || apart > max || found {
            return Ok(());
        }
        if slow {
            // That is an estimate, and an end can lie nearer.
            self.spend(64)?;
            let beside = |p: Point, c: &PathSeg| p.distance(c.eval(c.nearest(p, 1e-12).t)) <= self.reach.corner.1;
            if [a.start(), a.end()].into_iter().any(|p| beside(p, &b)) || [b.start(), b.end()].into_iter().any(|p| beside(p, &a)) {
                return Ok(());
            }
        }
        self.out.push(Contact { at: [(i, s), (j, t)], points: [p, q], held: false });
        Ok(())
    }
}

/// Do two pieces that share an end run apart from it, each within directions of its own? They
/// come near each other nowhere else then.
fn part_at_an_end((a, ta): (&PathSeg, Turning), (b, tb): (&PathSeg, Turning)) -> bool {
    let from = |s: &PathSeg, t: Turning, end: Point| {
        let back = if s.start() == end { 0.0 } else { PI };
        (s.start() == end || s.end() == end).then_some(t.angle + back)
    };
    [a.start(), a.end()].into_iter().any(|end| {
        let (Some(x), Some(y)) = (from(a, ta, end), from(b, tb, end)) else { return false };
        let off = (x - y).rem_euclid(2.0 * PI);
        off.min(2.0 * PI - off) > ta.half + tb.half + 0.1
    })
}

/// The longer side of the bounds of `s`.
fn extent(s: &PathSeg) -> f64 {
    let b = s.bounding_box();
    b.width().max(b.height())
}

/// Can `s` turn to the left in one part and to the right in another?
fn bends_both_ways(s: &PathSeg) -> bool {
    let c = s.to_cubic();
    let (u, v, w) = (c.p1 - c.p0, c.p2 - c.p1, c.p3 - c.p2);
    u.cross(v) * v.cross(w) < 0.0
}

/// The first and second derivatives of `c` at `t`.
fn slopes(c: PathSeg, t: f64) -> (kurbo::Vec2, kurbo::Vec2) {
    use kurbo::ParamCurveDeriv;
    let d = c.to_cubic().deriv();
    (d.eval(t).to_vec2(), d.deriv().eval(t).to_vec2())
}

/// Solves for the parameters in `ra` and `rb` where the curves are parallel and the way from one
/// to the other is square to both, from the middle of the ranges. `None` when the steps leave the
/// ranges or don't settle, as between two copies of one curve.
fn side_by_side(a: PathSeg, b: PathSeg, ra: (f64, f64), rb: (f64, f64)) -> Option<(f64, f64)> {
    const STEPS: usize = 16;
    let within = |v: f64, r: (f64, f64), slack: f64| v >= r.0 - slack && v <= r.1 + slack;
    let (mut s, mut t) = (ra.0.midpoint(ra.1), rb.0.midpoint(rb.1));
    for _ in 0..STEPS {
        let [(da, dda), (db, ddb)] = [slopes(a, s), slopes(b, t)];
        let gap = b.eval(t) - a.eval(s);
        let (f, g) = (da.cross(db), gap.dot(da));
        let (fs, ft) = (dda.cross(db), da.cross(ddb));
        let (gs, gt) = (gap.dot(dda) - da.hypot2(), db.dot(da));
        let det = fs * gt - ft * gs;
        let (ds, dt) = ((ft * g - f * gt) / det, (gs * f - fs * g) / det);
        if !(ds.is_finite() && dt.is_finite()) {
            return None;
        }
        (s, t) = (s + ds, t + dt);
        if !within(s, ra, ra.1 - ra.0) || !within(t, rb, rb.1 - rb.0) {
            return None;
        }
        // Each step squares what is left, so the next one would be a rounding error.
        if ds.abs().max(dt.abs()) < 1e-9 {
            return (within(s, ra, 1e-9) && within(t, rb, 1e-9)).then(|| (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0)));
        }
    }
    None
}

/// Boxes in a binary tree, to list the pairs that lie near each other.
struct Tree {
    items: Vec<(kurbo::Rect, usize)>,
    /// Each node's bounds, its run of `items` and, unless it is a leaf, its two children.
    nodes: Vec<(kurbo::Rect, std::ops::Range<usize>, Option<[usize; 2]>)>,
}

impl Tree {
    const LEAF: usize = 4;

    fn new(mut items: Vec<(kurbo::Rect, usize)>) -> Self {
        let bounds = |items: &[(kurbo::Rect, usize)]| items.iter().map(|i| i.0).reduce(|a, b| a.union(b)).unwrap_or_default();
        let mut nodes = vec![(bounds(&items), 0..items.len(), None)];
        let mut at = 0;
        while let Some((r, run, _)) = nodes.get(at).cloned() {
            if run.len() > Self::LEAF {
                let mid = run.start + run.len() / 2;
                let center = |b: &kurbo::Rect| if r.width() >= r.height() { b.center().x } else { b.center().y };
                if let Some(part) = items.get_mut(run.clone()) {
                    part.select_nth_unstable_by(run.len() / 2, |a, b| center(&a.0).total_cmp(&center(&b.0)).then(a.1.cmp(&b.1)));
                }
                let children = [nodes.len(), nodes.len() + 1];
                for part in [run.start..mid, mid..run.end] {
                    nodes.push((bounds(items.get(part.clone()).unwrap_or_default()), part, None));
                }
                if let Some(node) = nodes.get_mut(at) {
                    node.2 = Some(children);
                }
            }
            at += 1;
        }
        Self { items, nodes }
    }

    /// Gives `search` each pair of items whose boxes come within `far` of each other, once.
    fn pairs(&self, far: f64, search: &mut Search<'_>) -> Result<(), TooManyPieces> {
        let mut pending = vec![(0, 0)];
        while let Some((m, n)) = pending.pop() {
            search.spend(1)?;
            let (Some(x), Some(y)) = (self.nodes.get(m), self.nodes.get(n)) else { continue };
            if m != n && !boxes_meet(x.0.inflate(far, far), y.0) {
                continue;
            }
            match (x.2, y.2) {
                (Some([a, b]), _) if m == n => pending.extend([(a, a), (b, b), (a, b)]),
                (None, None) => {
                    for (k, a) in self.run(&x.1).iter().enumerate() {
                        let others = if m == n { &self.run(&x.1)[k + 1..] } else { self.run(&y.1) };
                        for b in others {
                            search.spend(1)?;
                            if boxes_meet(a.0.inflate(far, far), b.0) {
                                search.pair(a.1.min(b.1), a.1.max(b.1))?;
                            }
                        }
                    }
                }
                (Some([a, b]), None) => pending.extend([(a, n), (b, n)]),
                (Some([a, b]), _) if x.1.len() >= y.1.len() => pending.extend([(a, n), (b, n)]),
                (_, Some([a, b])) => pending.extend([(m, a), (m, b)]),
            }
        }
        Ok(())
    }

    fn run(&self, run: &std::ops::Range<usize>) -> &[(kurbo::Rect, usize)] {
        self.items.get(run.clone()).unwrap_or_default()
    }
}

/// The segments of some paths, those that are the same or run back along another listed once.
#[derive(Default)]
pub(super) struct Distinct {
    pub(super) segs: Vec<PathSeg>,
    by_key: HashMap<(usize, [u64; 8]), usize>,
}

impl Distinct {
    pub(super) fn add(&mut self, s: PathSeg) {
        let (key, _) = Self::key(&s);
        let next = self.segs.len();
        self.by_key.entry(key).or_insert_with(|| {
            self.segs.push(if Self::key(&s).1 { s.reverse() } else { s });
            next
        });
    }

    /// The key of `s`, the same for `s` reversed, and whether it is that of `s` reversed.
    fn key(s: &PathSeg) -> ((usize, [u64; 8]), bool) {
        let (on, back) = (segment_key(s), segment_key(&s.reverse()));
        if back < on { (back, true) } else { (on, false) }
    }

    /// The index of `s`, and whether it is listed the other way round.
    fn find(&self, s: &PathSeg) -> Option<(usize, bool)> {
        let (key, back) = Self::key(s);
        self.by_key.get(&key).map(|&i| (i, back))
    }
}

/// A place of a contact: a segment, the parameter and point on it, and whether that is an anchor.
type Place = (On, Point, bool);

/// The places of contacts, in groups that get one anchor each.
struct Spots {
    tol: f64,
    places: Vec<Place>,
    parent: Vec<usize>,
    /// For the root of each group, its bounds and whether an inexact contact is in it.
    groups: Vec<(kurbo::Rect, bool)>,
    anchors: HashMap<[u64; 2], usize>,
    /// The places on each segment by the cell of a grid they lie in.
    cells: HashMap<(usize, i64, i64), Vec<usize>>,
}

impl Spots {
    fn new(tol: f64) -> Self {
        Self { tol, places: vec![], parent: vec![], groups: vec![], anchors: HashMap::new(), cells: HashMap::new() }
    }

    /// The index of `place`: that of the same anchor, or of a place within `tol` on the same segment.
    fn index(&mut self, place: Place) -> usize {
        let ((i, _), p, anchor) = place;
        let next = self.places.len();
        let found = if anchor {
            *self.anchors.entry(point_key(p)).or_insert(next)
        } else {
            let (x, y) = ((p.x / self.tol).floor() as i64, (p.y / self.tol).floor() as i64);
            let around = [-1, 0, 1].into_iter().flat_map(|dx| [-1, 0, 1].map(|dy| (i, x.saturating_add(dx), y.saturating_add(dy))));
            let mut near = around.filter_map(|c| self.cells.get(&c)).flatten();
            let near = near.find(|&&k| self.places.get(k).is_some_and(|o| o.1.distance(p) <= self.tol)).copied();
            near.unwrap_or_else(|| {
                self.cells.entry((i, x, y)).or_default().push(next);
                next
            })
        };
        if found == next {
            self.places.push(place);
            self.parent.push(next);
            self.groups.push((kurbo::Rect::from_points(p, p), false));
        }
        found
    }

    /// Puts two places in one group, unless it would reach farther than four contacts in a row.
    fn join(&mut self, a: Place, b: Place, held: bool) {
        let (a, b) = (self.index(a), self.index(b));
        let (a, b) = (find(&mut self.parent, a), find(&mut self.parent, b));
        let (first, rest) = (a.min(b), a.max(b));
        let bounds = self.groups[a].0.union(self.groups[b].0);
        if bounds.width().hypot(bounds.height()) <= 4.0 * self.tol {
            self.groups[first] = (bounds, self.groups[a].1 || self.groups[b].1 || !held);
            self.parent[rest] = first;
        }
    }

    /// Each place with the point its group goes to and whether an inexact contact is in the
    /// group. That point is an anchor of the group if it has one.
    fn placed(mut self) -> Vec<(Place, Point, bool)> {
        let roots: Vec<usize> = (0..self.places.len()).map(|k| find(&mut self.parent, k)).collect();
        let mut to: HashMap<usize, Point> = HashMap::new();
        for (&root, place) in roots.iter().zip(&self.places) {
            if place.2 {
                to.entry(root).or_insert(place.1);
            }
        }
        let placed = roots.iter().zip(&self.places).map(|(&root, &place)| {
            let (bounds, inexact) = self.groups[root];
            (place, to.get(&root).copied().unwrap_or(bounds.center()), inexact)
        });
        placed.collect()
    }
}

/// A contact just beside an anchor of its segment `k`.
struct Beside {
    k: usize,
    near: Place,
    /// The place on the other segment nearest that anchor, and its point.
    on: On,
    point: Point,
    /// The end of the other segment within twice the touch tolerance of that anchor.
    end: Option<(f64, Point)>,
}

/// Where [`join_touches`] cuts segments and moves anchors.
struct Joints {
    segs: Distinct,
    /// The parameters each segment is cut at, and the points there.
    cuts: HashMap<usize, Vec<(f64, Point)>>,
    /// Anchors by their coordinates, and where they go.
    moves: HashMap<[u64; 2], Point>,
}

fn point_key(p: Point) -> [u64; 2] {
    [coordinate_bits(p.x), coordinate_bits(p.y)]
}

/// Gives the outlines `paths` one anchor wherever two of them, or two parts of one, touch without
/// crossing, for a sweep tolerance of `eps`. Points move by at most four times the
/// [`touch_tolerance`]. Where only two outlines touch they move by no more than it, or by twice it
/// where an anchor of one stands in a notch of the other. False, with `paths` as they were, when
/// nothing touches. When the paths run beside each other in too many places for [`touch_work`],
/// they stay as they were.
pub(super) fn join_touches<'a>(paths: impl IntoIterator<Item = &'a mut BezPath>, eps: f64) -> bool {
    let mut paths: Vec<&mut BezPath> = paths.into_iter().collect();
    let Some(joints) = Joints::find(paths.iter().map(|p| &**p), eps) else { return false };
    for p in &mut paths {
        **p = joints.apply(p);
    }
    true
}

/// [`join_touches`] for the sweep's inputs, when the paths it makes hold at most `cap` pairs of
/// segments whose bounds overlap. The inputs stay as they were past that: the cuts add segments,
/// and the sweep's work grows with those pairs.
pub(super) fn join_within(inputs: &mut [(BezPath, usize)], eps: f64, cap: usize) {
    let mut joined: Vec<BezPath> = inputs.iter().map(|p| p.0.clone()).collect();
    if !join_touches(&mut joined, eps) {
        return;
    }
    // The new anchors can lie a rounding error off the height of others.
    snap_horizontals(&mut joined.iter_mut().collect::<Vec<_>>(), eps);
    if crate::budget::sweep_fits_within(&joined, cap) {
        for (input, path) in inputs.iter_mut().zip(joined) {
            input.0 = path;
        }
    }
}

impl Joints {
    fn find<'a>(paths: impl IntoIterator<Item = &'a BezPath>, eps: f64) -> Option<Self> {
        let mut segs = Distinct::default();
        for s in paths.into_iter().flat_map(BezPath::segments) {
            segs.add(s);
        }
        let (tol, reach) = (touch_tolerance(eps), Reach::of(eps));
        let found = contacts(&segs.segs, reach, &mut touch_work(segs.segs.len())).ok()?;
        let mut joints = Self { segs, cuts: HashMap::new(), moves: HashMap::new() };
        let mut spots = Spots::new(tol);
        let beside: Vec<Option<Beside>> = found.iter().map(|c| joints.beside_anchor(c, tol)).collect();
        // The segments beside each anchor, by the end that lies farther than `tol` from it.
        let mut notches: HashMap<[[u64; 2]; 2], Vec<usize>> = HashMap::new();
        for b in beside.iter().flatten() {
            if let Some((_, p)) = b.end.filter(|e| e.1.distance(b.near.1) > tol) {
                notches.entry([point_key(b.near.1), point_key(p)]).or_default().push(b.on.0);
            }
        }
        for (c, beside) in found.iter().zip(&beside) {
            let [a, b] = joints.onto_anchors(c, beside.as_ref(), tol, &notches);
            // Two anchors a rounding error apart are one point to the sweep already.
            spots.join(a, b, c.held || a.2 && b.2 && a.1.distance(b.1) <= reach.corner.0);
        }
        let placed = spots.placed();
        for &(((i, t), p, anchor), spot, _) in placed.iter().filter(|p| p.2) {
            if !anchor {
                joints.cuts.entry(i).or_default().push((t, spot));
            } else if p != spot {
                joints.moves.insert(point_key(p), spot);
            }
        }
        // A segment that changes would leave the anchors that lie on it, so it is cut there too.
        let changed = |i: &usize| {
            let moved = |s: &PathSeg| [s.start(), s.end()].into_iter().any(|p| joints.moves.contains_key(&point_key(p)));
            joints.cuts.contains_key(i) || joints.segs.segs.get(*i).is_some_and(moved)
        };
        let held: Vec<(On, Point)> = placed.iter().filter(|(p, _, inexact)| !inexact && !p.2 && changed(&p.0.0)).map(|p| (p.0.0, p.1)).collect();
        for ((i, t), spot) in held {
            joints.cuts.entry(i).or_default().push((t, spot));
        }
        for cuts in joints.cuts.values_mut() {
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        (!joints.cuts.is_empty() || !joints.moves.is_empty()).then_some(joints)
    }

    /// The anchor within `reach` of the point of `c` on its segment `k`.
    fn anchor(&self, c: &Contact, k: usize, reach: f64) -> Option<Place> {
        let (i, _) = c.at[k];
        let s = self.segs.segs.get(i)?;
        [(0.0, s.start()), (1.0, s.end())].into_iter().find(|(_, p)| p.distance(c.points[k]) <= reach).map(|(t, p)| ((i, t), p, true))
    }

    /// Where `c` goes when it lies just beside an anchor that is within `tol` of the other segment
    /// too.
    fn beside_anchor(&self, c: &Contact, tol: f64) -> Option<Beside> {
        use kurbo::ParamCurveNearest;
        [0, 1].into_iter().find_map(|k| {
            let near = self.anchor(c, k, 16.0 * tol)?;
            let (i, _) = c.at[1 - k];
            let s = self.segs.segs.get(i)?;
            // The other place, moved along beside the anchor.
            let t = s.nearest(near.1, 1e-12).t;
            let q = s.eval(t);
            let ends = [(0.0, s.start()), (1.0, s.end())].into_iter().filter(|(_, p)| p.distance(near.1) <= 2.0 * tol);
            let end = ends.min_by(|x, y| x.1.distance(near.1).total_cmp(&y.1.distance(near.1)));
            (q.distance(near.1) <= tol).then_some(Beside { k, near, on: (i, t), point: q, end })
        })
    }

    /// The two places of `c`, each with its point and whether that is an anchor. A contact
    /// `beside` an anchor goes to it, which leaves no cut off end there. So does the end of the
    /// other segment when it is within `tol` of the anchor, or when another segment that ends there
    /// lies beside the anchor too (`notches`): cuts in both would leave a piece of outline that
    /// runs to that end and back.
    fn onto_anchors(&self, c: &Contact, beside: Option<&Beside>, tol: f64, notches: &HashMap<[[u64; 2]; 2], Vec<usize>>) -> [Place; 2] {
        let Some(&Beside { k, near, on, point, end }) = beside else {
            return [0, 1].map(|k| self.anchor(c, k, 0.0).unwrap_or((c.at[k], c.points[k], false)));
        };
        let notch = |p: Point| notches.get(&[point_key(near.1), point_key(p)]).is_some_and(|s| s.iter().any(|&i| i != on.0));
        let end = end.filter(|e| e.1.distance(near.1) <= tol || notch(e.1));
        let other = end.map_or((on, point, false), |(t, p)| ((on.0, t), p, true));
        if k == 0 { [near, other] } else { [other, near] }
    }

    /// `path` with its anchors moved and its segments cut.
    fn apply(&self, path: &BezPath) -> BezPath {
        let moved = |p: Point| self.moves.get(&point_key(p)).copied().unwrap_or(p);
        let mut out = BezPath::new();
        let mut at = Point::ZERO;
        let mut start = Point::ZERO;
        // The edge that closes a subpath is an element of its own, so that it can be cut too.
        let closing = |at: Point, start: Point| (at != start).then_some(kurbo::PathEl::LineTo(start));
        let mut ends = vec![];
        for el in path.elements() {
            match *el {
                kurbo::PathEl::MoveTo(p) => (at, start) = (p, p),
                kurbo::PathEl::ClosePath => {
                    ends.extend(closing(at, start));
                    at = start;
                }
                kurbo::PathEl::LineTo(p) | kurbo::PathEl::QuadTo(_, p) | kurbo::PathEl::CurveTo(_, _, p) => at = p,
            }
            ends.push(*el);
        }
        for el in &ends {
            let seg = match *el {
                kurbo::PathEl::MoveTo(p) => {
                    at = p;
                    out.move_to(moved(p));
                    continue;
                }
                kurbo::PathEl::ClosePath => {
                    out.close_path();
                    continue;
                }
                kurbo::PathEl::LineTo(p) => PathSeg::Line(kurbo::Line::new(at, p)),
                kurbo::PathEl::QuadTo(c, p) => PathSeg::Quad(kurbo::QuadBez::new(at, c, p)),
                kurbo::PathEl::CurveTo(c, d, p) => PathSeg::Cubic(CubicBez::new(at, c, d, p)),
            };
            at = seg.end();
            let (from, to) = (moved(seg.start()), moved(seg.end()));
            let found = self.segs.find(&seg);
            let cuts = found.and_then(|(i, _)| self.cuts.get(&i)).map(Vec::as_slice).unwrap_or_default();
            if cuts.is_empty() && from == seg.start() && to == seg.end() {
                out.push(*el);
                continue;
            }
            let back = found.is_some_and(|f| f.1);
            let mut stops: Vec<(f64, Point)> = vec![(0.0, from)];
            let ordered: Vec<(f64, Point)> = if back { cuts.iter().rev().map(|&(t, p)| (1.0 - t, p)).collect() } else { cuts.to_vec() };
            for (t, p) in ordered {
                if stops.last().is_some_and(|l| l.1 != p && t > l.0) && p != to {
                    stops.push((t, p));
                }
            }
            stops.push((1.0, to));
            for w in stops.windows(2) {
                let ((t0, p0), (t1, p1)) = (w[0], w[1]);
                if matches!(seg, PathSeg::Line(_)) {
                    out.line_to(p1);
                } else {
                    // The handles move with the anchors.
                    let c = crate::addons::pathtools::part(&seg.to_cubic(), t0, t1);
                    out.curve_to(c.p1 + (p0 - c.p0), c.p2 + (p1 - c.p3), p1);
                }
            }
        }
        out
    }
}

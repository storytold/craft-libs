//! Welding the points the sweep puts at one crossing into one point.
//!
//! Where two paths cross, the sweep can cut each of them at a point of its own and join the two
//! cuts with a stub: an edge too short to see, which leaves two anchors on one spot
//! (vectorcraft#14836). A contour can also end a curve beside the sweep's point and close the gap
//! with a line as short. [`Welds`] finds the stubs once for a whole arrangement and gives each such
//! spot one point, so that every contour through it, those without the stub too, gets the same
//! corner and the faces around it still meet.
//!
//! The ends of the pieces of a straight input edge go onto that edge in the same way
//! ([`Straights`]), so that a cut along it does not lean.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use kurbo::{BezPath, CubicBez, ParamCurve as _, Point, Rect, Vec2};
use linesweeper::topology::{Contours, Topology, WindingNumber};

use crate::boolean::{DEFAULT_PRECISION, Seg, eps_for, to_seg};
use crate::planar::find;
use crate::straight::{Held, Key, Straights, key_of};

/// How wide and how high the points of one crossing can lie apart in the sweep's frame, for a sweep
/// tolerance of `eps` and results refit to `precision`.
///
/// The sweep moves points by a few `eps` at most up and down its frame. Along a path that runs
/// nearly level in it, where the height a cut is found at pins its position down least, a cut can
/// slide further: here up to a small fraction of the precision, below which no edge is drawn
/// anyway.
pub(crate) fn stub_limits(eps: f64, precision: f64) -> (f64, f64) {
    ((precision.min(DEFAULT_PRECISION) / 16.0).max(4.0 * eps), 4.0 * eps)
}

/// The spots where the sweep left points of one crossing apart, each with the point that replaces
/// them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Welds {
    /// By grid cell of size `limits`, the points a contour can end a segment at, each with the point
    /// it goes to: the ends of the stubs, and all points of an arrangement.
    ends: HashMap<(i64, i64), Vec<(Point, Point)>>,
    /// Where each of the points in `ends` goes to, by its [`key_of`]: most ends are one of them.
    exact: HashMap<Key, Point>,
    /// Where the points that those go to are moved after that, by their [`key_of`]: onto the straight
    /// input edges they are on, or onto the points of an earlier weld.
    placed: HashMap<Key, Point>,
    /// The size up to which a piece within one spot is a stub.
    limits: (f64, f64),
}

/// Points joined by stubs, while [`Welds::new`] gathers them.
#[derive(Clone, Copy)]
struct Cluster {
    bounds: Rect,
    /// An input anchor one of the points is.
    anchor: Option<Point>,
    /// A point an earlier weld kept that one of the points is.
    before: Option<Point>,
}

/// An edge's ends, and the way it runs away from each ([`heading`]).
type Headed = ([Point; 2], [Vec2; 2]);

/// The points the sweep left apart at one spot, and the ends of the edges that leave it, each with
/// its heading.
type Spot = (Vec<Point>, Vec<(Point, Vec2)>);

/// Which way the path `segs` runs from its start: to where it is `reach` away. The sweep can put a
/// short level piece between a point and the curve that leaves it, so the tangent does not tell.
fn heading(segs: impl IntoIterator<Item = CubicBez>, reach: f64) -> Vec2 {
    let (mut from, mut to) = (None, Point::ORIGIN);
    for c in segs {
        let start = *from.get_or_insert(c.p0);
        to = c.p3;
        if start.distance(to) > reach {
            let (mut near, mut far) = (0.0, 1.0);
            for _ in 0..24 {
                let t = 0.5 * (near + far);
                if start.distance(c.eval(t)) > reach { far = t } else { near = t }
            }
            to = c.eval(far);
            break;
        }
    }
    from.and_then(|p| crate::fit::unit(to - p)).unwrap_or(Vec2::ZERO)
}

fn reversed(c: CubicBez) -> CubicBez {
    CubicBez::new(c.p3, c.p2, c.p1, c.p0)
}

fn cell_of(p: Point, size: (f64, f64)) -> (i64, i64) {
    ((p.x / size.0).floor() as i64, (p.y / size.1).floor() as i64)
}

/// `c` starting at `to`, a point near its start: cut shorter or run on along itself up to there, so
/// that it stays on its curve, and moved only for what is left sideways.
fn started_at(c: CubicBez, to: Point) -> CubicBez {
    let along = 3.0 * (c.p1 - c.p0);
    let t = (to - c.p0).dot(along) / along.hypot2();
    // A curve that turns away from a short handle is not at `to` there, and only its end moves.
    let c = if t.is_finite() && t < 1.0 && c.eval(t).distance(to) < c.p0.distance(to) { c.subsegment(t..1.0) } else { c };
    CubicBez::new(to, c.p1 + (to - c.p0), c.p2, c.p3)
}

/// `c` with its ends moved to `a` and `b` as [`started_at`] moves a start. The copies of an edge in
/// the faces on its two sides run opposite ways and stay each other's exact reverse.
fn between(c: CubicBez, a: Point, b: Point) -> CubicBez {
    let along = [c.p0.x, c.p0.y, c.p1.x, c.p1.y];
    let back = [c.p3.x, c.p3.y, c.p2.x, c.p2.y];
    let differing = along.iter().zip(&back).map(|(u, v)| u.total_cmp(v)).find(|o| o.is_ne());
    if differing.is_some_and(|o| o.is_gt()) {
        return reversed(between(reversed(c), b, a));
    }
    reversed(started_at(reversed(started_at(c, a)), b))
}

/// The nearest entry to `p` that passes `keep` and is within one grid cell's width and height.
fn nearest<T>(grid: &HashMap<(i64, i64), Vec<T>>, size: (f64, f64), p: Point, at: impl Fn(&T) -> Point, keep: impl Fn(&T) -> bool) -> Option<&T> {
    let (cx, cy) = cell_of(p, size);
    (cx.saturating_sub(1)..=cx.saturating_add(1))
        .flat_map(|x| (cy.saturating_sub(1)..=cy.saturating_add(1)).map(move |y| (x, y)))
        .filter_map(|k| grid.get(&k))
        .flatten()
        .filter(|e| (at(e).x - p.x).abs() <= size.0 && (at(e).y - p.y).abs() <= size.1)
        .filter(|e| keep(e))
        .min_by(|a, b| at(a).distance(p).total_cmp(&at(b).distance(p)))
}

#[cfg(test)]
thread_local! {
    /// The pieces of the arrangements [`Welds::of_topology`] went through on this thread.
    pub(crate) static WELDED_PIECES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Welds {
    /// The spots of the arrangement `top`, swept with tolerance `eps`, for results refit to
    /// `precision`. `anchors` are the inputs' own, and `straights` their straight edges.
    pub(crate) fn of_topology<W: WindingNumber>(top: &Topology<W>, eps: f64, precision: f64, anchors: &[Point], straights: &Straights) -> Self {
        #[cfg(test)]
        WELDED_PIECES.with(|n| n.set(n.get() + top.segment_indices().count()));
        let edges = || top.segment_indices().map(|s| (s, [s.first_half(), s.second_half()].map(|h| top.point(h).to_kurbo())));
        let headed = |wanted: &dyn Fn(Point) -> bool, reach: f64| {
            let wanted: Vec<_> = edges().filter(|(_, ends)| ends.iter().any(|&p| wanted(p))).collect();
            let laid_out: HashSet<_> = wanted.iter().map(|(s, _)| *s).collect();
            // The layout can panic on near-degenerate art, as the sweep can. Without it any cut is as
            // good as another. On the web a panic aborts, so only the edges at a spot are laid out.
            let layout = || top.compute_positions_where(|s| laid_out.contains(&s));
            let Ok(positions) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(layout)) else { return Vec::new() };
            let headed = wanted.into_iter().map(|(s, ends)| {
                let segs: Vec<CubicBez> = positions[s].path.segments().map(|s| to_seg(s).c).collect();
                (ends, [heading(segs.iter().copied(), reach), heading(segs.iter().rev().copied().map(reversed), reach)])
            });
            headed.collect()
        };
        let mut welds = Self::new(edges().map(|e| e.1), headed, eps, precision, anchors, &[]);
        // Where the contours put the pieces of an input curve back together, they find where it ends
        // by its height. On a nearly level stretch that is beside the sweep's point, and a line from
        // one to the other closes the gap. Every end goes back to the point it stands for.
        welds.keep_apart(edges().flat_map(|e| e.1));
        welds.hold(straight_pieces(top), straights);
        welds
    }

    /// Moves the ends of the straight `pieces` onto their edges and returns those holds.
    fn hold(&mut self, pieces: impl Iterator<Item = [Point; 2]>, straights: &Straights) -> Held {
        let held = Held::ends(pieces, |p| self.welded(p), straights, self.limits);
        self.placed = held.moved(self.limits);
        held
    }

    /// Moves those of `points` that lie beside a point of `before` onto it: a second sweep shifts the
    /// points of the first by its tolerance. Only the nearest point that stays on its held edges goes there.
    fn return_to(&mut self, before: &Self, points: impl Iterator<Item = Point>, held: &Held) {
        let slack = self.limits.1;
        let mut kept = HashMap::<_, Vec<_>>::new();
        let mut seen = HashSet::new();
        for p in before.kept().filter(|&p| seen.insert(key_of(p))) {
            kept.entry(cell_of(p, before.limits)).or_default().push(p);
        }
        let mut back: HashMap<Key, (f64, Key, Point)> = HashMap::new();
        for p in points {
            let from = self.welded(p);
            let to = self.moved_to(from);
            let from = key_of(from);
            let same = nearest(&kept, before.limits, to, |p| *p, |&p| held.allows(from, p)).copied();
            let Some((same, far)) = same.map(|q| (q, q.distance(to))).filter(|q| q.1 <= slack) else { continue };
            let nearest = back.entry(key_of(same)).or_insert((far, from, same));
            if far < nearest.0 {
                *nearest = (far, from, same);
            }
        }
        self.placed.extend(back.into_values().map(|(_, from, same)| (from, same)));
    }

    /// Gives those of `points` that are in no spot an entry of their own, so that a spot beside them
    /// does not take them.
    fn keep_apart(&mut self, points: impl Iterator<Item = Point>) {
        for p in points {
            if let Entry::Vacant(here) = self.exact.entry(key_of(p)) {
                here.insert(p);
                self.ends.entry(cell_of(p, self.limits)).or_default().push((p, p));
            }
        }
    }

    /// The spots of the contours `c` of one region, whose sweep is gone. Where `before`, the welds of
    /// the arrangement the region comes from, has a point, that point is kept, and two of its points
    /// stay two, so that the region still meets the faces around it. `straights` are the straight
    /// edges of the inputs.
    pub(crate) fn of_contours(c: &Contours, precision: f64, anchors: &[Point], straights: &Straights, before: Option<&Self>) -> Self {
        // Coordinates `eps_for` refuses never get through a sweep.
        let Ok(eps) = eps_for(c.contours().map(|ct| &ct.path)) else { return Self::default() };
        let segs = || c.contours().flat_map(|ct| ct.path.segments()).map(to_seg);
        let kept: Vec<Point> = before.map(|w| w.kept().collect()).unwrap_or_default();
        let mut welds = Self::of_segments(|| segs().map(|s| s.c), eps, precision, anchors, &kept);
        let held = welds.hold(segs().filter(|s| s.line).map(|s| [s.c.p0, s.c.p3]), straights);
        if let Some(before) = before {
            welds.return_to(before, segs().flat_map(|s| [s.c.p0, s.c.p3]), &held);
        }
        welds
    }

    /// The points the ends of the contours go to.
    fn kept(&self) -> impl Iterator<Item = Point> + '_ {
        self.ends.values().flatten().map(|e| self.moved_to(e.1))
    }

    fn of_segments<I: Iterator<Item = CubicBez>>(segs: impl Fn() -> I, eps: f64, precision: f64, anchors: &[Point], before: &[Point]) -> Self {
        let headed = |wanted: &dyn Fn(Point) -> bool, reach: f64| {
            let wanted = segs().filter(|s| wanted(s.p0) || wanted(s.p3));
            wanted.map(|s| ([s.p0, s.p3], [heading([s], reach), heading([reversed(s)], reach)])).collect()
        };
        let mut welds = Self::new(segs().map(|s| [s.p0, s.p3]), headed, eps, precision, anchors, before);
        if !welds.ends.is_empty() {
            welds.keep_apart(segs().flat_map(|s| [s.p0, s.p3]));
        }
        welds
    }

    /// The spots that those of `edges` within [`stub_limits`] join up. A spot as a whole stays
    /// within the limits and holds one input anchor at most: a run of short segments the art was
    /// drawn with is not one stub after another.
    ///
    /// Every edge at a spot moves to the one point kept, which slides a level edge along itself and
    /// bends a steep one. The point kept is the one that moves the edges sideways least, an input
    /// anchor before others as good. An input anchor that is not as good stays apart: the crossing
    /// is really beside it. A point of `before`, which an earlier weld kept, goes first of all, and a
    /// spot holds one of those at most too.
    /// `headed` gives the edges with an end that passes the test it is given, headed by a reach.
    fn new(
        edges: impl Iterator<Item = [Point; 2]>,
        headed: impl FnOnce(&dyn Fn(Point) -> bool, f64) -> Vec<Headed>,
        eps: f64,
        precision: f64,
        anchors: &[Point],
        before: &[Point],
    ) -> Self {
        let limits = stub_limits(eps, precision);
        // How far the sweep moves points at most.
        let slack = limits.1;
        let fits = |r: Rect| r.width() <= limits.0 && r.height() <= limits.1;
        let stubs: Vec<[Point; 2]> = edges.filter(|[a, b]| a != b && fits(Rect::from_points(*a, *b))).collect();
        if stubs.is_empty() {
            return Self { limits, ..Self::default() };
        }
        let grid = |points: &[Point]| {
            let mut near: HashMap<(i64, i64), Vec<Point>> = HashMap::new();
            let mut seen = HashSet::new();
            for &a in points.iter().filter(|&&a| seen.insert(key_of(a))) {
                near.entry(cell_of(a, (slack, slack))).or_default().push(a);
            }
            near
        };
        let (anchors, before) = (grid(anchors), grid(before));
        let anchor_at = |p: Point| nearest(&anchors, (slack, slack), p, |a| *a, |_| true).copied();
        let before_at = |p: Point| nearest(&before, (slack, slack), p, |a| *a, |_| true).copied();
        let mut ids: HashMap<Key, usize> = HashMap::new();
        let mut points: Vec<Point> = Vec::new();
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut parent: Vec<usize> = Vec::new();
        for ends in stubs {
            let [a, b] = ends.map(|p| {
                let id = *ids.entry(key_of(p)).or_insert_with(|| {
                    points.push(p);
                    clusters.push(Cluster { bounds: Rect::from_points(p, p), anchor: anchor_at(p), before: before_at(p) });
                    parent.push(parent.len());
                    parent.len() - 1
                });
                find(&mut parent, id)
            });
            let (root, child) = (a.min(b), a.max(b));
            let (Some(&r), Some(&c)) = (clusters.get(root), clusters.get(child)) else { continue };
            let bounds = r.bounds.union(c.bounds);
            // Two anchors further apart than the sweep's tolerance are the art's own short edge, and
            // two such points an earlier weld left apart are corners of the faces around.
            let two = |p: Option<Point>, q: Option<Point>| matches!((p, q), (Some(p), Some(q)) if p.distance(q) > eps);
            if root == child || two(r.anchor, c.anchor) || two(r.before, c.before) || !fits(bounds) {
                continue;
            }
            if let (Some(slot), Some(up)) = (clusters.get_mut(root), parent.get_mut(child)) {
                *slot = Cluster { bounds, anchor: r.anchor.or(c.anchor), before: r.before.or(c.before) };
                *up = root;
            }
        }
        let root: Vec<usize> = (0..points.len()).map(|i| find(&mut parent, i)).collect();
        let mut spots: HashMap<usize, Spot> = HashMap::new();
        for (&p, &r) in points.iter().zip(&root) {
            spots.entry(r).or_default().0.push(p);
        }
        spots.retain(|_, (cuts, _)| cuts.len() > 1);
        let spot_of = |p: Point| ids.get(&key_of(p)).and_then(|&i| root.get(i)).copied();
        let edges = headed(&|p| spot_of(p).is_some_and(|r| spots.contains_key(&r)), 8.0 * limits.0);
        for (ends, headings) in edges {
            let at = ends.map(spot_of);
            if at[0].is_some() && at[0] == at[1] {
                continue;
            }
            for ((p, heading), r) in ends.into_iter().zip(headings).zip(at) {
                if let Some((_, leaving)) = r.and_then(|r| spots.get_mut(&r)) {
                    leaving.push((p, heading));
                }
            }
        }
        // The point kept at each spot, and whether it is an input anchor.
        let kept: HashMap<usize, (Point, bool)> = spots
            .iter()
            .filter_map(|(&r, (cuts, leaving))| {
                if let Some(same) = clusters.get(r).and_then(|c| c.before) {
                    return Some((r, (same, anchor_at(same).is_some())));
                }
                let sideways = |q: Point| leaving.iter().map(|(p, along)| (q - *p).cross(*along).abs()).fold(0.0, f64::max);
                let moves: Vec<(Point, f64)> = cuts.iter().map(|&q| (q, sideways(q))).collect();
                let least = moves.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
                let anchor = moves.iter().filter(|m| m.1 <= least.1 + slack).find_map(|m| anchor_at(m.0));
                Some((r, (anchor.unwrap_or(least.0), anchor.is_some())))
            })
            .collect();
        let mut welds = Self { limits, ..Self::default() };
        for (&p, r) in points.iter().zip(&root) {
            // An input anchor beside a crossing, rather than on it, stays an anchor of its own.
            let to = kept.get(r).filter(|k| k.1 || anchor_at(p).is_none()).map_or(p, |k| k.0);
            welds.exact.insert(key_of(p), to);
            welds.ends.entry(cell_of(p, limits)).or_default().push((p, to));
        }
        welds
    }

    /// The point the end `p` of a contour's segment goes to: that of the spot it is in, or `p`
    /// itself where there is none, moved onto the straight edges it is on.
    fn point(&self, p: Point) -> Point {
        self.moved_to(self.welded(p))
    }

    /// The point of the spot `p` is in, or `p` itself where there is none.
    fn welded(&self, p: Point) -> Point {
        self.exact.get(&key_of(p)).copied().unwrap_or_else(|| nearest(&self.ends, self.limits, p, |e| e.0, |_| true).map_or(p, |e| e.1))
    }

    /// Where the welded point `p` goes in the end.
    fn moved_to(&self, p: Point) -> Point {
        self.placed.get(&key_of(p)).copied().unwrap_or(p)
    }

    /// Does every point stay where it is?
    fn is_empty(&self) -> bool {
        self.ends.is_empty() && self.placed.is_empty()
    }

    /// `path`, a set of closed contours, with its points welded as [`Self::weld`] does and without
    /// the contours that have no area left. `None` when no point moves.
    pub(crate) fn weld_path(&self, path: &BezPath) -> Option<BezPath> {
        if self.is_empty() {
            return None;
        }
        let path = craft_geom::bez::explicit_moves(path);
        let mut out = BezPath::new();
        for (range, _) in craft_geom::bez::subpaths(&path) {
            let contour = craft_geom::bez::segments(path.elements().get(range).unwrap_or_default());
            let segs = self.moved(contour.into_iter().map(to_seg));
            let Some(first) = segs.first().filter(|_| !flat(&segs)) else { continue };
            out.move_to(first.c.p0);
            for s in &segs {
                if s.line {
                    out.line_to(s.c.p3);
                } else {
                    out.curve_to(s.c.p1, s.c.p2, s.c.p3);
                }
            }
            out.close_path();
        }
        Some(out)
    }

    /// The closed contour `segs` with its points welded and the stubs gone. A contour that would
    /// have no area left stays as it is.
    pub(crate) fn weld(&self, segs: Vec<Seg>) -> Vec<Seg> {
        if self.is_empty() {
            return segs;
        }
        let out = self.moved(segs.iter().copied());
        if flat(&out) { segs } else { out }
    }

    /// `segs` with their ends welded, less the stubs.
    fn moved(&self, segs: impl Iterator<Item = Seg>) -> Vec<Seg> {
        segs.filter_map(|s| {
            let (a, b) = (self.point(s.c.p0), self.point(s.c.p3));
            // Both ends can lie off the spot's points; a longer curve is a loop back to the spot, and
            // so is one that ends where it starts.
            let size = Rect::from_points(s.c.p0, s.c.p3).union_pt(s.c.p1).union_pt(s.c.p2);
            let closed = !s.line && s.c.p0 == s.c.p3 && size.area() > 0.0;
            if a == b && !closed && size.width() <= 3.0 * self.limits.0 && size.height() <= 3.0 * self.limits.1 {
                return None;
            }
            if s.line {
                return Some(Seg::line(a, b));
            }
            Some(Seg { c: between(s.c, a, b), line: false })
        })
        .collect()
    }
}

/// The ends of the pieces of straight edges in the arrangement `top`.
pub(crate) fn straight_pieces<W: WindingNumber>(top: &Topology<W>) -> impl Iterator<Item = [Point; 2]> + '_ {
    let lines = top.segment_indices().filter(|s| to_seg(top.segments[top.orig_seg[*s]].to_kurbo_seg()).line);
    lines.map(|s| [s.first_half(), s.second_half()].map(|h| top.point(h).to_kurbo()))
}

/// Is the closed contour `segs` too few lines to have area?
fn flat(segs: &[Seg]) -> bool {
    segs.len() < 3 && segs.iter().all(|s| s.line)
}

#[cfg(test)]
mod tests {
    use kurbo::PathEl;

    use super::*;

    const EPS: f64 = 1e-6;

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg {
        Seg::line(a.into(), b.into())
    }

    /// Welds that keep each of `points` where it is.
    fn apart(points: &[Point]) -> Welds {
        let mut welds = Welds { limits: stub_limits(EPS, DEFAULT_PRECISION), ..Welds::default() };
        welds.keep_apart(points.iter().copied());
        welds
    }

    #[test]
    fn a_second_sweep_puts_each_point_back_where_the_first_had_it() {
        let [near, far] = [Point::new(5.0, 1.0), Point::new(5.0, 1.0 + 3e-6)];
        let before = apart(&[near, far]);
        // Both came out nearer to the first point; only the nearest of them goes there.
        let [a, b] = [Point::new(5.0 + 2e-7, 1.0), Point::new(5.0, 1.0 + 1.2e-6)];
        let elsewhere = Point::new(9.0, 9.0);
        let mut welds = apart(&[a, b, elsewhere]);
        welds.return_to(&before, [a, b, b, a, elsewhere].into_iter(), &Held::default());
        assert_eq!([a, b, elsewhere].map(|p| welds.point(p)), [near, b, elsewhere]);
    }

    #[test]
    fn a_second_sweep_finds_a_point_that_moved_into_another_cell() {
        let [swept, placed, again] = [3.8e-6, 7.7e-6, 8.1e-6].map(|y| Point::new(5.0, y));
        let mut before = apart(&[swept]);
        before.placed.insert(key_of(swept), placed);
        let mut welds = apart(&[again]);
        welds.return_to(&before, [again].into_iter(), &Held::default());
        assert_eq!(welds.point(again), placed);
    }

    #[test]
    fn a_second_sweep_only_returns_held_points_to_their_edge() {
        let outline = BezPath::from_vec(vec![PathEl::MoveTo((0.1, 0.0).into()), PathEl::LineTo((0.1, 9.0).into())]);
        let [a, b] = [(0.1 + 1e-6, 2.0), (0.1 - 1e-6, 7.0)].map(Point::from);
        let [off_a, off_b, on] = [(0.1 + 1e-6, 2.0), (0.1 + 5e-7, 7.0), (0.1, 7.0 + 1e-6)].map(Point::from);
        let mut welds = apart(&[a, b]);
        let held = welds.hold([[a, b]].into_iter(), &Straights::of([&outline]));
        welds.return_to(&apart(&[off_a, off_b, on]), [a, b].into_iter(), &held);
        assert_eq!([a, b].map(|p| welds.point(p)), [Point::new(0.1, 2.0), on]);
    }

    #[test]
    fn the_ends_of_a_straight_piece_go_onto_its_edge() {
        let outline = BezPath::from_vec(vec![PathEl::MoveTo((0.1, 0.0).into()), PathEl::LineTo((0.1, 9.0).into())]);
        let [a, b, other] = [(0.1 + 1e-6, 2.0), (0.1 - 1e-6, 7.0), (0.1 + 1e-6, 8.0)].map(Point::from);
        let mut welds = apart(&[a, b, other]);
        welds.hold([[a, b]].into_iter(), &Straights::of([&outline]));
        assert!(!welds.is_empty());
        assert_eq!([a, b, other].map(|p| welds.point(p)), [Point::new(0.1, 2.0), Point::new(0.1, 7.0), other]);
    }

    /// The closed outline through `pts`.
    fn ring(pts: &[(f64, f64)]) -> Vec<Seg> {
        let mut ends = pts.iter().skip(1).chain(pts.first());
        pts.iter().filter_map(|&a| Some(line(a, *ends.next()?))).collect()
    }

    fn welds(edges: &[Seg], precision: f64, anchors: &[(f64, f64)]) -> Welds {
        let anchors: Vec<Point> = anchors.iter().map(|&p| p.into()).collect();
        Welds::of_segments(|| edges.iter().map(|s| s.c), EPS, precision, &anchors, &[])
    }

    fn starts(segs: &[Seg]) -> Vec<Point> {
        segs.iter().map(|s| s.c.p0).collect()
    }

    /// The two cuts of a crossing at (10, 0) are one corner on both sides of the stub between them
    /// and in the faces that only have one of the cuts.
    #[test]
    fn every_face_around_a_stub_gets_the_same_corner() {
        let (a, b) = ((10.0, 0.0), (10.0 + 1e-5, 1e-6));
        let above = ring(&[a, b, (20.0, 10.0), (0.0, 10.0)]);
        let below = ring(&[b, a, (0.0, -10.0), (20.0, -10.0)]);
        let left = ring(&[a, (0.0, 10.0), (0.0, -10.0)]);
        let right = ring(&[b, (20.0, -10.0), (20.0, 10.0)]);
        let edges: Vec<Seg> = [&above, &below, &left, &right].into_iter().flatten().copied().collect();
        for anchors in [vec![], vec![b]] {
            let w = welds(&edges, DEFAULT_PRECISION, &anchors);
            let corner = w.point(a.into());
            assert!([a, b].map(Point::from).contains(&corner));
            if !anchors.is_empty() {
                assert_eq!(corner, Point::from(b), "an input anchor stays where it is");
            }
            for face in [&above, &below, &left, &right] {
                let welded = w.weld(face.clone());
                assert_eq!(welded.len(), 3, "{welded:?}");
                assert_eq!(starts(&welded).iter().filter(|p| **p == corner).count(), 1, "{welded:?}");
                assert!(welded.iter().zip(welded.iter().cycle().skip(1)).all(|(s, t)| s.c.p3 == t.c.p0), "{welded:?}");
            }
        }
    }

    /// Where an upright edge crosses a nearly level one, the cut on the upright edge is kept: the
    /// level edge slides along itself, whichever cut comes first. An input anchor of the level edge
    /// beside the crossing stays.
    #[test]
    fn an_upright_edge_stays_straight() {
        let (cut, level) = ((0.0, 0.0), (5e-4, 1e-6));
        let upright = [line((0.0, -10.0), cut), line(cut, (0.0, 10.0))];
        let across = [line((-10.0, 0.0), cut), line(level, (10.0, 0.0))];
        for stub in [line(cut, level), line(level, cut)] {
            let edges: Vec<Seg> = [stub].into_iter().chain(upright).chain(across).collect();
            for (anchors, kept) in [(vec![], cut), (vec![level], level)] {
                let w = welds(&edges, DEFAULT_PRECISION, &anchors);
                assert_eq!([cut, level].map(|p| w.point(p.into())), [cut, kept].map(Point::from));
            }
        }
        // The curve bends only past the short level piece the sweep put before it.
        let bent = [line(cut, (1e-5, 0.0)).c, line((1e-5, 0.0), (1e-5, 10.0)).c];
        assert!(heading(bent, 8.0 * stub_limits(EPS, DEFAULT_PRECISION).0).y > 0.99);
    }

    /// Where the edges at a stub could not be laid out, its ends still become one point.
    #[test]
    fn a_stub_goes_without_the_edges_around_it_too() {
        let (a, b) = (Point::new(0.0, 0.0), Point::new(1e-5, 0.0));
        let w = Welds::new([[a, b]].into_iter(), |_, _| vec![], EPS, DEFAULT_PRECISION, &[b], &[]);
        assert_eq!([a, b].map(|p| w.point(p)), [b; 2]);
    }

    /// A crossing cut twice again in a second sweep keeps the point the first weld gave it, though
    /// the edges the second sweep has left would keep the other cut.
    #[test]
    fn a_second_sweep_keeps_the_point_of_the_first() {
        let (cut, level) = (Point::new(0.0, 0.0), Point::new(5e-4, 0.0));
        let edges = [Seg::line(cut, level), line((0.0, -10.0), (0.0, 0.0)), line((5e-4, 0.0), (10.0, 0.0))];
        let weld = |before: &[Point]| Welds::of_segments(|| edges.iter().map(|s| s.c), EPS, DEFAULT_PRECISION, &[], before);
        let alone = weld(&[]);
        assert_eq!([cut, level].map(|p| alone.point(p)), [cut; 2]);
        assert!(alone.kept().any(|p| p == cut) && !alone.kept().any(|p| p == level));
        // The second sweep moved the point it was given a little.
        let same = Point::new(level.x, 2.0 * EPS);
        let again = weld(&[same]);
        assert_eq!([cut, level].map(|p| again.point(p)), [same; 2]);
        // Two points the first weld left apart are corners of the faces around.
        let both = weld(&[cut, level]);
        assert_eq!([cut, level].map(|p| both.point(p)), [cut, level]);
    }

    /// A point of another contour close beside a crossing, which no stub joins to it, stays.
    #[test]
    fn a_tip_beside_a_stub_stays() {
        let (a, b, tip) = ((0.0, 0.0), (1e-5, 0.0), (4e-4, 0.0));
        let edges = [ring(&[a, b, (10.0, 10.0), (-10.0, 10.0)]), ring(&[tip, (10.0, -10.0), (-10.0, -10.0)])].concat();
        for anchors in [vec![], vec![tip]] {
            let w = welds(&edges, DEFAULT_PRECISION, &anchors);
            assert_eq!(w.point(a.into()), w.point(b.into()));
            assert_eq!(w.point(tip.into()), tip.into());
        }
    }

    /// The two copies of an edge between two faces, which run opposite ways, stay exact reverses
    /// with both ends moved.
    #[test]
    fn copies_of_an_edge_stay_exact_reverses() {
        let arc = CubicBez::new((0.1, 0.2), (27.6, 0.3), (50.3, 22.4), (50.7, 50.0));
        let (a, b) = (Point::new(0.1005, 0.2), Point::new(50.7, 49.9995));
        let moved = between(arc, a, b);
        assert_eq!((moved.p0, moved.p3), (a, b));
        assert_eq!(reversed(between(reversed(arc), b, a)), moved);
        // A loop's ends do not tell its two ways apart; its handles do.
        let petal = CubicBez::new((0.0, 0.0), (10.0, 10.0), (-10.0, 10.0), (0.0, 0.0));
        let (a, b) = (Point::new(3e-4, 3e-4), Point::new(-2e-4, 2e-4));
        assert_eq!(reversed(between(reversed(petal), b, a)), between(petal, a, b));
    }

    /// A curve whose end moves along it stays on its curve, cut shorter or run on, all the way.
    #[test]
    fn a_curve_slides_along_itself() {
        let arc = CubicBez::new((0.0, 0.0), (27.6, 0.0), (50.0, 22.4), (50.0, 50.0));
        for by in [-5e-4, 5e-4] {
            let slid = started_at(arc, Point::new(by, 0.0));
            assert_eq!((slid.p0, slid.p3), (Point::new(by, 0.0), arc.p3));
            // Where on the arc, or on its run past its start, the end now is.
            let t = by / (3.0 * arc.p1.x);
            for k in 0..=20 {
                let s = f64::from(k) / 20.0;
                let off = slid.eval(s).distance(arc.eval(t + s * (1.0 - t)));
                assert!(off < 1e-7, "{by}: {off} off the arc at {s}");
            }
        }
        // With no handle to follow, or one too short to follow that far, only the end moves.
        for (handle, by) in [(0.0, 5e-4), (0.002, 5e-4), (0.002, -5e-4)] {
            let curve = CubicBez::new((0.0, 0.0), (handle, 0.0), (50.0, 22.4), (50.0, 50.0));
            let moved = started_at(curve, Point::new(by, 0.0));
            assert_eq!((moved.p0, moved.p1), (Point::new(by, 0.0), Point::new(handle + by, 0.0)));
            assert_eq!((moved.p2, moved.p3), (curve.p2, curve.p3));
        }
    }

    /// The two ends of a short edge the art was drawn with stay apart where another path cuts it
    /// between them, however near to one of them.
    #[test]
    fn a_cut_in_a_short_edge_goes_to_one_of_its_ends() {
        let (a, b) = ((0.0, 0.0), (5e-4, 0.0));
        for (x, end) in [(4.97e-4, b), (4.95e-4, a)] {
            let cut = (x, 0.0);
            let edges = [line(a, cut), line(cut, b), line(b, (10.0, 10.0)), line((-10.0, 10.0), a)];
            let w = welds(&edges, DEFAULT_PRECISION, &[a, b]);
            assert_eq!([a, b, cut].map(|p| w.point(p.into())), [a, b, end].map(Point::from));
        }
    }

    /// An input anchor the sweep moved a few times its tolerance is still one.
    #[test]
    fn anchors_the_sweep_moved_are_still_anchors() {
        let step = 1e-4;
        let swept: Vec<(f64, f64)> = (0..6).map(|k| (f64::from(k) * step, 0.0)).chain([(0.0, 10.0)]).collect();
        let drawn: Vec<(f64, f64)> = swept.iter().map(|&(x, y)| (x, y + 3.0 * EPS)).collect();
        let edges = ring(&swept);
        assert_eq!(starts(&welds(&edges, DEFAULT_PRECISION, &drawn).weld(edges.clone())), starts(&edges));
    }

    /// Short level edges the art was drawn with stay, and so does a cut a precision finer than the
    /// default can show.
    #[test]
    fn edges_that_are_no_stub_stay() {
        let step = 1e-4;
        let drawn: Vec<(f64, f64)> = (0..6).map(|k| (f64::from(k) * step, 0.0)).chain([(0.0, 10.0)]).collect();
        let edges = ring(&drawn);
        assert_eq!(starts(&welds(&edges, DEFAULT_PRECISION, &drawn).weld(edges.clone())), starts(&edges));
        // Closer together than the sweep can move a point, yet drawn.
        let drawn = [(0.0, 0.0), (3.0 * EPS, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let edges = ring(&drawn);
        assert_eq!(starts(&welds(&edges, DEFAULT_PRECISION, &drawn).weld(edges.clone())), starts(&edges));
        let cut = ring(&[(0.0, 0.0), (step, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        assert_eq!(welds(&cut, DEFAULT_PRECISION, &[]).weld(cut.clone()).len(), 3);
        assert_eq!(welds(&cut, step, &[]).weld(cut.clone()).len(), 4);
        // Too high for the sweep to have moved it there.
        let upright = ring(&[(0.0, 0.0), (0.0, step), (10.0, 10.0), (10.0, 0.0)]);
        assert_eq!(welds(&upright, DEFAULT_PRECISION, &[]).weld(upright.clone()).len(), 4);
    }

    /// Welding never leaves a contour without area.
    #[test]
    fn a_contour_as_small_as_a_stub_stays() {
        let speck = ring(&[(0.0, 0.0), (2e-6, 0.0), (2e-6, 2e-6), (0.0, 2e-6)]);
        assert_eq!(starts(&welds(&speck, DEFAULT_PRECISION, &[]).weld(speck.clone())), starts(&speck));
    }

    /// A curve that leaves and comes back to one spot is a loop, not a stub.
    #[test]
    fn a_loop_from_a_spot_back_to_it_stays() {
        let (a, b) = (Point::new(0.0, 0.0), Point::new(2e-6, 0.0));
        let petal = Seg { c: kurbo::CubicBez::new(b, Point::new(10.0, 10.0), Point::new(-10.0, 10.0), a), line: false };
        let edges = vec![Seg::line(a, b), petal];
        let welded = welds(&edges, DEFAULT_PRECISION, &[]).weld(edges.clone());
        assert_eq!(welded.len(), 1, "{welded:?}");
        assert_eq!(welded[0].c.p0, welded[0].c.p3);
        // A contour of one curve that ends where it starts has area however small it is.
        let speck = CubicBez::new(a, Point::new(1e-6, 1e-6), Point::new(-1e-6, 1e-6), a);
        let mut path = BezPath::new();
        path.move_to(speck.p0);
        path.curve_to(speck.p1, speck.p2, speck.p3);
        path.close_path();
        let kept = welds(&edges, DEFAULT_PRECISION, &[]).weld_path(&path).unwrap();
        assert_eq!(kept.segments().next(), Some(kurbo::PathSeg::Cubic(speck)));
    }
}

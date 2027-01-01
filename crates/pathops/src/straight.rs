//! Putting the points a sweep finds on a straight input edge exactly on that edge.
//!
//! The sweep places a crossing within its tolerance, so the cut that an upright edge makes in a curve
//! can end beside the edge and lean. [`Straights`] finds the input edge that a straight piece of a
//! result lies on, and [`Held`] moves the ends of such pieces onto their edges, one place for each
//! point, so that every contour through the point gets the same coordinates.

use std::collections::HashMap;

use kurbo::{BezPath, Line, PathSeg, Point, Rect, Vec2};

use crate::boolean::to_seg;
use crate::planar::{RectIndex, segment_footprint};

/// The least cosine of the angle between a piece and the edge it lies on. A short piece can lean by
/// what the sweep moves its ends.
const ALONG: f64 = 0.9;

/// The sine of the angle between two edges up to which they count as nearly parallel.
const SHALLOW: f64 = 1e-3;

/// A point as a map key ([`key_of`]).
pub(crate) type Key = (u64, u64);

/// `p` as a map key, the same for a zero of either sign.
pub(crate) fn key_of(p: Point) -> Key {
    ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits())
}

/// The ends of a piece as a map key, the same in either direction.
fn ends_of(a: Point, b: Point) -> [Key; 2] {
    let (a, b) = (key_of(a), key_of(b));
    [a.min(b), a.max(b)]
}

/// A straight edge of an input.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Straight {
    a: Point,
    b: Point,
}

impl Straight {
    fn upright(&self) -> bool {
        self.a.x == self.b.x
    }

    fn level(&self) -> bool {
        self.a.y == self.b.y
    }

    fn dir(&self) -> Vec2 {
        (self.b - self.a).normalize()
    }

    /// Is `p` on the edge as exactly as coordinates can tell: at an end of it, or at the x of an
    /// upright edge or the y of a level one?
    fn holds(&self, p: Point) -> bool {
        p == self.a || p == self.b || self.upright() && p.x == self.a.x || self.level() && p.y == self.a.y
    }

    /// How far `p` is from the line through the edge.
    fn off(&self, p: Point) -> f64 {
        (p - self.a).cross(self.dir()).abs()
    }

    /// The y of the line at `x`, for an edge that is not upright.
    fn y_at(&self, x: f64) -> f64 {
        self.a.y + (self.b.y - self.a.y) * ((x - self.a.x) / (self.b.x - self.a.x))
    }

    /// The x of the line at `y`, for an edge that is not level.
    fn x_at(&self, y: f64) -> f64 {
        self.a.x + (self.b.x - self.a.x) * ((y - self.a.y) / (self.b.y - self.a.y))
    }

    /// Whether a point of the sweep at `p` can stand for one on the edge: within `limits`
    /// ([`stub_limits`](crate::weld::stub_limits)) of it, and not past its ends.
    fn reaches(&self, p: Point, limits: (f64, f64)) -> bool {
        let along = (p - self.a).dot(self.dir());
        let beside = self.off(p) <= limits.1 || !self.level() && (self.x_at(p.y) - p.x).abs() <= limits.0;
        beside && along >= -limits.0 && along <= self.a.distance(self.b) + limits.0
    }

    /// Whether a piece from `a` to `b` can lie on the edge ([`Self::reaches`]).
    fn carries(&self, a: Point, b: Point, limits: (f64, f64)) -> bool {
        self.dir().dot((b - a).normalize()).abs() >= ALONG && self.reaches(a, limits) && self.reaches(b, limits)
    }

    /// The point of the line nearest to `p`. One further from it than the sweep moves points was
    /// taken along a nearly level path, and goes back along that.
    fn onto(&self, p: Point, limits: (f64, f64)) -> Point {
        if self.off(p) > limits.1 && !self.level() {
            return Point::new(self.x_at(p.y), p.y);
        }
        let along = self.b - self.a;
        self.a + along * ((p - self.a).dot(along) / along.dot(along))
    }

    /// Where the lines through the two edges cross, unless they are parallel.
    fn crossing(&self, other: &Self) -> Option<Point> {
        let (d, e) = (self.b - self.a, other.b - other.a);
        (d.cross(e) != 0.0).then(|| self.a + d * ((other.a - self.a).cross(e) / d.cross(e)))
    }

    /// Does the edge run nearly along `dir`, so that its crossing with a line that way can be far from
    /// where the two are within a tolerance of each other?
    fn is_shallow(&self, dir: Vec2) -> bool {
        self.dir().cross(dir).abs() <= SHALLOW
    }
}

/// The straight edges of the inputs of an operation.
#[derive(Default)]
pub(crate) struct Straights {
    edges: Vec<Straight>,
    /// `edges` by their ends ([`ends_of`]), made on first use.
    whole: std::sync::OnceLock<HashMap<[Key; 2], Straight>>,
    /// `edges` by where they are, made on first use.
    index: std::sync::OnceLock<RectIndex<Straight>>,
}

impl std::fmt::Debug for Straights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Straights").field("edges", &self.edges.len()).finish()
    }
}

impl Straights {
    /// The straight edges of `outlines`.
    pub(crate) fn of<'a>(outlines: impl IntoIterator<Item = &'a BezPath>) -> Self {
        let segs = outlines.into_iter().flat_map(|p| p.segments()).map(to_seg).filter(|s| s.line);
        let edges = segs.map(|s| Straight { a: s.c.p0, b: s.c.p3 }).filter(|e| e.a != e.b && e.dir().is_finite()).collect();
        Self { edges, ..Self::default() }
    }

    /// The edge from `a` to `b`, in either direction.
    fn whole(&self, a: Point, b: Point) -> Option<Straight> {
        let whole = self.whole.get_or_init(|| self.edges.iter().map(|&e| (ends_of(e.a, e.b), e)).collect());
        whole.get(&ends_of(a, b)).copied()
    }

    /// The edge that the straight piece of a result from `a` to `b` lies on, when its ends are within
    /// `limits` of one: the nearest.
    fn along(&self, a: Point, b: Point, limits: (f64, f64)) -> Option<Straight> {
        if self.edges.is_empty() {
            return None;
        }
        let index = self.index.get_or_init(|| {
            let items = self.edges.iter().map(|&e| (Rect::from_points(e.a, e.b), e)).collect();
            RectIndex::with_footprint(items, |bounds, e: &Straight, cell| {
                if e.upright() || e.level() { vec![*bounds] } else { segment_footprint(bounds, &PathSeg::Line(Line::new(e.a, e.b)), cell) }
            })
        });
        let off = |e: &Straight| e.off(a) + e.off(b);
        index.at(a, limits.0).filter(|e| e.carries(a, b, limits)).min_by(|e, f| off(e).total_cmp(&off(f))).copied()
    }
}

/// Points of a result, each with the straight input edges it has to lie on.
#[derive(Default)]
pub(crate) struct Held {
    points: HashMap<Key, (Point, Vec<Straight>)>,
}

impl Held {
    /// Holds the ends of the straight `pieces`, each at the point `at` gives for it, on the edges of
    /// `straights` the pieces lie on.
    pub(crate) fn ends(pieces: impl Iterator<Item = [Point; 2]>, at: impl Fn(Point) -> Point, straights: &Straights, limits: (f64, f64)) -> Self {
        let mut held = Self::default();
        for [a, b] in pieces {
            let ends = [a, b].map(&at);
            // The sweep can have made a shorter one itself.
            if a.distance(b) <= 4.0 * limits.1 {
                continue;
            }
            // Most pieces are an edge no other path cuts.
            let edge = straights.whole(a, b).or_else(|| held.through(ends, limits)).or_else(|| straights.along(a, b, limits));
            let Some(edge) = edge else { continue };
            for p in ends {
                held.points.entry(key_of(p)).or_insert_with(|| (p, Vec::with_capacity(2))).1.push(edge);
            }
        }
        held
    }

    /// An edge held at one of `ends` already that runs on through both: the pieces of one edge that
    /// is cut many times find it from each other. It is looked for only as far away as the sweep
    /// places points, a quarter of the lower of `limits`: another edge can be nearer to a piece
    /// further off.
    fn through(&self, ends: [Point; 2], limits: (f64, f64)) -> Option<Straight> {
        let [a, b] = ends;
        let eps = limits.1 / 4.0;
        let held = ends.iter().filter_map(|&p| self.points.get(&key_of(p))).flat_map(|(_, edges)| edges);
        held.copied().find(|e| e.carries(a, b, (eps, eps)))
    }

    /// Where the points go that are not on their edges yet, by their [`key_of`].
    pub(crate) fn moved(&self, limits: (f64, f64)) -> HashMap<Key, Point> {
        self.points
            .iter()
            .filter_map(|(&key, (p, edges))| {
                let to = on_all(*p, edges, limits);
                (to != *p).then_some((key, to))
            })
            .collect()
    }

    /// Does `to` lie on every edge that holds `from`?
    pub(crate) fn allows(&self, from: Key, to: Point) -> bool {
        self.points.get(&from).is_none_or(|(_, edges)| edges.iter().all(|e| is_on_line(to, e.a, e.b)))
    }
}

/// Is `p` on the line through `a` and `b`: at the x of an upright line, at the y of a level one, and
/// else to the rounding of the coordinates?
pub(crate) fn is_on_line(p: Point, a: Point, b: Point) -> bool {
    let line = Straight { a, b };
    let reach = [a.x, a.y, b.x, b.y].iter().fold(0.0, |m: f64, v| m.max(v.abs()));
    a != b && (line.holds(p) || !line.upright() && !line.level() && line.off(p) <= 16.0 * f64::EPSILON * reach)
}

/// The place for `p` on `edges`: a corner of theirs beside it, or else the x of an upright edge, the y
/// of a level one, and the crossing with a slanted one.
fn on_all(p: Point, edges: &[Straight], limits: (f64, f64)) -> Point {
    let on = |q: Point| edges.iter().all(|e| e.holds(q));
    if on(p) {
        return p;
    }
    let nearest = |points: &mut dyn Iterator<Item = Point>| points.min_by(|q, r| q.distance(p).total_cmp(&r.distance(p)));
    // The crossing `q` of two edges, when it is as near to `p` as a point of the sweep for it can be.
    let near = |q: Point, shallow: bool| {
        let wide = if shallow { limits.1 } else { limits.0 };
        ((q.x - p.x).abs() <= wide && (q.y - p.y).abs() <= limits.1).then_some(q)
    };
    let corners = edges.iter().flat_map(|e| [e.a, e.b]);
    if let Some(corner) = nearest(&mut corners.filter(|&q| q.distance(p) <= limits.1 && on(q))) {
        return corner;
    }
    let closest = |values: &mut dyn Iterator<Item = f64>, to: f64| values.min_by(|v, w| (v - to).abs().total_cmp(&(w - to).abs()));
    let x = closest(&mut edges.iter().filter(|e| e.upright()).map(|e| e.a.x), p.x);
    let y = closest(&mut edges.iter().filter(|e| e.level()).map(|e| e.a.y), p.y);
    let slanted = || edges.iter().filter(|e| !e.upright() && !e.level());
    match (x, y) {
        (Some(x), Some(y)) => Point::new(x, y),
        (Some(x), None) => {
            let crossings = &mut slanted().filter_map(|e| near(Point::new(x, e.y_at(x)), e.is_shallow(Vec2::new(0.0, 1.0))));
            nearest(crossings).unwrap_or(Point::new(x, p.y))
        }
        (None, Some(y)) => {
            let crossings = &mut slanted().filter_map(|e| near(Point::new(e.x_at(y), y), e.is_shallow(Vec2::new(1.0, 0.0))));
            nearest(crossings).unwrap_or(Point::new(p.x, y))
        }
        (None, None) => {
            let Some(edge) = slanted().min_by(|e, f| e.off(p).total_cmp(&f.off(p))) else { return p };
            let crossings = &mut slanted().filter_map(|e| near(edge.crossing(e)?, e.is_shallow(edge.dir())));
            nearest(crossings).unwrap_or_else(|| edge.onto(p, limits))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: (f64, f64) = (6e-4, 4e-6);

    fn edge(a: (f64, f64), b: (f64, f64)) -> Straight {
        Straight { a: a.into(), b: b.into() }
    }

    fn straights(edges: &[Straight]) -> Straights {
        Straights { edges: edges.to_vec(), ..Straights::default() }
    }

    fn on(p: (f64, f64), edges: &[Straight]) -> (f64, f64) {
        let p = on_all(p.into(), edges, LIMITS);
        (p.x, p.y)
    }

    #[test]
    fn a_point_goes_onto_every_edge_it_is_on() {
        let (upright, level) = (edge((0.1, -5.0), (0.1, 5.0)), edge((-5.0, 0.7), (5.0, 0.7)));
        let (rising, falling) = (edge((-4.0, -4.0), (4.0, 4.0)), edge((-4.0, 4.0), (4.0, -4.0)));
        assert_eq!(on((0.100_001, 2.0), &[upright]), (0.1, 2.0));
        assert_eq!(on((2.0, 0.700_001), &[level]), (2.0, 0.7));
        assert_eq!(on((0.100_001, 0.700_001), &[upright, level]), (0.1, 0.7));
        let (x, y) = on((2.000_001, 2.0), &[rising]);
        assert!(x == y && (x - 2.000_000_5).abs() < 1e-14, "{x} {y}");
        let (x, y) = on((0.100_001, 0.1), &[upright, rising]);
        assert!(x == 0.1 && (y - 0.1).abs() < 1e-14, "{x} {y}");
        let (x, y) = on((0.7, 0.700_001), &[level, rising]);
        assert!(y == 0.7 && (x - 0.7).abs() < 1e-14, "{x} {y}");
        let (x, y) = on((1e-6, 2e-6), &[rising, falling]);
        assert!(x.abs() < 1e-15 && y.abs() < 1e-15, "{x} {y}");
        assert_eq!(on((1.0, 1.0), &[]), (1.0, 1.0));
    }

    #[test]
    fn a_corner_of_the_edges_is_kept() {
        let (upright, slanted) = (edge((0.1, 0.3), (0.1, 5.0)), edge((0.1, 0.3), (7.0, 1.9)));
        assert_eq!(on((0.1, 0.3), &[upright, slanted]), (0.1, 0.3));
        assert_eq!(on((0.100_001, 0.300_001), &[upright, slanted]), (0.1, 0.3));
    }

    /// A crossing far along nearly parallel edges is no place for a point.
    #[test]
    fn a_point_stays_where_edges_cross_far_away() {
        let upright = edge((1.0, -50.0), (1.0, 50.0));
        let nearly = edge((1.0, -50.0), (1.000_002, 50.0));
        assert_eq!(on((1.000_001, 0.0), &[upright, nearly]), (1.0, 0.0));
        let (level, flat) = (edge((-50.0, 1.0), (50.0, 1.0)), edge((-50.0, 1.0), (50.0, 1.000_002)));
        assert_eq!(on((0.0, 1.000_001), &[level, flat]), (0.0, 1.0));
        // Two slanted edges, their crossing far from the first point and beside the second.
        let slanted = [edge((0.0, 0.0), (9.0, 9.0)), edge((0.0, 0.0), (9.0, 9.000_001))];
        let (x, y) = on((5.0, 5.000_000_1), &slanted);
        assert!((x - 5.0).abs() < 1e-6 && (x - y).abs() < 1e-14, "{x} {y}");
        assert_eq!(on((1e-6, 1e-6), &slanted), (0.0, 0.0));
        // Edges that go on from each other nearly level, away from the point where they do.
        let run = [edge((0.0, 0.0), (1.0, 1e-4)), edge((1.0, 1e-4), (2.0, 2.1e-4))];
        let (x, _) = on((1.000_3, 1e-4), &run);
        assert!((x - 1.000_3).abs() < 1e-6, "{x}");
        let (x, y) = on((1.000_3, 1e-4), &[run[0], edge((1.0, 1e-4), (2.0, 1e-4))]);
        assert_eq!((x, y), (1.000_3, 1e-4));
    }

    #[test]
    fn a_point_is_on_a_line_only_to_the_rounding() {
        let on = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| is_on_line(p.into(), a.into(), b.into());
        assert!(on((0.1, 7.0), (0.1, 0.0), (0.1, 9.0)) && !on((0.1 + 1e-16, 7.0), (0.1, 0.0), (0.1, 9.0)));
        assert!(on((7.0, 0.1), (0.0, 0.1), (9.0, 0.1)) && !on((7.0, 0.100_000_1), (0.0, 0.1), (9.0, 0.1)));
        assert!(on((0.1 * 3.0, 0.7 * 3.0), (0.0, 0.0), (1.0, 7.0)) && !on((0.3, 2.100_001), (0.0, 0.0), (1.0, 7.0)));
        assert!(!on((1.0, 1.0), (1.0, 1.0), (1.0, 1.0)), "a line without length");
    }

    /// Edges that part by less than the sweep's tolerance keep their own ends.
    #[test]
    fn a_whole_edge_is_not_put_on_the_one_beside_it() {
        let (long, beside) = ([Point::ZERO, Point::new(0.0, 10.0)], [Point::ZERO, Point::new(3e-6, 5.0)]);
        let all = straights(&[long, beside].map(|[a, b]| Straight { a, b }));
        assert!(Held::ends([long, beside].into_iter(), |p| p, &all, LIMITS).moved(LIMITS).is_empty());
        // Nor is a piece of it.
        let piece = [Point::ZERO, Point::new(1.8e-6, 3.0)];
        let moved = Held::ends([long, piece].into_iter(), |p| p, &all, LIMITS).moved(LIMITS);
        assert!(moved.values().all(|p| (p.x - 1.8e-6).abs() < 1e-15), "{moved:?}");
    }

    /// A point that was welded sideways goes back along the level, not at a right angle.
    #[test]
    fn a_point_moved_far_goes_back_level() {
        let slanted = edge((0.0, 0.0), (4.0, 8.0));
        assert_eq!(on((2.000_3, 4.0), &[slanted]), (2.0, 4.0));
    }

    #[test]
    fn a_piece_finds_the_nearest_edge_along_it() {
        let all = straights(&[edge((1.0, 0.0), (1.0, 9.0)), edge((1.000_3, 0.0), (1.000_3, 9.0)), edge((0.0, 3.0), (9.0, 3.0))]);
        let found = |a: (f64, f64), b: (f64, f64)| all.along(a.into(), b.into(), LIMITS).map(|e| (e.a.x, e.a.y));
        assert_eq!(found((1.000_001, 2.0), (1.0, 5.0)), Some((1.0, 0.0)));
        assert_eq!(found((1.000_29, 5.0), (1.000_31, 2.0)), Some((1.000_3, 0.0)));
        let whole = all.whole((1.000_3, 9.0).into(), (1.000_3, 0.0).into());
        assert_eq!(whole.map(|e| e.a), Some(Point::new(1.000_3, 0.0)), "a whole edge backwards");
        assert_eq!(found((2.0, 3.000_001), (4.0, 3.0)), Some((0.0, 3.0)));
        assert_eq!(found((1.0, 2.0), (3.0, 5.0)), None, "across the edges");
        assert_eq!(found((1.0, 8.0), (1.0, 9.1)), None, "past the end");
        assert_eq!(found((1.01, 2.0), (1.01, 5.0)), None, "beside the edges");
        let held = |b: f64| Held::ends([[Point::new(1.0, 2.0), Point::new(1.0, b)]].into_iter(), |p| p, &all, LIMITS).points.len();
        assert_eq!((held(2.000_01), held(2.000_02)), (0, 2), "too short to tell");
        assert!(straights(&[]).along(Point::ZERO, Point::new(0.0, 9.0), LIMITS).is_none());
    }

    #[test]
    fn a_piece_reuses_a_held_edge_when_another_is_nearer() {
        let x = 1.0 + 7.5e-7;
        let all = straights(&[edge((1.0, 0.0), (1.0, 9.0)), edge((x, 0.0), (x, 9.0))]);
        let [start, join, end] = [(1.0, 1.0), (1.0 + 2e-7, 3.0), (1.0 + 9.5e-7, 6.0)].map(Point::from);
        assert_eq!(all.along(join, end, LIMITS).unwrap().a.x, x);
        let moved = Held::ends([[start, join], [join, end]].into_iter(), |p| p, &all, LIMITS).moved(LIMITS);
        assert_eq!(moved[&key_of(end)].x, 1.0);
    }

    #[test]
    fn pieces_of_one_edge_move_their_common_point_once() {
        let all = straights(&[edge((1.0, 0.0), (1.0, 9.0)), edge((0.0, 3.0), (9.0, 3.0))]);
        let [top, mid, end] = [(1.0, 0.0), (1.000_001, 3.000_001), (1.000_002, 6.0)].map(Point::from);
        let right = Point::new(7.0, 3.0);
        let moved = Held::ends([[top, mid], [mid, end], [mid, right]].into_iter(), |p| p, &all, LIMITS).moved(LIMITS);
        assert_eq!(moved.len(), 2);
        assert_eq!(moved[&key_of(mid)], Point::new(1.0, 3.0));
        assert_eq!(moved[&key_of(end)], Point::new(1.0, 6.0));
    }
}

//! What a bitmap's crop (R100) encloses, and the part of the bitmap it shows.

use kurbo::{CubicBez, Line, ParamCurve, ParamCurveExtrema, PathEl, PathSeg, Point, Rect, Shape, Vec2, common::solve_itp};

use crate::model::{Path, Pt, Segment, SubPath};

/// Lengths up to this share of the bitmap's size are rounding in pixel space, where a crop lies once
/// it is moved from its place in the object. One unit of the stored coordinates, which have 32 bits,
/// is a larger share of any bitmap.
const ROUNDING: f64 = 1e-10;

/// A point as a file stores it.
type At = (i32, i32);

/// A line, with its ends in order, and the line without an end that it lies on: the direction in
/// lowest terms, and the direction's cross product with any point there. Two lines lie on the same
/// one just when these are equal, and they sort by it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Run {
    along: (i64, i64),
    off: i128,
    from: At,
    to: At,
}

/// A line, or a curve with its two control points, that parts the inside of a crop from the outside.
struct Edge {
    from: At,
    to: At,
    bend: Option<[At; 2]>,
}

/// `path`, whose subpaths are closed and hold coordinates of `unit` points as they are read, without
/// what parts nothing by the even-odd rule: a place that an even number of its lines run over, or of
/// the same curve, has the inside or the outside on both sides. Two curves cancel only from end to
/// end, not where a part of one runs along the other. A path without subpaths, which shows nothing,
/// is what is left of subpaths that enclose an area and cancel each other. `None` when none of them
/// encloses an area by itself.
///
/// The coordinates are compared as the whole numbers of the file, so nothing is taken for rounding.
/// The work is that of sorting the segments, and the result has no more of them than `path`.
pub(crate) fn boundary(path: Path, unit: f64) -> Option<Path> {
    let (mut runs, mut curves) = (Vec::new(), Vec::new());
    let mut changed = false;
    for sub in &path.subpaths {
        changed |= split(sub, unit, &mut runs, &mut curves);
    }
    runs.sort_unstable();
    curves.sort_unstable();
    changed |= runs.windows(2).any(|pair| on_one_line(&pair[0], &pair[1]) && pair[1].from < pair[0].to);
    changed |= curves.windows(2).any(|pair| pair[0] == pair[1]);
    if !changed {
        return (!runs.is_empty() || !curves.is_empty()).then_some(path);
    }
    if cancel(&runs, &curves) {
        let encloses = |sub: &SubPath| {
            let (mut runs, mut curves) = (Vec::new(), Vec::new());
            split(sub, unit, &mut runs, &mut curves);
            runs.sort_unstable();
            curves.sort_unstable();
            !cancel(&runs, &curves)
        };
        return path.subpaths.iter().any(encloses).then(|| Path { subpaths: Vec::new() });
    }
    // Its points are in the lists by now, and a crop may have millions of them.
    drop(path);
    let mut edges = odd_lines(runs);
    edges.extend(odd_curves(&curves));
    Some(joined(&edges, unit))
}

/// Whether nothing is left of `runs` and `curves`, which are sorted.
fn cancel(runs: &[Run], curves: &[[At; 4]]) -> bool {
    let mut ends = Vec::new();
    runs.chunk_by(on_one_line).all(|line| turns(line, &mut ends).next().is_none()) && odd_curves(curves).next().is_none()
}

/// Adds the lines and the curves of `sub`, closed. A curve that lies on one line is the line between
/// its ends, since it runs over the rest there and back. Whether one did, or a line had no length.
fn split(sub: &SubPath, unit: f64, runs: &mut Vec<Run>, curves: &mut Vec<[At; 4]>) -> bool {
    let at = |p: Pt| ((p.x / unit).round() as i32, (p.y / unit).round() as i32);
    let start = at(sub.start);
    let mut from = start;
    let mut changed = false;
    for seg in &sub.segments {
        let to = match *seg {
            Segment::Line(to) => {
                let to = at(to);
                changed |= from == to;
                runs.extend(run(from, to));
                to
            }
            Segment::Cubic(a, b, to) => {
                let curve = [from, at(a), at(b), at(to)];
                if on_a_line(curve) {
                    changed = true;
                    runs.extend(run(from, curve[3]));
                } else {
                    let [p0, p1, p2, p3] = curve;
                    curves.push(curve.min([p3, p2, p1, p0]));
                }
                curve[3]
            }
        };
        from = to;
    }
    runs.extend(run(from, start));
    changed
}

/// The line between two points, `None` for one without a length.
fn run(a: At, b: At) -> Option<Run> {
    let (from, to) = (a.min(b), a.max(b));
    let (dx, dy) = apart(from, to);
    // The greatest common divisor.
    let (mut most, mut rest) = (dx.abs(), dy.abs());
    while rest != 0 {
        (most, rest) = (rest, most % rest);
    }
    if most == 0 {
        return None;
    }
    let along = (dx / most, dy / most);
    Some(Run { along, off: cross(along, (from.0.into(), from.1.into())), from, to })
}

fn apart(a: At, b: At) -> (i64, i64) {
    (i64::from(b.0) - i64::from(a.0), i64::from(b.1) - i64::from(a.1))
}

fn cross(a: (i64, i64), b: (i64, i64)) -> i128 {
    i128::from(a.0) * i128::from(b.1) - i128::from(a.1) * i128::from(b.0)
}

fn on_a_line([p0, p1, p2, p3]: [At; 4]) -> bool {
    let [a, b, c] = [p1, p2, p3].map(|p| apart(p0, p));
    cross(a, b) == 0 && cross(b, c) == 0 && cross(a, c) == 0
}

fn on_one_line(a: &Run, b: &Run) -> bool {
    (a.along, a.off) == (b.along, b.off)
}

/// The points along `line`, runs on one line, where the count of them there turns odd or even: those
/// where an odd number of them end. `ends` is room to sort in.
fn turns(line: &[Run], ends: &mut Vec<At>) -> impl Iterator<Item = At> {
    ends.clear();
    ends.extend(line.iter().flat_map(|run| [run.from, run.to]));
    ends.sort_unstable();
    ends.chunk_by(PartialEq::eq).filter(|same| same.len() % 2 == 1).map(|same| same[0])
}

/// The parts of `runs`, which are sorted, that an odd number of them cover.
fn odd_lines(runs: Vec<Run>) -> Vec<Edge> {
    let mut edges = Vec::new();
    let mut ends: Vec<At> = Vec::new();
    for line in runs.chunk_by(on_one_line) {
        let mut turns = turns(line, &mut ends);
        while let (Some(from), Some(to)) = (turns.next(), turns.next()) {
            edges.push(Edge { from, to, bend: None });
        }
    }
    edges
}

/// The curves that are in `curves`, which are sorted, an odd number of times.
fn odd_curves(curves: &[[At; 4]]) -> impl Iterator<Item = Edge> {
    let odd = curves.chunk_by(PartialEq::eq).filter(|same| same.len() % 2 == 1);
    odd.map(|same| {
        let [from, a, b, to] = same[0];
        Edge { from, to, bend: Some([a, b]) }
    })
}

/// The closed subpaths that `edges` make. An even number of ends lies at every point, as in the
/// closed subpaths they are left of, so a walk that leaves a point can go on until it is back there.
fn joined(edges: &[Edge], unit: f64) -> Path {
    let mut ends: Vec<(At, usize)> = edges.iter().enumerate().flat_map(|(i, e)| [(e.from, i), (e.to, i)]).collect();
    ends.sort_unstable();
    // How many of the ends at a point are looked at, kept at the first of them.
    let mut seen = vec![0; ends.len()];
    let mut used = vec![false; edges.len()];
    let mut next = |at: At| {
        let first = ends.partition_point(|end| end.0 < at);
        while let Some(&(_, i)) = ends.get(first + *seen.get(first)?).filter(|end| end.0 == at) {
            seen[first] += 1;
            if !std::mem::replace(&mut used[i], true) {
                return Some(&edges[i]);
            }
        }
        None
    };
    let pt = |(x, y): At| Pt { x: f64::from(x) * unit, y: f64::from(y) * unit };
    let mut subpaths = Vec::new();
    for start in edges.iter().map(|e| e.from) {
        let (mut at, mut segments) = (start, Vec::new());
        while let Some(edge) = next(at) {
            let back = at != edge.from;
            at = if back { edge.from } else { edge.to };
            segments.push(match edge.bend {
                None => Segment::Line(pt(at)),
                Some([a, b]) if back => Segment::Cubic(pt(b), pt(a), pt(at)),
                Some([a, b]) => Segment::Cubic(pt(a), pt(b), pt(at)),
            });
            if at == start {
                break;
            }
        }
        if !segments.is_empty() {
            // A closed subpath draws the line back to its start itself.
            segments.pop_if(|last| matches!(last, Segment::Line(_)));
            subpaths.push(SubPath { start: pt(start), segments, closed: true });
        }
    }
    Path { subpaths }
}

/// Gives `add` pieces of lines and curves whose reach, in every direction, is that of the part of a
/// `w` by `h` bitmap that `clip` shows: the outline where it runs inside the bitmap, and the
/// bitmap's corners inside the outline, by the even-odd rule. A part of the outline that only
/// touches the bitmap shows none of it. All of `clip` parts the inside from the outside, as in what
/// [`boundary`] gives.
///
/// The outline is cut where it turns back and where it crosses the bitmap's edges, so a segment has
/// at most 25 pieces.
pub(crate) fn each_shown(clip: &Path, w: f64, h: f64, mut add: impl FnMut(PathSeg)) {
    if !(w > 0.0 && h > 0.0) {
        return;
    }
    // Just inside the edges, so an outline along one of them does not run inside the bitmap.
    let bitmap = Rect::new(w * ROUNDING, h * ROUNDING, w * (1.0 - ROUNDING), h * (1.0 - ROUNDING));
    let corners = [(bitmap.x0, bitmap.y0), (bitmap.x1, bitmap.y0), (bitmap.x1, bitmap.y1), (bitmap.x0, bitmap.y1)].map(Point::from);
    let mut windings = [0; 4];
    for seg in clip.subpaths.iter().flat_map(outline).filter(PathSeg::is_finite) {
        // A segment on its own always has a winding of 0; as path elements it adds its share.
        let elements = [PathEl::MoveTo(seg.start()), seg.as_path_el()];
        for (winding, corner) in windings.iter_mut().zip(corners) {
            *winding += Shape::winding(&elements, corner);
        }
        each_inside(seg, bitmap, &mut add);
    }
    for (winding, corner) in windings.into_iter().zip(corners) {
        if winding % 2 != 0 {
            add(PathSeg::Line(Line::new(corner, corner)));
        }
    }
}

/// Gives `add` the pieces of `seg` inside `r`.
fn each_inside(seg: PathSeg, r: Rect, add: &mut impl FnMut(PathSeg)) {
    // Between two turns a curve crosses each edge at most once.
    for range in seg.extrema_ranges() {
        let (from, to) = (seg.eval(range.start), seg.eval(range.end));
        let mut cuts = [range.start, range.end, range.end, range.end, range.end, range.end];
        let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        for (cut, (axis, edge)) in cuts[1..].iter_mut().zip([(x, r.x0), (x, r.x1), (y, r.y0), (y, r.y1)]) {
            let along = |p: Point| axis.dot(p.to_vec2()) - edge;
            let (a, b) = (along(from), along(to));
            if (a < 0.0 && b > 0.0) || (a > 0.0 && b < 0.0) {
                // The solver wants a function that rises.
                let sign = b.signum();
                let distance = |t| sign * along(seg.eval(t));
                *cut = solve_itp(distance, range.start, range.end, 1e-14, 1, 0.2 / (range.end - range.start), sign * a, sign * b);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for piece in cuts.windows(2) {
            if piece[0] < piece[1] && r.contains(seg.eval(0.5 * (piece[0] + piece[1]))) {
                add(seg.subsegment(piece[0]..piece[1]));
            }
        }
    }
}

/// The segments of `sub` and the line that closes it.
fn outline(sub: &SubPath) -> impl Iterator<Item = PathSeg> {
    let start = point(sub.start);
    let mut from = start;
    let drawn = sub.segments.iter().map(move |seg| {
        let seg = match *seg {
            Segment::Line(to) => PathSeg::Line(Line::new(from, point(to))),
            Segment::Cubic(a, b, to) => PathSeg::Cubic(CubicBez::new(from, point(a), point(b), point(to))),
        };
        from = seg.end();
        seg
    });
    let end = match sub.segments.last() {
        Some(Segment::Line(to) | Segment::Cubic(_, _, to)) => point(*to),
        None => start,
    };
    drawn.chain((end != start).then(|| PathSeg::Line(Line::new(end, start))))
}

fn point(p: Pt) -> Point {
    Point::new(p.x, p.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt((x, y): (f64, f64)) -> Pt {
        Pt { x, y }
    }

    fn polygon(points: &[(f64, f64)]) -> SubPath {
        let segments = points[1..].iter().map(|&p| Segment::Line(pt(p))).collect();
        SubPath { start: pt(points[0]), segments, closed: true }
    }

    fn curve([start, a, b, to]: [(f64, f64); 4]) -> SubPath {
        SubPath { start: pt(start), segments: vec![Segment::Cubic(pt(a), pt(b), pt(to))], closed: true }
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> SubPath {
        polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    /// The box around what a crop to `subpaths` shows of a bitmap `size` pixels wide and high.
    fn shown(subpaths: Vec<SubPath>, size: f64) -> Option<Rect> {
        let mut out: Option<Rect> = None;
        each_shown(&Path { subpaths }, size, size, |seg| {
            let b = ParamCurveExtrema::bounding_box(&seg);
            out = Some(out.map_or(b, |o| o.union(b)));
        });
        out
    }

    fn assert_shows(subpaths: Vec<SubPath>, size: f64, [x0, y0, x1, y1]: [f64; 4]) {
        let b = shown(subpaths, size).expect("a part that shows");
        let off = [b.x0 - x0, b.y0 - y0, b.x1 - x1, b.y1 - y1];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "{b:?}");
    }

    #[test]
    fn a_part_that_only_touches_the_bitmap_does_not_show() {
        let inside = || rect(2.0, 1.0, 3.0, 2.0);
        // At a corner, along an edge, and at a point of a curve.
        let corner = polygon(&[(-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]);
        let bulge = curve([(0.0, -3.0), (1.0, 1.0), (2.0, 1.0), (3.0, -3.0)]);
        for touching in [corner, rect(-1.0, 1.0, 0.0, 2.0), bulge] {
            assert_eq!(shown(vec![touching.clone()], 3.0), None);
            assert_shows(vec![touching, inside()], 3.0, [2.0, 1.0, 3.0, 2.0]);
        }
        // One unit of the stored coordinates shows on a bitmap as wide as they reach.
        assert!(shown(vec![rect(-1.0, 1.0, 3.0 / f64::from(u32::MAX), 2.0)], 3.0).is_some());
        // What lies past the right edge does not show.
        assert_shows(vec![rect(-1.0, 1.0, 0.0, 2.0), rect(2.0, 1.0, 4.0, 2.0)], 3.0, [2.0, 1.0, 3.0, 2.0]);
    }

    #[test]
    fn a_curve_shows_however_short_its_part_inside_the_bitmap_is() {
        // Above y = 0 only around t = 1/32.
        let short = curve([(1.0, -1.0 / 8.0), (4.0 / 3.0, 31.0 / 8.0), (5.0 / 3.0, -449.0 / 8.0), (2.0, -1441.0 / 8.0)]);
        let b = shown(vec![short], 3.0).expect("a part that shows");
        assert!(b.x0 > 1.0 && b.x1 < 1.1 && b.y0.abs() < 1e-6 && (b.y1 - 1.0 / 16.0).abs() < 1e-6, "{b:?}");
        // Right of x = 0 only around t = 1/3.
        let wide = curve([(-1110.111111, 5.0), (1112.111111, 35.0), (1.0, 65.0), (-4443.444444, 95.0)]);
        let b = shown(vec![wide], 100.0).expect("a part that shows");
        assert!(b.x0.abs() < 1e-6 && (b.x1 - 1.0).abs() < 0.01, "{b:?}");
        assert!((b.y0 - 34.1).abs() < 0.1 && (b.y1 - 35.9).abs() < 0.1, "{b:?}");
    }

    #[test]
    fn the_corners_of_the_bitmap_show_inside_the_outline() {
        assert_shows(vec![rect(-1.0, -1.0, 4.0, 4.0)], 3.0, [0.0, 0.0, 3.0, 3.0]);
        assert_shows(vec![polygon(&[(-1.0, -1.0), (3.0, -1.0), (-1.0, 3.0)])], 3.0, [0.0, 0.0, 2.0, 2.0]);
        // However far the outline reaches past the bitmap.
        assert_shows(vec![rect(-1e10, 2.0, 10.0, 7.0)], 100.0, [0.0, 2.0, 10.0, 7.0]);
        // A hole over the left half hides the corners there.
        assert_shows(vec![rect(-1.0, -1.0, 4.0, 4.0), rect(-0.5, -0.5, 1.0, 3.5)], 3.0, [1.0, 0.0, 3.0, 3.0]);
    }

    /// The points of `path`, in tenths, that its subpaths start at and run to.
    fn corners(path: &Path) -> Vec<Vec<(i32, i32)>> {
        let tenths = |p: Point| ((p.x * 10.0).round() as i32, (p.y * 10.0).round() as i32);
        path.subpaths.iter().map(|sub| outline(sub).map(|seg| tenths(seg.start())).collect()).collect()
    }

    #[test]
    fn parts_that_cancel_by_the_even_odd_rule_do_not_show() {
        let boundary = |subpaths| boundary(Path { subpaths }, 0.1);
        let square = || rect(1.0, 1.0, 2.0, 2.0);
        // The same square from another corner, the other way round, with a point on one side.
        let again = || polygon(&[(2.0, 2.0), (2.0, 1.0), (1.4, 1.0), (1.0, 1.0), (1.0, 2.0)]);
        let bow = || curve([(1.0, 1.0), (1.0, 2.0), (2.0, 2.0), (2.0, 1.0)]);
        let bow_back = curve([(2.0, 1.0), (2.0, 2.0), (1.0, 2.0), (1.0, 1.0)]);
        let beside = || rect(2.2, 0.5, 2.8, 2.5);
        for pair in [[square(), square()], [square(), again()], [bow(), bow()], [bow(), bow_back]] {
            assert_eq!(boundary(pair.to_vec()), Some(Path { subpaths: vec![] }));
            let left = boundary([pair.to_vec(), vec![beside()]].concat()).expect("a square that shows");
            assert_shows(left.subpaths, 3.0, [2.2, 0.5, 2.8, 2.5]);
        }
        // Two lines out and back enclose nothing, together or by themselves.
        let line = || polygon(&[(1.0, 1.0), (2.0, 1.0)]);
        assert_eq!(boundary(vec![line(), line()]), None);
        // What nothing cancels stays as it is drawn.
        for kept in [vec![square()], vec![square(), beside()], vec![again()], vec![bow()]] {
            assert_eq!(boundary(kept.clone()), Some(Path { subpaths: kept }));
        }
        assert_eq!(boundary(vec![square(), square(), square()]).map(|path| corners(&path).concat().len()), Some(4));
        // The left part of a wide box is hidden, and the sides that the two share are cut there.
        let left = boundary(vec![rect(0.0, 1.0, 3.0, 2.0), rect(0.0, 1.0, 2.0, 2.0)]).expect("a part that shows");
        let mut points = corners(&left).concat();
        points.sort_unstable();
        assert_eq!(points, [(20, 10), (20, 20), (30, 10), (30, 20)]);
        assert_shows(left.subpaths, 3.0, [2.0, 1.0, 3.0, 2.0]);
        // Two boxes that touch at a corner lose none of their sides beside a third that cancels. Two
        // of the eight go on past the corner as one line each.
        let touching = vec![rect(0.5, 0.5, 1.0, 1.0), square(), beside(), beside()];
        let left = boundary(touching).expect("two squares that show");
        assert_eq!(corners(&left).concat().len(), 6);
        assert_shows(left.subpaths, 3.0, [0.5, 0.5, 2.0, 2.0]);
    }

    #[test]
    fn a_thin_triangle_shows_however_near_its_sides_are() {
        // Twice its area is 4 square units of the coordinates, whose lengths are past 1e8.
        let unit = 3e-8;
        let thin = [(0.0, 0.0), (100_000_000.0, 99_999_998.0), (99_999_998.0, 99_999_996.0)].map(|(x, y)| (x * unit, y * unit));
        let path = Path { subpaths: vec![polygon(&thin)] };
        let kept = boundary(path.clone(), unit);
        assert_eq!(kept, Some(path.clone()));
        assert_shows(path.subpaths, 3.0, [0.0, 0.0, 3.0, 3.0]);
        // At the ends of what a file can store.
        let (low, high) = (f64::from(i32::MIN), f64::from(i32::MAX));
        assert!(boundary(Path { subpaths: vec![polygon(&[(low, low), (high, high), (high - 1.0, high - 2.0)])] }, 1.0).is_some());
        assert_eq!(boundary(Path { subpaths: vec![polygon(&[(low, low), (high, high), (0.0, 0.0)])] }, 1.0), None);
    }

    /// Many outlines through one point are joined in one pass over them.
    #[test]
    fn a_star_of_many_outlines_keeps_them_all() {
        let leaf = |i: i32| polygon(&[(0.0, 0.0), (1000.0, f64::from(2 * i)), (1000.0, f64::from(2 * i + 1))]);
        let mut subpaths: Vec<SubPath> = (0..50_000).map(leaf).collect();
        subpaths.extend([leaf(-9), leaf(-9)]);
        let left = boundary(Path { subpaths }, 1.0).expect("leaves that show");
        assert_eq!(corners(&left).concat().len(), 150_000);
    }

    #[test]
    fn an_outline_that_runs_back_along_itself_encloses_nothing() {
        let encloses = |sub: SubPath| boundary(Path { subpaths: vec![sub] }, 0.1).is_some();
        let there_and_back = SubPath {
            start: pt((0.0, 0.0)),
            segments: vec![
                Segment::Cubic(pt((0.0, 5.0)), pt((5.0, 5.0)), pt((9.0, 0.0))),
                Segment::Cubic(pt((5.0, 5.0)), pt((0.0, 5.0)), pt((0.0, 0.0))),
            ],
            closed: true,
        };
        let nothing = [
            polygon(&[(1.0, 1.0), (2.0, 2.0), (3.0, 3.0)]),
            polygon(&[(2.0, 2.0), (3.0, 3.0), (1.0, 1.0)]),
            polygon(&[(0.1, 0.3), (0.2, 0.6), (0.7, 2.1), (0.4, 1.2)]),
            polygon(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (5.0, 0.0)]),
            curve([(1.0, 1.0), (4.0, 4.0), (0.0, 0.0), (3.0, 3.0)]),
            there_and_back,
        ];
        for sub in nothing {
            assert!(!encloses(sub.clone()), "{sub:?}");
        }
        // Both halves of a bow tie enclose an area, though their signed areas cancel.
        let bow_tie = polygon(&[(0.0, 0.0), (2.0, 2.0), (2.0, 0.0), (0.0, 2.0)]);
        // A sliver of half a square unit of the coordinates.
        let sliver = polygon(&[(0.0, 0.0), (100_000.0, 99_999.0), (99_999.0, 99_998.0)]);
        for sub in [bow_tie, sliver, curve([(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)])] {
            assert!(encloses(sub.clone()), "{sub:?}");
        }
    }

    #[test]
    fn a_line_out_and_back_does_not_widen_what_shows() {
        // From the middle of a side, and from the start.
        let side = polygon(&[(1.0, 1.0), (2.0, 1.0), (2.0, 1.5), (2.8, 1.5), (2.0, 1.5), (2.0, 2.0), (1.0, 2.0)]);
        let start = polygon(&[(0.2, 0.2), (1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0), (1.0, 1.0)]);
        for sub in [side, start] {
            let left = boundary(Path { subpaths: vec![sub] }, 0.1).expect("a square");
            assert_shows(left.subpaths, 3.0, [1.0, 1.0, 2.0, 2.0]);
        }
    }
}

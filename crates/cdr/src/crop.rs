//! What a bitmap's crop (R100) encloses, and the part of the bitmap it shows.

use std::collections::VecDeque;

use kurbo::{CubicBez, Line, ParamCurve, ParamCurveExtrema, PathEl, PathSeg, Point, Rect, Shape, Vec2, common::solve_itp};

use crate::model::{Path, Pt, Segment, SubPath};

/// Lengths up to this share of the bitmap's size are rounding in pixel space, where a crop lies once
/// it is moved from its place in the object. One unit of the stored coordinates, which have 32 bits,
/// is a larger share of any bitmap.
const ROUNDING: f64 = 1e-10;

/// Whether a part of `path`, whose subpaths are closed and hold the coordinates as they are read,
/// encloses an area.
pub(crate) fn encloses(path: &Path) -> bool {
    path.subpaths.iter().any(|sub| !outline(sub, 0.0).is_empty())
}

/// Gives `add` pieces of lines and curves whose reach, in every direction, is that of the part of a
/// `w` by `h` bitmap that `clip` shows: the outline where it runs inside the bitmap, and the
/// bitmap's corners inside the outline, by the even-odd rule. A part of the outline that only
/// touches the bitmap, or that encloses nothing, shows none of it.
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
    for seg in clip.subpaths.iter().flat_map(|sub| outline(sub, w.min(h) * ROUNDING)).filter(PathSeg::is_finite) {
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

/// The segments of `sub`, closed, without those that run back along the one before and so enclose
/// nothing with it. Empty when nothing else is there. Lengths up to `near`, and those an f64 loses in
/// its coordinates, are rounding.
fn outline(sub: &SubPath, near: f64) -> VecDeque<PathSeg> {
    let near = near + rounding(sub);
    let start = point(sub.start);
    let mut out = VecDeque::with_capacity(sub.segments.len() + 1);
    for seg in sub.segments.iter().copied().chain([Segment::Line(sub.start)]) {
        let from = out.back().map_or(start, PathSeg::end);
        let seg = match seg {
            Segment::Line(to) => PathSeg::Line(Line::new(from, point(to))),
            Segment::Cubic(a, b, to) => bent(CubicBez::new(from, point(a), point(b), point(to)), near),
        };
        join(&mut out, seg, near);
    }
    // The start itself may lie on a line that runs back.
    while out.len() > 1
        && let (Some(&last), Some(&first)) = (out.back(), out.front())
        && let Some(left) = retraced(last, first, near)
    {
        out.pop_back();
        out.pop_front();
        join(&mut out, left, near);
    }
    out
}

/// Adds `seg` to the end of `out`, less what runs back along the segments there.
fn join(out: &mut VecDeque<PathSeg>, mut seg: PathSeg, near: f64) {
    loop {
        if let PathSeg::Line(line) = seg
            && (line.p1 - line.p0).hypot() <= near
        {
            return;
        }
        let Some(left) = out.back().and_then(|&last| retraced(last, seg, near)) else { break };
        out.pop_back();
        seg = left;
    }
    out.push_back(seg);
}

/// The line that is left of `last` and `next` when `next` runs back along `last`.
fn retraced(last: PathSeg, next: PathSeg, near: f64) -> Option<PathSeg> {
    let back = match (last, next) {
        (PathSeg::Line(a), PathSeg::Line(b)) => {
            let (u, v) = (a.p1 - a.p0, b.p1 - b.p0);
            u.dot(v) < 0.0 && u.cross(v).abs() <= near * u.hypot().max(v.hypot())
        }
        (PathSeg::Cubic(a), PathSeg::Cubic(b)) => {
            [(a.p0, b.p3), (a.p1, b.p2), (a.p2, b.p1), (a.p3, b.p0)].iter().all(|(p, q)| p.distance(*q) <= near)
        }
        _ => false,
    };
    back.then(|| PathSeg::Line(Line::new(last.start(), next.end())))
}

/// `c`, or the line between its ends when all of it lies on one line.
fn bent(c: CubicBez, near: f64) -> PathSeg {
    let [a, b, to] = [c.p1, c.p2, c.p3].map(|p| p - c.p0);
    let most = [a, b, to].into_iter().fold(a, |most, v| if v.hypot2() > most.hypot2() { v } else { most });
    let flat = [a, b, to].iter().all(|v| most.cross(*v).abs() <= near * most.hypot());
    if flat { PathSeg::Line(Line::new(c.p0, c.p3)) } else { PathSeg::Cubic(c) }
}

/// The length that an f64 loses in the coordinates of `sub`.
fn rounding(sub: &SubPath) -> f64 {
    let start = point(sub.start);
    let mut around = Rect::from_points(start, start);
    for seg in &sub.segments {
        match *seg {
            Segment::Line(to) => around = around.union_pt(point(to)),
            Segment::Cubic(a, b, to) => around = around.union_pt(point(a)).union_pt(point(b)).union_pt(point(to)),
        }
    }
    let far = [around.x0, around.y0, around.x1, around.y1].iter().fold(0f64, |far, v| far.max(v.abs()));
    8.0 * f64::EPSILON * far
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

    #[test]
    fn an_outline_that_runs_back_along_itself_encloses_nothing() {
        let encloses = |sub: SubPath| encloses(&Path { subpaths: vec![sub] });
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
            assert_shows(vec![sub], 3.0, [1.0, 1.0, 2.0, 2.0]);
        }
    }
}

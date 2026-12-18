//! How many times the straight segments given to a sweep cross one another, counted before the sweep
//! ([`Limits::crossings`](crate::Limits::crossings)).
//!
//! The sweep's work limit stops paths whose edges cross millions of times, but only once it has done
//! that work and holds the crossings it has found: a star of 2,001 points whose edges cross about two
//! million times took 5 to 8 seconds and about a gigabyte to be refused that way. Testing the pairs of
//! segments whose bounds overlap takes tens of milliseconds for it. Two lines cross where each one's
//! ends lie strictly on the two sides of the other; lines that touch, end on one another or lie along
//! one line do not count. A pair in which either segment is a curve is not counted, and is left to the
//! work limit.

use kurbo::{BezPath, Line, PathSeg, Point, Rect};

/// Do the straight segments of `paths` cross one another at most `limit` times? The count stops as
/// soon as it passes `limit`.
pub(crate) fn line_crossings_within<'a>(paths: impl IntoIterator<Item = &'a BezPath>, limit: u64) -> bool {
    let lines: Vec<Line> = paths
        .into_iter()
        .flat_map(|p| p.segments())
        .filter_map(|s| match s {
            PathSeg::Line(l) => Some(l),
            PathSeg::Quad(_) | PathSeg::Cubic(_) => None,
        })
        .collect();
    let boxes: Vec<Rect> = lines.iter().map(|l| Rect::from_points(l.p0, l.p1)).collect();
    let mut crossings = 0u64;
    each_overlap(&boxes, |i, j| {
        if let (Some(a), Some(b)) = (lines.get(i), lines.get(j))
            && cross(a, b)
        {
            crossings = crossings.saturating_add(1);
        }
        crossings <= limit
    })
}

/// The sign of `v` as -1, 0 or 1; 0 for a value that is not a number.
fn sign(v: f64) -> i8 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// Which side of the line through `a` and `b` the point `p` lies on: 0 on it (or not known, where the
/// arithmetic overflows).
fn side(a: Point, b: Point, p: Point) -> i8 {
    sign((b - a).cross(p - a))
}

/// Do `a` and `b` cross at a point inside both, each one's ends strictly on the two sides of the other?
fn cross(a: &Line, b: &Line) -> bool {
    side(a.p0, a.p1, b.p0) * side(a.p0, a.p1, b.p1) < 0 && side(b.p0, b.p1, a.p0) * side(b.p0, b.p1, a.p1) < 0
}

/// The bottom of box `i`, or 0 for an index past the end.
fn bottom(boxes: &[Rect], i: usize) -> f64 {
    boxes.get(i).map_or(0.0, |b| b.y0)
}

/// Sets leaf `rank` of the tree of highest tops to `value`, and the nodes above it.
fn set_top(top: &mut [f64], leaves: usize, rank: usize, value: f64) {
    let mut node = leaves + rank;
    if let Some(t) = top.get_mut(node) {
        *t = value;
    }
    while node > 1 {
        node /= 2;
        let high = top.get(2 * node).copied().unwrap_or(f64::NEG_INFINITY).max(top.get(2 * node + 1).copied().unwrap_or(f64::NEG_INFINITY));
        if let Some(t) = top.get_mut(node) {
            *t = high;
        }
    }
}

/// Calls `found(i, j)` once for each pair of `boxes` that overlap (touching counts) until it returns
/// `false`, and then returns `false`; `true` when every pair was given. A sweep in x keeps the open
/// boxes in a tree over the order of their bottoms that holds the highest top in each range, so a box
/// finds the `k` open boxes it overlaps in O((1 + k) log n).
fn each_overlap(boxes: &[Rect], mut found: impl FnMut(usize, usize) -> bool) -> bool {
    // `f64::total_cmp` puts -0.0 before +0.0 although they are one position; adding 0.0 maps -0.0 to +0.0.
    let boxes: Vec<Rect> = boxes.iter().map(|b| Rect::new(b.x0 + 0.0, b.y0 + 0.0, b.x1 + 0.0, b.y1 + 0.0)).collect();
    let mut by_bottom: Vec<usize> = (0..boxes.len()).collect();
    by_bottom.sort_by(|&a, &b| bottom(&boxes, a).total_cmp(&bottom(&boxes, b)));
    let bottoms: Vec<f64> = by_bottom.iter().map(|&i| bottom(&boxes, i)).collect();
    let mut rank = vec![0usize; boxes.len()];
    for (r, &i) in by_bottom.iter().enumerate() {
        if let Some(slot) = rank.get_mut(i) {
            *slot = r;
        }
    }
    let leaves = boxes.len().next_power_of_two().max(1);
    // The highest top of the open boxes in each node's range of ranks (negative infinity: none open).
    let mut top = vec![f64::NEG_INFINITY; 2 * leaves];
    // (x, is end, box); starts sort before ends at the same x, since touching boxes overlap.
    let mut events: Vec<(f64, bool, usize)> = boxes.iter().enumerate().flat_map(|(i, b)| [(b.x0, false, i), (b.x1, true, i)]).collect();
    events.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    for (_, end, i) in events {
        let (Some(b), Some(&r)) = (boxes.get(i), rank.get(i)) else { continue };
        if end {
            set_top(&mut top, leaves, r, f64::NEG_INFINITY);
            continue;
        }
        // The open boxes whose bottom is not above this one's top (a prefix of the ranks) and whose
        // top is not below its bottom.
        let upto = bottoms.partition_point(|y| y.total_cmp(&b.y1).is_le());
        stack.clear();
        stack.push((1, 0, leaves));
        while let Some((node, lo, hi)) = stack.pop() {
            if lo >= upto || top.get(node).is_none_or(|t| t.total_cmp(&b.y0).is_lt()) {
                continue;
            }
            if hi - lo == 1 {
                if let Some(&other) = by_bottom.get(lo)
                    && !found(i, other)
                {
                    return false;
                }
                continue;
            }
            let mid = (lo + hi) / 2;
            stack.push((2 * node + 1, mid, hi));
            stack.push((2 * node, lo, mid));
        }
        set_top(&mut top, leaves, r, b.y1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> Line {
        Line::new((x0, y0), (x1, y1))
    }

    /// Lines cross only where each passes from one side of the other to the other.
    #[test]
    fn lines_cross_only_through_one_another() {
        assert!(cross(&line(0.0, 0.0, 2.0, 2.0), &line(0.0, 2.0, 2.0, 0.0)));
        // Ending on the other, sharing an end, lying along one line, apart, parallel.
        assert!(!cross(&line(0.0, 0.0, 2.0, 0.0), &line(1.0, 0.0, 1.0, 1.0)));
        assert!(!cross(&line(0.0, 0.0, 1.0, 1.0), &line(1.0, 1.0, 2.0, 0.0)));
        assert!(!cross(&line(0.0, 0.0, 2.0, 0.0), &line(1.0, 0.0, 3.0, 0.0)));
        assert!(!cross(&line(0.0, 0.0, 1.0, 0.0), &line(2.0, 1.0, 3.0, -1.0)));
        assert!(!cross(&line(0.0, 0.0, 2.0, 0.0), &line(0.0, 1.0, 2.0, 1.0)));
        // Where a side is the difference of two products that both overflow, it is not known, and the
        // pair is not counted: a count can be short, never long.
        assert!(!cross(&line(-1e300, -1e300, 1e300, 1e300), &line(1e300, 0.0, -1e300, 0.0)));
    }

    /// Every pair of overlapping boxes is given once, and none that do not overlap.
    #[test]
    fn each_pair_of_overlapping_boxes_is_given_once() {
        let boxes: Vec<Rect> = (0..40).map(f64::from).map(|i| Rect::new(i * 0.7, (i * 1.3) % 5.0, i * 0.7 + 2.0, (i * 1.3) % 5.0 + 1.5)).collect();
        let mut pairs = Vec::new();
        assert!(each_overlap(&boxes, |i, j| {
            pairs.push((i.min(j), i.max(j)));
            true
        }));
        let mut want = Vec::new();
        for (i, a) in boxes.iter().enumerate() {
            for (j, b) in boxes.iter().enumerate().skip(i + 1) {
                if a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1 {
                    want.push((i, j));
                }
            }
        }
        pairs.sort_unstable();
        assert_eq!(pairs, want);
        // Told to stop, it stops.
        let mut given = 0;
        assert!(!each_overlap(&boxes, |_, _| {
            given += 1;
            given < 3
        }));
        assert_eq!(given, 3);
    }

    /// A grid of `n` bars across and `n` down crosses `4 n²` times: each bar's two long edges cross the
    /// other's two long edges.
    #[test]
    fn a_grid_of_bars_crosses_four_times_for_each_pair() {
        let bar = |x0: f64, y0: f64, x1: f64, y1: f64| kurbo::Shape::to_path(&Rect::new(x0, y0, x1, y1), 0.1);
        let n: u32 = 6;
        let mut paths: Vec<BezPath> = (0..n).map(|i| bar(-1.0, f64::from(i) * 3.0, 20.0, f64::from(i) * 3.0 + 1.0)).collect();
        paths.extend((0..n).map(|i| bar(f64::from(i) * 3.0, -1.0, f64::from(i) * 3.0 + 1.0, 20.0)));
        let crossings = 4 * u64::from(n) * u64::from(n);
        assert!(line_crossings_within(&paths, crossings));
        assert!(!line_crossings_within(&paths, crossings - 1));
    }

    /// A star of 2,001 points, each joined to the point 1,000 round from it, crosses about two million
    /// times: more often than the default limit.
    #[test]
    fn a_star_of_2001_points_crosses_more_often_than_the_default_limit() {
        let n = 2001_u32;
        let mut star = BezPath::new();
        for i in 0..n {
            let a = std::f64::consts::TAU * f64::from((1000 * i) % n) / f64::from(n);
            let p = (5.0 + 5.0 * a.cos(), 5.0 + 5.0 * a.sin());
            if i == 0 {
                star.move_to(p);
            } else {
                star.line_to(p);
            }
        }
        star.close_path();
        assert!(!line_crossings_within([&star], crate::MAX_CROSSINGS));
    }
}

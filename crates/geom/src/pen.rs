//! Pen-stroke geometry for natural gestures: bounded sampling, iterative Ramer–Douglas–Peucker
//! simplification, retrace/loop/caret/shape classification and intersection primitives.
//!
//! Coordinates are page points (`[x, y]`, `f32`, y pointing down), as a text layout or drawing
//! surface supplies them. Nothing here knows about a document, selection, layout or editing: the
//! caller maps its own text and editing model onto these primitives. Moved from WordCraft's Action
//! Pen (`crates/engine/src/cmd/draw/action_pen.rs`, storytold/wordcraft#5984 and #5990) so other
//! Craft apps share the same stroke geometry.

/// Most points a gesture is classified from (a longer stroke is sampled evenly).
pub const MAX_GESTURE_POINTS: usize = 2_048;
/// Largest stroke coordinate kept, points.
const MAX_COORD: f32 = 1.0e5;
/// Smallest stroke (its longer side, points) that can be a gesture at all: a tap or tick stays ink.
pub const MIN_GESTURE: f32 = 8.0;
/// Smallest loop's longer side, points.
const MIN_LOOP: f32 = 16.0;
/// Longest a stroke may be compared with the chord between its ends before it is not a line.
const LINE_RATIO: f32 = 1.12;
/// How far apart (points, as a share of the stroke's size, within fixed bounds) the way out and
/// the way back may be and still be the same ground: a cross-out drawn back over itself overlaps
/// itself within a few points, where a loop's two legs are a line of text apart at least.
const RETRACE_RATIO: f32 = 0.05;
const RETRACE_MIN: f32 = 2.0;
const RETRACE_MAX: f32 = 8.0;
/// Most points sampled from each leg of a stroke when checking whether it retraces itself.
const RETRACE_SAMPLES: usize = 48;

/// An axis-aligned box on the page: left, top, width and height in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge, points.
    pub x: f32,
    /// Top edge, points.
    pub y: f32,
    /// Width, points.
    pub w: f32,
    /// Height, points.
    pub h: f32,
}

impl Rect {
    /// A box from its left, top, width and height.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    /// Its right edge, points.
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    /// Its bottom edge, points.
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
}

/// Indices of at most [`MAX_GESTURE_POINTS`] × 8 points of a stroke of `len` points: its leading
/// ones and its final one, so the work limit never cuts off a stroke's release endpoint.
fn bounded_indices(len: usize) -> impl Iterator<Item = usize> {
    let limit = MAX_GESTURE_POINTS.saturating_mul(8);
    let last = len.saturating_sub(1);
    let over = len > limit;
    // The leading points keep the stroke's start as it was read before; the last one is the
    // release endpoint, which the prefix limit would otherwise drop.
    let head = if over { limit - 1 } else { len };
    (0..head).chain(over.then_some(last))
}

/// Page points a gesture is recognised from: non-finite entries dropped, coordinates clamped to
/// the page, runs of identical points and tiny steps dropped, and the count capped at
/// [`MAX_GESTURE_POINTS`] by even sampling.
pub fn clean(points: &[[f32; 2]], w: f32, h: f32) -> Vec<[f32; 2]> {
    let (pw, ph) = (w.clamp(1.0, MAX_COORD), h.clamp(1.0, MAX_COORD));
    let mut v: Vec<[f32; 2]> = Vec::new();
    for i in bounded_indices(points.len()) {
        let Some(&[x, y]) = points.get(i) else { break };
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let q = [x.clamp(0.0, pw), y.clamp(0.0, ph)];
        let close = v.last().is_some_and(|l| (l[0] - q[0]).abs() < 0.05 && (l[1] - q[1]).abs() < 0.05);
        if !close {
            v.push(q);
        }
    }
    if v.len() > MAX_GESTURE_POINTS {
        // Even sampling leaves room for the final sample, so a release endpoint appended after
        // the drag samples still classifies the whole stroke.
        let last = v.len() - 1;
        let step = last as f32 / (MAX_GESTURE_POINTS - 1) as f32;
        let mut out = Vec::with_capacity(MAX_GESTURE_POINTS);
        for k in 0..MAX_GESTURE_POINTS - 1 {
            let Some(p) = v.get(((k as f32 * step).round() as usize).min(last)) else { break };
            out.push(*p);
        }
        if let Some(p) = v.last() {
            out.push(*p);
        }
        v = out;
    }
    v
}

/// Distance between two page points.
fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// Distance between two page points in `f64`, so finite coordinates near the `f32` limit
/// neither overflow the subtraction nor the hypotenuse.
fn dist64(a: [f32; 2], b: [f32; 2]) -> f64 {
    (b[0] as f64 - a[0] as f64).hypot(b[1] as f64 - a[1] as f64)
}

/// Length of the path through `p`.
pub fn path_len(p: &[[f32; 2]]) -> f32 {
    p.windows(2).filter_map(|w| Some((w.first()?, w.get(1)?))).map(|(a, b)| dist(*a, *b)).sum()
}

/// Bounds of `p`: left, top, width, height.
pub fn bbox(p: &[[f32; 2]]) -> Rect {
    let Some(first) = p.first() else { return Rect::default() };
    let (mut x0, mut y0, mut x1, mut y1) = (first[0], first[1], first[0], first[1]);
    for [x, y] in p {
        (x0, y0, x1, y1) = (x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y));
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Twice the signed area the closed polygon through `p` would have; 0 for a straight line.
/// Coordinates are taken relative to the first point and accumulated in `f64`, so a polygon
/// translated far from the origin keeps its area.
fn shoelace(p: &[[f32; 2]]) -> f64 {
    let n = p.len();
    let Some(origin) = p.first() else { return 0.0 };
    let (ox, oy) = (origin[0] as f64, origin[1] as f64);
    let mut twice = 0.0f64;
    for i in 0..n {
        let (Some(a), Some(b)) = (p.get(i), p.get((i + n - 1) % n)) else { continue };
        let (ax, ay) = (a[0] as f64 - ox, a[1] as f64 - oy);
        let (bx, by) = (b[0] as f64 - ox, b[1] as f64 - oy);
        twice += ax * by - bx * ay;
    }
    twice
}

/// `n` points spread evenly along the path `p`, its ends included. An empty path has none to
/// sample; a zero-length path repeats its coincident point `n` times.
///
/// Every point in `p` must be finite: a non-finite coordinate poisons the path length, so the
/// sample count is not honoured. [`clean`] drops non-finite page points, so strokes that came
/// through it satisfy this.
pub fn sample(p: &[[f32; 2]], n: usize) -> Vec<[f32; 2]> {
    let (Some(first), Some(last)) = (p.first().copied(), p.last().copied()) else { return Vec::new() };
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![first];
    }
    let total: f64 = p.windows(2).map(|w| dist64(w[0], w[1])).sum();
    if total <= 0.0 {
        return vec![first; n];
    }
    // Each sample's target comes from its own index, so a long list of samples keeps its count
    // instead of drifting off the end of the path.
    let step = total / (n - 1) as f64;
    let mut out = Vec::with_capacity(n);
    let (mut next, mut walked) = (0usize, 0.0f64);
    for w in p.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = dist64(a, b);
        while next < n - 1 && (next as f64) * step <= walked + len {
            let want = (next as f64) * step;
            let t = if len > 0.0 { ((want - walked) / len).clamp(0.0, 1.0) } else { 0.0 };
            let x = a[0] as f64 + (b[0] as f64 - a[0] as f64) * t;
            let y = a[1] as f64 + (b[1] as f64 - a[1] as f64) * t;
            out.push([x as f32, y as f32]);
            next += 1;
        }
        walked += len;
    }
    out.push(last);
    out
}

/// Whether the stroke runs out and comes back over the same ground: a cross-out drawn back over
/// itself, which a loop never does. The way out is the leg from the start to the stroke's
/// farthest point from it, the way back the rest; the stroke is doubled back when most of the
/// way back lies within a few points of the way out.
pub fn doubled_back(p: &[[f32; 2]], size: f32) -> bool {
    let Some(first) = p.first().copied() else { return false };
    let (mut turn, mut far) = (0usize, 0.0f32);
    for (i, q) in p.iter().enumerate() {
        let d = dist(first, *q);
        if d > far {
            (turn, far) = (i, d);
        }
    }
    let (Some(way_out), Some(way_back)) = (p.get(..=turn), p.get(turn..)) else { return false };
    if path_len(way_back) <= 0.0 {
        return false;
    }
    let back = sample(way_back, RETRACE_SAMPLES);
    let Some(rest) = back.get(1..).filter(|r| !r.is_empty()) else { return false };
    let tol = (RETRACE_RATIO * size).clamp(RETRACE_MIN, RETRACE_MAX);
    let out = sample(way_out, RETRACE_SAMPLES);
    let near = rest.iter().filter(|q| out.windows(2).any(|w| seg_distance(w[0], w[1], **q) <= tol)).count();
    near * 5 >= rest.len() * 4
}

/// Whether a stroke goes around and comes back: its ends meet, it is longer than its bounds, it
/// does not retrace its own path, and it encloses much of those bounds (a doubled-back line
/// doesn't).
pub fn loop_shape(p: &[[f32; 2]]) -> bool {
    let (Some(first), Some(last)) = (p.first(), p.last()) else { return false };
    let b = bbox(p);
    let size = b.w.max(b.h);
    if size < MIN_LOOP {
        return false;
    }
    let perim = path_len(p);
    let gap = dist(*first, *last);
    if gap > 0.25 * perim || perim < 2.0 * size {
        return false;
    }
    if b.w <= 0.0 || b.h <= 0.0 || doubled_back(p, size) {
        return false;
    }
    shoelace(p).abs() >= 0.18 * b.w as f64 * b.h as f64
}

/// Ramer–Douglas–Peucker with an iterative stack (no recursion to bound).
pub fn simplify(p: &[[f32; 2]], eps: f32) -> Vec<[f32; 2]> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; n];
    if let Some(f) = keep.first_mut() {
        *f = true;
    }
    if let Some(l) = keep.last_mut() {
        *l = true;
    }
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        let (Some(pa), Some(pb)) = (p.get(a), p.get(b)) else { continue };
        let mut best = 0.0f32;
        let mut at = None;
        for i in (a + 1)..b {
            let Some(q) = p.get(i) else { break };
            let d = seg_distance(*pa, *pb, *q);
            if d > best {
                best = d;
                at = Some(i);
            }
        }
        if let Some(i) = at.filter(|_| best > eps)
            && let Some(k) = keep.get_mut(i)
            && !*k
        {
            *k = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    p.iter().zip(&keep).filter(|(_, k)| **k).map(|(q, _)| *q).collect()
}

/// Distance from `p` to the segment `a`–`b`.
pub fn seg_distance(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (ax, ay) = (a[0] as f64, a[1] as f64);
    let (dx, dy) = (b[0] as f64 - ax, b[1] as f64 - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return dist(a, p);
    }
    let (px, py) = (p[0] as f64 - ax, p[1] as f64 - ay);
    let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
    (ax + dx * t - p[0] as f64).hypot(ay + dy * t - p[1] as f64) as f32
}

/// Whether the segment `a`–`b` passes through `r` (Liang–Barsky).
pub fn seg_hits_rect(a: [f32; 2], b: [f32; 2], r: Rect) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, a[0] - r.x), (dx, r.right() - a[0]), (-dy, a[1] - r.y), (dy, r.bottom() - a[1])] {
        if p.abs() <= f32::EPSILON {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    t0 < t1
}

/// Whether page point (x, y) is inside the closed loop `poly` (even–odd rule).
pub fn inside(poly: &[[f32; 2]], x: f32, y: f32) -> bool {
    let n = poly.len();
    let mut odd = false;
    for i in 0..n {
        let (Some(a), Some(b)) = (poly.get(i), poly.get((i + n - 1) % n)) else { continue };
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            odd = !odd;
        }
    }
    odd
}

/// The vertex of a caret (`^`) drawn between words, if the stroke is one.
pub fn caret_vertex(p: &[[f32; 2]]) -> Option<[f32; 2]> {
    let b = bbox(p);
    let size = b.w.max(b.h);
    if b.w < MIN_GESTURE || b.h < 0.25 * size {
        return None;
    }
    let s = simplify(p, (0.08 * size).max(0.5));
    let [a, v, b] = s.as_slice() else { return None };
    let (la, lb) = (dist(*a, *v), dist(*b, *v));
    if la < MIN_GESTURE || lb < MIN_GESTURE {
        return None;
    }
    let ratio = la / lb;
    if !(0.5..=2.0).contains(&ratio) {
        return None;
    }
    // The vertex sits below both arms (the caret opens upward).
    if v[1] < a[1] + 0.35 * la.min(lb) || v[1] < b[1] + 0.35 * la.min(lb) {
        return None;
    }
    let (u, t) = ([a[0] - v[0], a[1] - v[1]], [b[0] - v[0], b[1] - v[1]]);
    let cos = (u[0] * t[0] + u[1] * t[1]) / (la * lb);
    if !(-0.5..=0.94).contains(&cos) {
        return None;
    }
    (path_len(p) <= 1.35 * (la + lb)).then_some(*v)
}

/// An upright caret (vertex above both tips): the insertion caret opens upward, so this shape
/// is not a gesture; keeping it ink stops its arms from falling through to a cross-out.
pub fn upright_caret(p: &[[f32; 2]]) -> bool {
    let b = bbox(p);
    let size = b.w.max(b.h);
    if b.w < MIN_GESTURE || b.h < 0.25 * size {
        return false;
    }
    let s = simplify(p, (0.08 * size).max(0.5));
    let [a, v, b] = s.as_slice() else { return false };
    let (la, lb) = (dist(*a, *v), dist(*b, *v));
    if la < MIN_GESTURE || lb < MIN_GESTURE {
        return false;
    }
    let ratio = la / lb;
    if !(0.5..=2.0).contains(&ratio) {
        return false;
    }
    if v[1] > a[1] - 0.35 * la.min(lb) || v[1] > b[1] - 0.35 * la.min(lb) {
        return false;
    }
    let (u, t) = ([a[0] - v[0], a[1] - v[1]], [b[0] - v[0], b[1] - v[1]]);
    let cos = (u[0] * t[0] + u[1] * t[1]) / (la * lb);
    (-0.5..=0.94).contains(&cos) && path_len(p) <= 1.35 * (la + lb)
}

/// A backwards L (down, then left): the point at the top of its vertical arm, where the text
/// after it should start a new line. `None` when the stroke isn't one.
pub fn backwards_l(p: &[[f32; 2]]) -> Option<[f32; 2]> {
    let b = bbox(p);
    let size = b.w.max(b.h);
    if size < 12.0 {
        return None;
    }
    let s = simplify(p, (0.08 * size).max(0.5));
    let [a, corner, b] = s.as_slice() else { return None };
    let (a, corner, b) = (*a, *corner, *b);
    // The corner is the middle point whichever way round the L was drawn: one arm rises from it
    // (the vertical one) and the other runs left from it. Which end is which follows from the
    // arms' directions, not from which point is lowest, so an arm that slopes a little, or a
    // stroke drawn from its other end, reads the same.
    let (la, lb) = (dist(a, corner), dist(b, corner));
    if la < 10.0 || lb < 10.0 {
        return None;
    }
    let rises = |end: [f32; 2], len: f32| (end[0] - corner[0]).abs() <= 0.3 * len && corner[1] >= end[1] + 0.6 * len;
    let left = |end: [f32; 2], len: f32| (end[1] - corner[1]).abs() <= 0.3 * len && end[0] <= corner[0] - 0.6 * len;
    let (top, lv, lh) = if rises(a, la) && left(b, lb) {
        (a, la, lb)
    } else if rises(b, lb) && left(a, la) {
        (b, lb, la)
    } else {
        return None;
    };
    let ratio = lv / lh;
    ((0.35..=2.8).contains(&ratio) && path_len(p) <= 1.35 * (lv + lh)).then_some(top)
}

/// Whether the stroke is a single vertical line (so short it couldn't be a backwards L).
pub fn vertical(p: &[[f32; 2]]) -> bool {
    let b = bbox(p);
    if b.h < 10.0 || b.w > 0.28 * b.h {
        return false;
    }
    let (Some(first), Some(last)) = (p.first(), p.last()) else { return false };
    let mid = [(first[0] + last[0]) / 2.0, (first[1] + last[1]) / 2.0];
    let drift = p.iter().map(|q| (q[0] - mid[0]).abs()).fold(0.0, f32::max);
    let (dx, dy) = ((last[0] - first[0]).abs(), (last[1] - first[1]).abs());
    drift <= 0.18 * b.h + 1.0 && dy >= 0.85 * b.h && dx <= 0.3 * b.h && path_len(p) <= 1.35 * b.h
}

/// Whether a stroke is a curve (longer than the chord between its ends) rather than a line.
pub fn curved(p: &[[f32; 2]]) -> bool {
    let (Some(first), Some(last)) = (p.first(), p.last()) else { return false };
    let chord = dist(*first, *last);
    if chord < 12.0 {
        return false;
    }
    let len = path_len(p);
    len >= LINE_RATIO * chord && len <= 6.0 * chord
}

/// The vertical extent of `points` (finite entries, clamped to height `h`), for a band-limited
/// text map. `None` when no entry is finite.
pub fn vertical_extent(points: &[[f32; 2]], h: f32) -> Option<(f32, f32)> {
    let h = h.clamp(1.0, MAX_COORD);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in bounded_indices(points.len()) {
        let Some(&[_, y]) = points.get(i) else { break };
        if !y.is_finite() {
            continue;
        }
        let y = y.clamp(0.0, h);
        lo = lo.min(y);
        hi = hi.max(y);
    }
    (lo <= hi).then_some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vertical stroke at page x from y0 to y1, sampled.
    fn down(x: f32, y0: f32, y1: f32) -> Vec<[f32; 2]> {
        (0..=10).map(|i| [x, y0 + (y1 - y0) * i as f32 / 10.0]).collect()
    }

    /// A horizontal stroke at page y from x0 to x1.
    fn across(x0: f32, x1: f32, y: f32) -> Vec<[f32; 2]> {
        (0..=10).map(|i| [x0 + (x1 - x0) * i as f32 / 10.0, y]).collect()
    }

    /// An ellipse around a box.
    fn loop_around(r: Rect) -> Vec<[f32; 2]> {
        (0..=32)
            .map(|i| {
                let t = i as f32 / 32.0 * std::f32::consts::TAU;
                [r.x + r.w / 2.0 + (r.w / 2.0 + 5.0) * t.cos(), r.y + r.h / 2.0 + (r.h / 2.0 + 5.0) * t.sin()]
            })
            .collect()
    }

    /// A caret from its left tip, down (or up) to its vertex and on to its right tip.
    fn caret(tip_y: f32, vertex_y: f32) -> Vec<[f32; 2]> {
        (0..=10)
            .map(|i| {
                let t = i as f32 / 10.0;
                [140.0 + 10.0 * t, tip_y + (vertex_y - tip_y) * t]
            })
            .chain((1..=10).map(|i| {
                let t = i as f32 / 10.0;
                [150.0 + 10.0 * t, vertex_y + (tip_y - vertex_y) * t]
            }))
            .collect()
    }

    #[test]
    fn clean_resampling_keeps_the_final_point() {
        let n = MAX_GESTURE_POINTS + 5;
        let pts: Vec<[f32; 2]> = (0..n).map(|i| [i as f32 * 0.1, 100.0]).collect();
        let cleaned = clean(&pts, 1000.0, 1000.0);
        assert_eq!(cleaned.len(), MAX_GESTURE_POINTS);
        assert_eq!(cleaned.last(), Some(&[(n - 1) as f32 * 0.1, 100.0]), "the release endpoint survives resampling");
    }

    #[test]
    fn clean_and_vertical_extent_keep_the_stroke_tail_past_the_work_limit() {
        let mut pts = vec![[0.0, 0.0]; MAX_GESTURE_POINTS * 8];
        pts.push([100.0, 100.0]);
        assert_eq!(clean(&pts, 200.0, 200.0), vec![[0.0, 0.0], [100.0, 100.0]]);
        assert_eq!(vertical_extent(&pts, 200.0), Some((0.0, 100.0)));
        let long: Vec<[f32; 2]> = (0..=MAX_GESTURE_POINTS * 8).map(|i| [i as f32 * 0.1, 100.0]).collect();
        let start = long[0];
        let end = long[long.len() - 1];
        let cleaned = clean(&long, 2000.0, 200.0);
        assert_eq!(cleaned.first(), Some(&start), "the stroke's start");
        assert_eq!(cleaned.last(), Some(&end), "its release endpoint");
    }

    #[test]
    fn clean_drops_non_finite_entries_and_clamps_to_the_page() {
        let pts = [[-5.0, 500.0], [f32::NAN, 0.0], [1000.0, 500.0], [10.0, 10.0]];
        assert_eq!(clean(&pts, 100.0, 200.0), vec![[0.0, 200.0], [100.0, 200.0], [10.0, 10.0]]);
        assert!(clean(&[[f32::NAN, 1.0], [1.0, f32::INFINITY]], 100.0, 100.0).is_empty());
    }

    #[test]
    fn sample_spreads_points_evenly_and_keeps_both_ends() {
        let pts = across(0.0, 10.0, 0.0);
        let sampled = sample(&pts, 5);
        assert_eq!(sampled.len(), 5);
        assert_eq!((sampled[0], sampled[4]), ([0.0, 0.0], [10.0, 0.0]));
        assert!((sampled[2][0] - 5.0).abs() < 1e-4);
        assert_eq!(sample(&[], 5), Vec::<[f32; 2]>::new());
    }

    #[test]
    fn sample_keeps_its_count_and_both_ends_for_a_long_list() {
        let segment = [[0.0, 0.0], [12345.678, 0.0]];
        let sampled = sample(&segment, 16_384);
        assert_eq!(sampled.len(), 16_384, "the requested count");
        assert_eq!(sampled.first(), Some(&[0.0, 0.0]), "the start");
        assert_eq!(sampled.last(), Some(&[12345.678, 0.0]), "the end");
    }

    #[test]
    fn sample_honors_the_requested_count_on_degenerate_paths() {
        assert!(sample(&[[2.0, 3.0]], 0).is_empty());
        assert_eq!(sample(&[[2.0, 3.0]], 1), vec![[2.0, 3.0]]);
        assert_eq!(sample(&[[2.0, 3.0]], 4), vec![[2.0, 3.0]; 4]);
        assert_eq!(sample(&[[2.0, 3.0], [2.0, 3.0]], 48), vec![[2.0, 3.0]; 48]);
        assert!(sample(&across(0.0, 10.0, 0.0), 0).is_empty());
        assert_eq!(sample(&across(0.0, 10.0, 0.0), 1), vec![[0.0, 0.0]]);
    }

    #[test]
    fn sample_keeps_its_count_near_the_f32_limit() {
        let far = sample(&[[0.0, 0.0], [3e38, 3e38]], 5);
        assert_eq!(far.len(), 5, "the requested count");
        assert_eq!((far[0], far[4]), ([0.0, 0.0], [3e38, 3e38]), "both ends");
        assert!(far.iter().flatten().all(|v| v.is_finite()), "every sample is finite");
        let wide = sample(&[[-3e38, 0.0], [3e38, 0.0]], 5);
        assert_eq!(wide.len(), 5, "opposite extreme endpoints still span the path");
        assert_eq!((wide[0], wide[4]), ([-3e38, 0.0], [3e38, 0.0]), "both ends");
        assert_eq!(wide[2], [0.0, 0.0], "the midpoint of opposite extreme endpoints");
    }

    #[test]
    fn simplify_keeps_corners_and_drops_collinear_points() {
        let pts = [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0], [10.0, 5.0], [10.0, 10.0]];
        assert_eq!(simplify(&pts, 0.5), vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
    }

    #[test]
    fn a_retraced_cross_out_is_not_a_loop() {
        let mut retraced = across(105.0, 190.0, 106.0);
        retraced.extend(across(190.0, 105.0, 106.0).into_iter().skip(1));
        let b = bbox(&retraced);
        assert!(doubled_back(&retraced, b.w.max(b.h)), "exactly retraced");
        assert!(!loop_shape(&retraced));
        let mut out_and_back = across(105.0, 190.0, 106.0);
        out_and_back.extend(across(190.0, 105.0, 108.0).into_iter().skip(1));
        let b = bbox(&out_and_back);
        assert!(doubled_back(&out_and_back, b.w.max(b.h)), "back a couple of points lower");
        assert!(!loop_shape(&out_and_back));
        let ellipse = loop_around(Rect::new(100.0, 100.0, 50.0, 12.0));
        assert!(!doubled_back(&ellipse, bbox(&ellipse).w.max(bbox(&ellipse).h)));
        assert!(loop_shape(&ellipse));
    }

    #[test]
    fn doubled_back_requires_a_nonzero_return_leg() {
        assert!(!doubled_back(&[[0.0, 0.0], [100.0, 0.0]], 100.0), "the turn is the last point");
        assert!(!doubled_back(&[[5.0, 5.0]], 100.0), "a singleton stroke has no return leg");
    }

    #[test]
    fn loop_shape_rejects_zero_area_bounds() {
        let flat = [[100.0, 100.0], [200.0, 100.0], [0.0, 100.0], [100.0, 100.0]];
        assert!(!loop_shape(&flat), "a flat line encloses no area");
        let upright = [[100.0, 100.0], [100.0, 200.0], [100.0, 0.0], [100.0, 100.0]];
        assert!(!loop_shape(&upright), "a vertical line encloses no area");
    }

    #[test]
    fn loop_shape_accepts_a_loop_translated_far_from_the_origin() {
        let square = [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0], [0.0, 0.0]];
        assert!(loop_shape(&square), "the square at the origin is a loop");
        let shifted: Vec<[f32; 2]> = square.iter().map(|[x, y]| [x + 90_000.0, y + 90_000.0]).collect();
        assert!(loop_shape(&shifted), "translation must not erase the enclosed area");
    }

    #[test]
    fn a_downward_caret_is_a_caret_and_an_upright_one_is_not() {
        let insertion = caret(101.0, 120.0);
        assert_eq!(caret_vertex(&insertion), Some([150.0, 120.0]));
        assert!(!upright_caret(&insertion));
        let upright = caret(120.0, 102.0);
        assert_eq!(caret_vertex(&upright), None);
        assert!(upright_caret(&upright));
    }

    #[test]
    fn a_backwards_l_is_read_from_either_end_and_with_a_sloping_arm() {
        let mut l = down(150.0, 96.0, 120.0);
        l.extend(across(150.0, 120.0, 120.0).into_iter().skip(1));
        assert_eq!(backwards_l(&l), Some([150.0, 96.0]));
        let mut sloping = down(150.0, 96.0, 120.0);
        sloping.extend((1..=10).map(|i| [150.0 - 3.0 * i as f32, 120.0 + 0.4 * i as f32]));
        assert_eq!(backwards_l(&sloping), Some([150.0, 96.0]));
        let mut reversed = across(120.0, 150.0, 120.0);
        reversed.extend(down(150.0, 120.0, 96.0).into_iter().skip(1));
        assert_eq!(backwards_l(&reversed), Some([150.0, 96.0]));
        assert_eq!(backwards_l(&across(120.0, 180.0, 120.0)), None);
    }

    #[test]
    fn vertical_lines_and_curves_are_told_from_other_strokes() {
        assert!(vertical(&down(126.0, 99.0, 113.0)));
        assert!(!vertical(&across(100.0, 150.0, 100.0)));
        let mut curve: Vec<[f32; 2]> = (0..=20)
            .map(|i| {
                let t = i as f32 / 20.0;
                [105.0 + 60.0 * t, 120.0 + (t * std::f32::consts::PI).sin() * 14.0]
            })
            .collect();
        assert!(curved(&curve));
        assert!(!curved(&across(105.0, 165.0, 120.0)));
        curve.truncate(2);
        assert!(!curved(&curve), "a short stroke is not a curve");
    }

    #[test]
    fn segment_rect_and_polygon_primitives() {
        let r = Rect::new(4.0, 0.0, 2.0, 10.0);
        assert!(seg_hits_rect([0.0, 5.0], [10.0, 5.0], r));
        assert!(!seg_hits_rect([0.0, 5.0], [10.0, 5.0], Rect::new(12.0, 0.0, 2.0, 10.0)));
        assert!(!seg_hits_rect([0.0, 0.0], [3.0, 0.0], Rect::new(4.0, 0.0, 2.0, 10.0)));
        assert!((seg_distance([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]) - 3.0).abs() < 1e-6);
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(inside(&square, 5.0, 5.0));
        assert!(!inside(&square, 15.0, 5.0));
        assert!((shoelace(&square).abs() - 200.0).abs() < 1e-3, "twice the 10 × 10 area");
    }

    #[test]
    fn seg_distance_keeps_short_nonzero_segments() {
        let end = seg_distance([0.0, 0.0], [0.0001, 0.0], [0.0001, 0.0]);
        assert!(end.abs() < 1e-6, "the endpoint of a short segment is at distance 0, got {end}");
        let mid = seg_distance([0.0, 0.0], [0.0001, 0.0], [0.00005, 0.0001]);
        assert!((mid - 0.0001).abs() < 1e-7, "distance to the short segment, got {mid}");
        let point = seg_distance([1.0, 1.0], [1.0, 1.0], [4.0, 5.0]);
        assert!((point - 5.0).abs() < 1e-6, "a zero-length segment measures from its point, got {point}");
    }

    #[test]
    fn vertical_extent_ignores_non_finite_entries_and_clamps_to_the_height() {
        let pts = [[10.0, f32::NAN], [5.0, 100.0], [300.0, 50.0]];
        assert_eq!(vertical_extent(&pts, 100.0), Some((50.0, 100.0)));
        assert_eq!(vertical_extent(&[[1.0, f32::INFINITY]], 100.0), None);
        assert_eq!(vertical_extent(&[[1.0, 200.0]], 100.0), Some((100.0, 100.0)));
    }
}

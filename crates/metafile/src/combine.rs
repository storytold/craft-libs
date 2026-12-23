//! Boolean combinations of clip shapes: the GDI region modes on clip paths, and the combine modes
//! of EMF+ clips and region nodes.
//!
//! A shape is a filled path, or everything outside one ([`RawClipPath::inverse`]). A list of shapes
//! clips to all of them at once, so intersecting and cutting never merge outlines: they add a shape,
//! or the inverse of one, to the list. A symmetric difference of two even-odd paths is both paths in
//! one. The rest (a union of overlapping shapes, or a list that has to become one shape) goes
//! through `craft-pathops` when the `clip-ops` feature is on, and is refused without it.

use std::borrow::Cow;

use crate::budget;
use crate::canvas::RawClipPath;
use crate::cliprect::{convex, cross, curve_points, ops_bbox, pts_bbox};
use crate::geom::{Op, P, encloses_area, rect};

/// Rectangles read from one region (GDI's `RGNDATA`, a WMF region object).
pub(crate) const MAX_REGION_RECTS: usize = 4096;
/// Most pairs of sides compared to find out whether one figure touches itself.
const MAX_TOUCH_STEPS: usize = 1 << 22;
/// Most points one figure is flattened into to compare its sides, which bounds the memory that takes.
const MAX_FLAT_POINTS: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Combine {
    And,
    Or,
    Xor,
    /// The first shape without the second.
    Diff,
}

impl Combine {
    fn holds(self, a: bool, b: bool) -> bool {
        match self {
            Combine::And => a && b,
            Combine::Or => a || b,
            Combine::Xor => a != b,
            Combine::Diff => a && !b,
        }
    }
}

impl RawClipPath {
    /// The filled path `ops`.
    pub fn new(ops: Vec<Op>, even_odd: bool) -> Self {
        RawClipPath { ops, even_odd, inverse: false }
    }

    /// The shape that covers everything.
    pub fn everything() -> Self {
        RawClipPath { ops: Vec::new(), even_odd: true, inverse: true }
    }

    #[cfg(test)]
    pub fn nothing() -> Self {
        RawClipPath::new(Vec::new(), true)
    }

    /// Rectangles `[x0, y0, x1, y1]` as one shape, overlaps included.
    pub fn rects(rects: &[[f64; 4]]) -> Self {
        let ops: Vec<Op> = rects.iter().flat_map(|[l, t, r, b]| rect(*l, *t, *r, *b)).collect();
        RawClipPath::new(ops, apart(rects))
    }

    pub fn is_everything(&self) -> bool {
        self.inverse && !encloses_area(&self.ops)
    }

    pub fn is_nothing(&self) -> bool {
        !self.inverse && !encloses_area(&self.ops)
    }

    /// The path under the even-odd rule, or None when that would fill something else and the path
    /// cannot be resolved.
    fn even_odd_ops(&self) -> Option<Cow<'_, [Op]>> {
        if self.even_odd || !encloses_area(&self.ops) || fills_alike(&self.ops) {
            Some(Cow::Borrowed(self.ops.as_slice()))
        } else {
            outline::normalize(&self.ops).map(Cow::Owned)
        }
    }

    /// Everything this shape does not cover. None when the path cannot be put under the even-odd
    /// rule, which an inverse shape needs.
    pub fn inverted(&self) -> Option<Self> {
        read(&self.ops)?;
        finish(self.even_odd_ops()?.into_owned(), true, !self.inverse)
    }

    /// Bytes held by the path.
    pub fn bytes(&self) -> usize {
        self.ops.capacity().saturating_mul(std::mem::size_of::<Op>())
    }
}

/// Whether no two rectangles overlap. False as well when there is no budget left to find out: a
/// path of overlapping rectangles is filled right under the non-zero rule.
fn apart(rects: &[[f64; 4]]) -> bool {
    if rects.len() < 2 {
        return true;
    }
    if !budget::spend(rects.len()) {
        return false;
    }
    // From the top down, a rectangle can only overlap the ones that start above its bottom edge.
    let mut rows = rects.to_vec();
    rows.sort_by(|a, b| a[1].total_cmp(&b[1]));
    rows.iter().enumerate().all(|(i, a)| {
        let beside = rows[i + 1..].iter().take_while(|b| b[1] < a[3]);
        let mut compared = 0;
        let clear = beside.inspect(|_| compared += 1).all(|b| a[2] <= b[0] || b[2] <= a[0]);
        budget::spend(compared) && clear
    })
}

/// Whether a path fills the same under both rules as far as can be told from its figures alone: no
/// figure touches itself, and the boxes around them do not meet. False when there is no budget left
/// to find out, and for a figure of more than [`MAX_FLAT_POINTS`].
fn fills_alike(ops: &[Op]) -> bool {
    // Only one figure is held at a time, and of the ones before it the boxes.
    let (mut pts, mut boxes) = (Vec::<P>::new(), Vec::new());
    let mut clear = |pts: &[P]| {
        if pts.len() < 2 {
            return true;
        }
        boxes.extend(pts_bbox(pts));
        convex(pts).is_some() || !touches_itself(pts)
    };
    for op in ops {
        match *op {
            Op::M(_) | Op::Z if !clear(&pts) => return false,
            Op::M(p) => {
                pts.clear();
                pts.push(p);
            }
            // Drawing after a close starts from the first point of the figure.
            Op::Z => pts.truncate(1),
            Op::L(p) => pts.push(p),
            Op::C(a, b, c) => {
                if pts.is_empty() {
                    pts.push(a);
                }
                let from = pts.last().copied().unwrap_or(a);
                pts.extend(curve_points(from, a, b, c));
            }
        }
        if pts.len() > MAX_FLAT_POINTS {
            return false;
        }
    }
    clear(&pts) && apart(&boxes)
}

/// Whether two sides of a polygon that are not next to each other meet. True as well for a polygon
/// with a point that is not finite, and when finding out takes more than [`MAX_TOUCH_STEPS`].
fn touches_itself(pts: &[P]) -> bool {
    let mut v: Vec<P> = pts.to_vec();
    v.dedup();
    while v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    let n = v.len();
    if !v.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
        return true;
    }
    let next = |i: usize| (i + 1) % n;
    let side = |i: usize| (v[i], v[next(i)]);
    // Along the longer side of the figure, a side can only meet the ones that start before it ends.
    let wide = pts_bbox(&v).is_some_and(|b| b[2] - b[0] > b[3] - b[1]);
    let along = |i: usize| if wide { v[i].0 } else { v[i].1 };
    let start = |i: usize| along(i).min(along(next(i)));
    let end = |i: usize| along(i).max(along(next(i)));
    let mut sides: Vec<usize> = (0..n).collect();
    sides.sort_by(|a, b| start(*a).total_cmp(&start(*b)));
    budget::within(MAX_TOUCH_STEPS, |left| {
        sides.iter().enumerate().any(|(k, &i)| {
            sides[k + 1..].iter().take_while(|&&j| start(j) <= end(i)).any(|&j| {
                if *left == 0 {
                    return true;
                }
                *left -= 1;
                next(i) != j && next(j) != i && meet(side(i), side(j))
            })
        })
    })
}

/// Whether two lines meet, their ends included.
fn meet((a, b): (P, P), (c, d): (P, P)) -> bool {
    let spans = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    let split = |a: P, b: P, c: P, d: P| {
        let (p, q) = (cross(a, b, c), cross(a, b, d));
        (p <= 0.0 || q <= 0.0) && (p >= 0.0 || q >= 0.0)
    };
    spans(a.0, b.0, c.0, d.0) && spans(a.1, b.1, c.1, d.1) && split(a, b, c, d) && split(c, d, a, b)
}

/// Pays for reading through a path (its curves are flattened into 16 steps), or None when the
/// budget is used up.
fn read(ops: &[Op]) -> Option<()> {
    budget::spend(ops.len().saturating_mul(16)).then_some(())
}

/// A shape from its path. An inverse one needs the even-odd rule: it is drawn as the path inside a
/// rectangle around everything.
fn finish(ops: Vec<Op>, even_odd: bool, inverse: bool) -> Option<RawClipPath> {
    if !inverse {
        return Some(RawClipPath { ops, even_odd, inverse });
    }
    let ops = if even_odd { ops } else { RawClipPath::new(ops, even_odd).even_odd_ops()?.into_owned() };
    Some(RawClipPath { ops: led(ops), even_odd: true, inverse })
}

/// `ops` with a move at the start, so it can follow another path. A path that starts with a line
/// starts where the line ends, and one that starts with a curve starts at its first control point.
fn led(mut ops: Vec<Op>) -> Vec<Op> {
    // Nothing is open yet for a close at the start to close.
    let open = ops.iter().position(|op| *op != Op::Z).unwrap_or(ops.len());
    ops.drain(..open);
    match ops.first().copied() {
        Some(Op::L(p)) => ops[0] = Op::M(p),
        Some(Op::C(a, ..)) => {
            ops.reserve_exact(1);
            ops.insert(0, Op::M(a));
        }
        _ => {}
    }
    ops
}

/// Two even-odd paths in one: where both cover, neither shows.
fn join(a: &RawClipPath, b: &RawClipPath) -> Option<Vec<Op>> {
    let mut ops = led(a.even_odd_ops()?.into_owned());
    let more = led(b.even_odd_ops()?.into_owned());
    ops.reserve_exact(more.len());
    ops.extend(more);
    Some(ops)
}

fn boxes_apart(a: &[Op], b: &[Op]) -> bool {
    match (ops_bbox(a), ops_bbox(b)) {
        (Some(a), Some(b)) => a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1],
        _ => true,
    }
}

/// Combines two shapes. None when the result cannot be worked out: the shapes are too complex, the
/// file has used up its work budget, or the `clip-ops` feature is off.
pub(crate) fn combine(a: &RawClipPath, b: &RawClipPath, how: Combine) -> Option<RawClipPath> {
    read(&a.ops)?;
    read(&b.ops)?;
    // The combination in terms of the two paths, then turned so that nothing outside both is in it.
    let holds = |x: bool, y: bool| how.holds(x != a.inverse, y != b.inverse);
    let inverse = holds(false, false);
    let part = |x, y| holds(x, y) != inverse;
    let (no_a, no_b) = (!encloses_area(&a.ops), !encloses_area(&b.ops));
    let only_a = !no_a && part(true, false);
    let only_b = !no_b && part(false, true);
    let copy = |s: &RawClipPath| finish(s.ops.clone(), s.even_odd, inverse);
    let empty = || Some(RawClipPath { ops: Vec::new(), even_odd: true, inverse });
    if no_a || no_b || boxes_apart(&a.ops, &b.ops) {
        return match (only_a, only_b) {
            (true, true) => finish(join(a, b)?, true, inverse),
            (true, false) => copy(a),
            (false, true) => copy(b),
            (false, false) => empty(),
        };
    }
    let (first, second, op) = match (only_a, only_b, part(true, true)) {
        (false, false, false) => return empty(),
        (true, false, true) => return copy(a),
        (false, true, true) => return copy(b),
        (true, true, false) => return finish(join(a, b)?, true, inverse),
        (true, true, true) => (a, b, Combine::Or),
        (false, false, true) => (a, b, Combine::And),
        (true, false, false) => (a, b, Combine::Diff),
        (false, true, false) => (b, a, Combine::Diff),
    };
    finish(outline::boolean(first, second, op)?, true, inverse)
}

/// What a list of shapes covers together, as one shape; everything for an empty list.
pub(crate) fn fold<'a>(shapes: impl IntoIterator<Item = &'a RawClipPath>) -> Option<RawClipPath> {
    let mut it = shapes.into_iter();
    let Some(first) = it.next() else { return Some(RawClipPath::everything()) };
    read(&first.ops)?;
    it.try_fold(first.clone(), |acc, s| combine(&acc, s, Combine::And))
}

/// Path operations of the two shapes in one combination.
#[cfg(any(feature = "clip-ops", test))]
pub(crate) const MAX_COMBINE_OPS: usize = 4096;

#[cfg(feature = "clip-ops")]
mod outline {
    //! Outlines merged by `craft-pathops`. Its results are simple contours, right under either rule.

    use craft_geom::{FillRule, PathData};
    use craft_pathops::{BoolOp, DEFAULT_PRECISION, try_boolean, try_normalize};
    use kurbo::{BezPath, PathEl, Point};

    use super::{Combine, MAX_COMBINE_OPS};
    use crate::budget;
    use crate::canvas::RawClipPath;
    use crate::cliprect::ops_bbox;
    use crate::geom::{Op, P};

    /// Steps charged for a combination however small it is, and for each pair of segments whose
    /// boxes meet: finding where they cross costs far more than comparing the boxes.
    const MIN_STEPS: usize = 1 << 13;
    const PAIR_STEPS: usize = 256;
    /// The longer side the shapes are scaled to, so the precision of the merge is the same for a
    /// drawing in meters and one in micrometers.
    const EXTENT: f64 = 4096.0;

    pub(super) fn boolean(a: &RawClipPath, b: &RawClipPath, op: Combine) -> Option<Vec<Op>> {
        let frame = Scale::around(&[&a.ops, &b.ops])?;
        let op = match op {
            Combine::And => BoolOp::Intersect,
            Combine::Or => BoolOp::Union,
            Combine::Xor => BoolOp::Xor,
            Combine::Diff => BoolOp::Difference,
        };
        let out = try_boolean(&frame.path(&a.ops), rule(a.even_odd), &frame.path(&b.ops), rule(b.even_odd), op, DEFAULT_PRECISION).ok()?;
        Some(frame.ops(&out))
    }

    /// The non-zero path `ops` as simple contours.
    pub(super) fn normalize(ops: &[Op]) -> Option<Vec<Op>> {
        let frame = Scale::around(&[ops])?;
        Some(frame.ops(&try_normalize(&frame.path(ops), FillRule::NonZero).ok()?))
    }

    fn rule(even_odd: bool) -> FillRule {
        if even_odd { FillRule::EvenOdd } else { FillRule::NonZero }
    }

    /// The boxes of the segments of a path, closing lines included.
    fn segment_boxes(ops: &[Op], out: &mut Vec<[f64; 4]>) {
        let (mut start, mut at): (Option<P>, Option<P>) = (None, None);
        let mut add = |pts: &[P]| {
            let Some(first) = pts.first() else { return };
            out.push(pts.iter().fold([first.0, first.1, first.0, first.1], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]));
        };
        for op in ops {
            match *op {
                Op::M(p) => {
                    if let (Some(a), Some(s)) = (at, start) {
                        add(&[a, s]);
                    }
                    (start, at) = (Some(p), Some(p));
                }
                Op::L(p) => {
                    add(&[at.unwrap_or(p), p]);
                    (start, at) = (start.or(Some(p)), Some(p));
                }
                Op::C(a, b, c) => {
                    add(&[at.unwrap_or(a), a, b, c]);
                    (start, at) = (start.or(Some(a)), Some(c));
                }
                Op::Z => {
                    if let (Some(a), Some(s)) = (at, start) {
                        add(&[a, s]);
                    }
                    at = start;
                }
            }
        }
        if let (Some(a), Some(s)) = (at, start) {
            add(&[a, s]);
        }
    }

    /// Moves shapes to the origin and scales them to [`EXTENT`], and back.
    struct Scale {
        origin: P,
        k: f64,
    }

    impl Scale {
        /// The scale for `paths`, once the work of merging them is paid for. None when they are too
        /// complex, or not finite, or enclose nothing.
        fn around(paths: &[&[Op]]) -> Option<Scale> {
            let n: usize = paths.iter().map(|p| p.len()).sum();
            if n > MAX_COMBINE_OPS || !budget::spend((n * n).max(MIN_STEPS)) {
                return None;
            }
            let mut boxes = Vec::with_capacity(n * 2);
            let mut around: Option<[f64; 4]> = None;
            for p in paths {
                segment_boxes(p, &mut boxes);
                let b = ops_bbox(p)?;
                around = Some(around.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]));
            }
            let mut pairs = 0usize;
            for (i, a) in boxes.iter().enumerate() {
                pairs += boxes[i + 1..].iter().filter(|b| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]).count();
            }
            let [x0, y0, x1, y1] = around?;
            let k = EXTENT / (x1 - x0).max(y1 - y0);
            let usable = [x0, y0, x1, y1, k].iter().all(|v| v.is_finite()) && k > 0.0;
            (usable && budget::spend(pairs.saturating_mul(PAIR_STEPS))).then_some(Scale { origin: (x0, y0), k })
        }

        fn path(&self, ops: &[Op]) -> PathData {
            let to = |p: P| Point::new((p.0 - self.origin.0) * self.k, (p.1 - self.origin.1) * self.k);
            let mut bp = BezPath::new();
            for op in ops {
                match *op {
                    // Every figure is filled, so every figure is closed.
                    Op::M(p) => {
                        close(&mut bp);
                        bp.move_to(to(p));
                    }
                    Op::L(p) if bp.elements().is_empty() => bp.move_to(to(p)),
                    Op::L(p) => bp.line_to(to(p)),
                    Op::C(a, b, c) => {
                        if bp.elements().is_empty() {
                            bp.move_to(to(a));
                        }
                        bp.curve_to(to(a), to(b), to(c));
                    }
                    Op::Z => close(&mut bp),
                }
            }
            close(&mut bp);
            PathData::from_bezpath(&bp)
        }

        fn ops(&self, path: &PathData) -> Vec<Op> {
            let back = |p: Point| (p.x / self.k + self.origin.0, p.y / self.k + self.origin.1);
            let mut at = Point::ZERO;
            let mut out = Vec::new();
            for el in path.to_bezpath().elements() {
                match *el {
                    PathEl::MoveTo(p) => {
                        out.push(Op::M(back(p)));
                        at = p;
                    }
                    PathEl::LineTo(p) => {
                        out.push(Op::L(back(p)));
                        at = p;
                    }
                    PathEl::QuadTo(q, p) => {
                        out.push(Op::C(back(at.lerp(q, 2.0 / 3.0)), back(p.lerp(q, 2.0 / 3.0)), back(p)));
                        at = p;
                    }
                    PathEl::CurveTo(a, b, p) => {
                        out.push(Op::C(back(a), back(b), back(p)));
                        at = p;
                    }
                    PathEl::ClosePath => out.push(Op::Z),
                }
            }
            out
        }
    }

    /// Closes the open figure of `bp`, if it has one.
    fn close(bp: &mut BezPath) {
        if matches!(bp.elements().last(), Some(PathEl::LineTo(_) | PathEl::CurveTo(..))) {
            bp.close_path();
        }
    }
}

#[cfg(not(feature = "clip-ops"))]
mod outline {
    //! Without `craft-pathops` no outlines are merged.

    use super::Combine;
    use crate::canvas::RawClipPath;
    use crate::geom::Op;

    pub(super) fn boolean(_: &RawClipPath, _: &RawClipPath, _: Combine) -> Option<Vec<Op>> {
        None
    }

    pub(super) fn normalize(_: &[Op]) -> Option<Vec<Op>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cliprect::flatten;

    fn square(x: f64, y: f64, side: f64) -> RawClipPath {
        RawClipPath::new(rect(x, y, x + side, y + side), true)
    }

    /// Whether `p` is inside the shape, by its fill rule.
    fn covers(s: &RawClipPath, p: P) -> bool {
        let mut winding = 0i32;
        let mut crossings = 0u32;
        for (pts, _) in flatten(&s.ops) {
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                if (a.1 <= p.1) != (b.1 <= p.1) && a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) > p.0 {
                    crossings += 1;
                    winding += if a.1 < b.1 { 1 } else { -1 };
                }
            }
        }
        (if s.even_odd { crossings % 2 == 1 } else { winding != 0 }) != s.inverse
    }

    /// Checks a combination at a point of each part: only in `a`, in both, only in `b`, in neither.
    fn check(a: &RawClipPath, b: &RawClipPath, how: Combine, out: &RawClipPath, points: [P; 4]) {
        for p in points {
            assert_eq!(covers(out, p), how.holds(covers(a, p), covers(b, p)), "{how:?} at {p:?}");
        }
    }

    const ALL: [Combine; 4] = [Combine::And, Combine::Or, Combine::Xor, Combine::Diff];

    #[test]
    fn shapes_that_do_not_overlap_combine_without_merging_outlines() {
        budget::start(budget::MAX_WORK);
        let (a, b) = (square(0.0, 0.0, 10.0), square(20.0, 0.0, 10.0));
        let points = [(5.0, 5.0), (15.0, 5.0), (25.0, 5.0), (50.0, 50.0)];
        for how in ALL {
            for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
                let turned = |s: &RawClipPath, t: bool| if t { s.inverted().unwrap() } else { s.clone() };
                let (a, b) = (turned(&a, x), turned(&b, y));
                check(&a, &b, how, &combine(&a, &b, how).unwrap(), points);
            }
        }
    }

    #[test]
    fn a_symmetric_difference_of_overlapping_shapes_is_both_paths() {
        budget::start(budget::MAX_WORK);
        let (a, b) = (square(0.0, 0.0, 10.0), square(5.0, 0.0, 10.0));
        let out = combine(&a, &b, Combine::Xor).unwrap();
        assert_eq!(out.ops.len(), a.ops.len() + b.ops.len());
        check(&a, &b, Combine::Xor, &out, [(2.0, 5.0), (7.0, 5.0), (12.0, 5.0), (30.0, 5.0)]);
    }

    #[test]
    fn an_empty_shape_and_everything_are_the_identities() {
        budget::start(budget::MAX_WORK);
        let a = square(0.0, 0.0, 10.0);
        let (none, all) = (RawClipPath::nothing(), RawClipPath::everything());
        assert!(combine(&a, &none, Combine::And).unwrap().is_nothing());
        assert!(combine(&a, &all, Combine::Or).unwrap().is_everything());
        assert_eq!(combine(&a, &none, Combine::Or).unwrap().ops, a.ops);
        assert_eq!(combine(&all, &a, Combine::And).unwrap().ops, a.ops);
        let cut = combine(&all, &a, Combine::Diff).unwrap();
        assert!(cut.inverse && cut.ops == a.ops);
        assert!(fold([]).unwrap().is_everything());
    }

    #[test]
    fn rectangles_that_overlap_are_filled_as_their_union() {
        budget::start(budget::MAX_WORK);
        let apart = RawClipPath::rects(&[[0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 20.0, 10.0]]);
        assert!(apart.even_odd, "touching rectangles do not overlap");
        let over = RawClipPath::rects(&[[0.0, 0.0, 10.0, 10.0], [5.0, 0.0, 20.0, 10.0]]);
        assert!(!over.even_odd && covers(&over, (7.0, 5.0)));
        budget::start(0);
        assert!(!RawClipPath::rects(&[[0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 20.0, 10.0]]).even_odd, "not compared without a budget");
    }

    #[test]
    fn a_winding_path_that_fills_the_same_either_way_is_not_merged() {
        budget::start(budget::MAX_WORK);
        let figure =
            |pts: &[P]| -> Vec<Op> { pts.iter().enumerate().map(|(i, p)| if i == 0 { Op::M(*p) } else { Op::L(*p) }).chain([Op::Z]).collect() };
        let ell = figure(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)]);
        let two = [ell.clone(), rect(30.0, 0.0, 40.0, 10.0)].concat();
        for ops in [ell, two] {
            let out = RawClipPath::new(ops.clone(), false).inverted().unwrap();
            assert!(out.even_odd && out.inverse && out.ops == ops);
        }
        // A five-pointed star crosses itself, and a figure inside another meets its box.
        let star = figure(&[(5.0, 0.0), (8.0, 10.0), (0.0, 4.0), (10.0, 4.0), (2.0, 10.0)]);
        let nested = [rect(0.0, 0.0, 10.0, 10.0), rect(2.0, 2.0, 8.0, 8.0)].concat();
        assert!(!fills_alike(&star) && !fills_alike(&nested));
        // A comb is compared along its length. One whose 4,000 teeth lean over each other has too
        // many pairs of sides to compare: it is refused for a small part of the budget.
        let comb = |teeth: u32, lean: f64| {
            let zigzag = (0..teeth).flat_map(|i| [(f64::from(i), 0.0), (f64::from(i) + lean + 0.5, lean + 1.0)]);
            let far = f64::from(teeth) + lean;
            figure(&zigzag.chain([(far, 2.0 * lean + 2.0), (-10.0, 2.0 * lean + 2.0)]).collect::<Vec<P>>())
        };
        assert!(fills_alike(&comb(4000, 0.0)) && fills_alike(&comb(100, 4000.0)));
        assert!(!fills_alike(&comb(4000, 4000.0)));
        assert!(budget::spend(usize::try_from(budget::MAX_WORK).unwrap() - 2 * MAX_TOUCH_STEPS));
        // No area at all: everything is outside it.
        assert!(RawClipPath::new(Vec::new(), false).inverted().unwrap().is_everything());
        assert!(RawClipPath::new(figure(&[(0.0, 0.0), (5.0, 5.0)]), false).inverted().unwrap().is_everything());
    }

    #[test]
    fn a_path_without_a_move_at_the_start_can_follow_another() {
        budget::start(budget::MAX_WORK);
        let rest = [Op::L((10.0, 0.0)), Op::L((10.0, 10.0)), Op::L((0.0, 10.0))];
        let curve = Op::C((0.0, 0.0), (5.0, 0.0), (10.0, 0.0));
        let line = [&[Op::L((0.0, 0.0))], rest.as_slice()].concat();
        let starts = [line.clone(), [&[Op::Z, Op::Z], line.as_slice()].concat(), [&[curve], &rest[1..]].concat()];
        let beside = square(20.0, 0.0, 10.0);
        for ops in starts {
            let a = RawClipPath::new(ops.clone(), true);
            // Everything outside the path is drawn as a rectangle around it with the path after it.
            // A path that went on from the corner of the rectangle would cover (-5, 1).
            let whole = RawClipPath::new([rect(-100.0, -100.0, 100.0, 100.0), a.inverted().unwrap().ops].concat(), true);
            assert_eq!((covers(&whole, (5.0, 5.0)), covers(&whole, (-5.0, 1.0))), (false, true), "{ops:?}");
            let both = combine(&beside, &a, Combine::Xor).unwrap();
            let shown = [(5.0, 5.0), (25.0, 5.0), (15.0, 1.0), (15.0, 9.0)].map(|p| covers(&both, p));
            assert_eq!(shown, [true, true, false, false], "{ops:?}");
        }
    }

    #[test]
    fn a_figure_of_too_many_points_is_not_flattened_to_compare_its_sides() {
        budget::start(budget::MAX_WORK);
        // A box whose lower side is made of curves, each flattened into 16 points.
        let long = |curves: usize, y: f64| -> Vec<Op> {
            let side = (0..curves).map(|i| i as f64).map(|x| Op::C((x + 0.25, y), (x + 0.75, y), (x + 1.0, y)));
            [Op::M((0.0, y))].into_iter().chain(side).chain([Op::L((curves as f64, y + 1.0)), Op::L((0.0, y + 1.0)), Op::Z]).collect()
        };
        let most = MAX_FLAT_POINTS / 16 - 1;
        assert!(!fills_alike(&long(most + 1, 0.0)));
        // The limit is for each figure, not for all of them together.
        assert!(fills_alike(&[long(most, 0.0), long(most, 2.0)].concat()));
    }

    #[test]
    fn a_curve_at_the_start_of_a_path_is_compared_with_the_other_figures() {
        budget::start(budget::MAX_WORK);
        let big = [Op::Z, Op::C((0.0, 0.0), (20.0, 0.0), (20.0, 20.0)), Op::L((0.0, 20.0)), Op::Z];
        assert!(fills_alike(&big));
        // The rectangle is inside the first figure: under the even-odd rule it would be a hole.
        assert!(!fills_alike(&[big.as_slice(), &rect(4.0, 12.0, 8.0, 16.0)].concat()));
        assert!(fills_alike(&[big.as_slice(), &rect(40.0, 12.0, 48.0, 16.0)].concat()));
    }

    #[cfg(feature = "clip-ops")]
    #[test]
    fn overlapping_shapes_merge_their_outlines() {
        budget::start(budget::MAX_WORK);
        // At three sizes: the merge is scaled, so its precision does not depend on the units.
        for k in [1.0e-3, 1.0, 1.0e6] {
            let (a, b) = (square(0.0, 0.0, 10.0 * k), square(5.0 * k, 0.0, 10.0 * k));
            let points = [(2.0 * k, 5.0 * k), (7.0 * k, 5.0 * k), (12.0 * k, 5.0 * k), (30.0 * k, 5.0 * k)];
            for how in ALL {
                for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
                    let turned = |s: &RawClipPath, t: bool| if t { s.inverted().unwrap() } else { s.clone() };
                    let (a, b) = (turned(&a, x), turned(&b, y));
                    check(&a, &b, how, &combine(&a, &b, how).unwrap(), points);
                }
            }
        }
        // Overlapping rectangles under the non-zero rule can be inverted.
        let over = RawClipPath::rects(&[[0.0, 0.0, 10.0, 10.0], [5.0, 0.0, 20.0, 10.0]]);
        let out = over.inverted().unwrap();
        assert!(!covers(&out, (7.0, 5.0)) && covers(&out, (30.0, 5.0)));
    }

    #[test]
    fn a_combination_past_a_limit_is_refused() {
        budget::start(budget::MAX_WORK);
        // Triangles in a row, every one overlapping the square: too many operations to merge.
        let row = |n: usize| {
            let ops = (0..n)
                .flat_map(|i| {
                    let x = i as f64;
                    [Op::M((x, 0.0)), Op::L((x + 0.5, 0.0)), Op::L((x, 1.0)), Op::Z]
                })
                .collect();
            RawClipPath::new(ops, true)
        };
        let band = RawClipPath::new(rect(0.0, 0.5, 5000.0, 2.0), true);
        assert!(combine(&row(MAX_COMBINE_OPS / 4), &band, Combine::Or).is_none());
        // A small one is merged only while the file's work budget lasts.
        assert_eq!(combine(&row(4), &band, Combine::Or).is_some(), cfg!(feature = "clip-ops"));
        budget::start(1000);
        assert!(combine(&row(4), &band, Combine::Or).is_none(), "less than the least a merge costs");
        budget::start(0);
        assert!(combine(&row(4), &row(4), Combine::Xor).is_none() && row(4).inverted().is_none() && fold([&band]).is_none());
    }
}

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
use crate::cliprect::{convex, cross, ops_bbox};
use crate::geom::{Op, P, encloses_area, rect};

/// Rectangles read from one region (GDI's `RGNDATA`, a WMF region object).
pub(crate) const MAX_REGION_RECTS: usize = 4096;
/// Steps spent at most to find out whether one figure touches itself: one for each pair of sides, and
/// [`CURVE_PAIR_STEPS`] for a pair with a curve in it whose boxes meet.
const MAX_TOUCH_STEPS: usize = 1 << 22;
const CURVE_PAIR_STEPS: usize = 8;
/// Most sides one figure is cut into to compare them, which bounds the memory that takes.
const MAX_SIDES: usize = 1 << 19;
/// Pieces a curve is cut into to compare it with the other sides.
const CURVE_PIECES: usize = 16;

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
/// to find out, and for a figure of more than [`MAX_SIDES`]. Curves are compared by control points
/// that enclose them, so nothing between two points of a curve is missed.
fn fills_alike(ops: &[Op]) -> bool {
    // Only one figure is held at a time, and of the ones before it the boxes: its sides, and the
    // points it is drawn by, curve control points included.
    let (mut sides, mut pts, mut boxes) = (Vec::<Side>::new(), Vec::<P>::new(), Vec::new());
    let mut clear = |sides: &mut Vec<Side>, pts: &[P]| {
        let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return true };
        add_line(sides, *last, *first);
        boxes.extend(sides.iter().map(Side::bounds).reduce(join_boxes));
        // A curve is inside the polygon of its control points, and convex when that is.
        sides.is_empty() || convex(pts).is_some() || !touches_itself(sides)
    };
    for op in ops {
        match *op {
            Op::M(_) | Op::Z if !clear(&mut sides, &pts) => return false,
            Op::M(p) => {
                sides.clear();
                pts.clear();
                pts.push(p);
            }
            // Drawing after a close starts from the first point of the figure.
            Op::Z => {
                sides.clear();
                pts.truncate(1);
            }
            Op::L(p) => {
                add_line(&mut sides, pts.last().copied().unwrap_or(p), p);
                pts.push(p);
            }
            Op::C(a, b, c) => {
                if pts.is_empty() {
                    pts.push(a);
                }
                add_curve(&mut sides, pts.last().copied().unwrap_or(a), a, b, c);
                pts.extend([a, b, c]);
            }
        }
        if sides.len().max(pts.len()) > MAX_SIDES {
            return false;
        }
    }
    clear(&mut sides, &pts) && apart(&boxes)
}

/// One side of a figure: a line, or a piece of a curve. The piece is a curve of its own, inside the
/// polygon of these four control points; a line has each of its ends twice.
#[derive(Clone, Copy, PartialEq)]
struct Side([P; 4]);

impl Side {
    fn is_line(&self) -> bool {
        self.0[0] == self.0[1] && self.0[2] == self.0[3]
    }

    fn bounds(&self) -> [f64; 4] {
        let [a, b, c, d] = self.0.map(|p| [p.0, p.1, p.0, p.1]);
        join_boxes(join_boxes(a, b), join_boxes(c, d))
    }

    /// Whether this side and another one can meet, as far as their control points tell. Exact for
    /// two lines, their ends included.
    fn meets(&self, other: &Side) -> bool {
        // Two convex shapes are apart when a line along an edge of one has them on either side.
        let split = |s: &Side| {
            let edges: &[(usize, usize)] = if s.is_line() { &[(0, 3)] } else { &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] };
            edges.iter().any(|&(i, j)| {
                let reach = |of: &Side| {
                    let at = of.0.map(|p| cross(s.0[i], s.0[j], p));
                    (at.into_iter().fold(f64::INFINITY, f64::min), at.into_iter().fold(f64::NEG_INFINITY, f64::max))
                };
                let (a, b) = (reach(self), reach(other));
                a.1 < b.0 || b.1 < a.0
            })
        };
        !split(self) && !split(other)
    }

    /// Whether this side can cross itself: its control points do not all lead one way.
    fn turns_back(&self) -> bool {
        let [a, b, c, d] = self.0;
        !self.is_line() && !lead_one_way([from(a, b), from(b, c), from(c, d)])
    }

    /// Whether this side can meet the next one elsewhere than at the point they share. Two lines
    /// only do that where one goes back over the other, which encloses nothing.
    fn turns_back_into(&self, next: &Side) -> bool {
        let ([a, b, c, at], [_, d, e, f]) = (self.0, next.0);
        !(self.is_line() && next.is_line()) && !lead_one_way([from(a, at), from(b, at), from(c, at), from(at, d), from(at, e), from(at, f)])
    }
}

fn from(a: P, b: P) -> P {
    (b.0 - a.0, b.1 - a.1)
}

/// Whether some direction is ahead of every one of `ways`, those without a length left out.
fn lead_one_way<const N: usize>(ways: [P; N]) -> bool {
    let unit = ways.map(|w| {
        let len = w.0.hypot(w.1);
        if len > 0.0 { (w.0 / len, w.1 / len) } else { (0.0, 0.0) }
    });
    let ahead = |w: P| unit.iter().all(|u| *u == (0.0, 0.0) || u.0 * w.0 + u.1 * w.1 > 0.0);
    // When one is, the direction halfway between the two outermost ones is.
    (0..N).any(|i| (i..N).any(|j| ahead((unit[i].0 + unit[j].0, unit[i].1 + unit[j].1))))
}

fn join_boxes(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Adds the line from `a` to `b`, unless it has no length.
fn add_line(sides: &mut Vec<Side>, a: P, b: P) {
    if a != b {
        sides.push(Side([a, a, b, b]));
    }
}

/// Adds the pieces of the curve from `p`.
fn add_curve(sides: &mut Vec<Side>, p: P, a: P, b: P, c: P) {
    const STEP: f64 = 1.0 / CURVE_PIECES as f64;
    let mix = |k: [f64; 4]| (k[0] * p.0 + k[1] * a.0 + k[2] * b.0 + k[3] * c.0, k[0] * p.1 + k[1] * a.1 + k[2] * b.1 + k[3] * c.1);
    // A point of the curve, and how far a control point of a piece is from it.
    let at = |i: usize| {
        let t = i as f64 * STEP;
        let u = 1.0 - t;
        let (d, e, f) = (from(p, a), from(a, b), from(b, c));
        let way = |d: f64, e: f64, f: f64| (u * u * d + 2.0 * u * t * e + t * t * f) * STEP;
        (mix([u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t]), (way(d.0, e.0, f.0), way(d.1, e.1, f.1)))
    };
    let mut start = at(0);
    for i in 1..=CURVE_PIECES {
        let end = at(i);
        let ((s, ds), (e, de)) = (start, end);
        let side = Side([s, (s.0 + ds.0, s.1 + ds.1), (e.0 - de.0, e.1 - de.1), e]);
        if side.0.iter().any(|q| *q != s) {
            sides.push(side);
        }
        start = end;
    }
}

/// Whether a closed figure can meet itself elsewhere than where one side goes on from another. True
/// as well for a figure with a point that is not finite, and when finding out takes more than
/// [`MAX_TOUCH_STEPS`].
fn touches_itself(sides: &[Side]) -> bool {
    let n = sides.len();
    let next = |i: usize| (i + 1) % n;
    if !sides.iter().flat_map(|s| s.0).all(|p| p.0.is_finite() && p.1.is_finite()) {
        return true;
    }
    if (0..n).any(|i| sides[i].turns_back() || sides[i].turns_back_into(&sides[next(i)])) {
        return true;
    }
    // Along the longer side of the figure, a side can only meet the ones that start before it ends.
    let wide = sides.iter().map(Side::bounds).reduce(join_boxes).is_some_and(|b| b[2] - b[0] > b[3] - b[1]);
    let axis = usize::from(!wide);
    let start = |i: usize| sides[i].bounds()[axis];
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| start(*a).total_cmp(&start(*b)));
    budget::within(MAX_TOUCH_STEPS, |left| {
        order.iter().enumerate().any(|(k, &i)| {
            let a = sides[i].bounds();
            order[k + 1..].iter().take_while(|&&j| start(j) <= a[axis + 2]).any(|&j| {
                let b = sides[j].bounds();
                let beside = a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1];
                let compared = !beside && next(i) != j && next(j) != i;
                let curved = compared && !(sides[i].is_line() && sides[j].is_line());
                let Some(rest) = left.checked_sub(if curved { CURVE_PAIR_STEPS } else { 1 }) else {
                    *left = 0;
                    return true;
                };
                *left = rest;
                compared && sides[i].meets(&sides[j])
            })
        })
    })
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
    use craft_pathops::{BoolOp, DEFAULT_PRECISION, try_boolean};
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
    /// The least distance the merge tells apart in [`EXTENT`].
    const LEAST: f64 = 1.0e-6;

    pub(super) fn boolean(a: &RawClipPath, b: &RawClipPath, op: Combine) -> Option<Vec<Op>> {
        let frame = Scale::around(&[&a.ops, &b.ops])?;
        let op = match op {
            Combine::And => BoolOp::Intersect,
            Combine::Or => BoolOp::Union,
            Combine::Xor => BoolOp::Xor,
            Combine::Diff => BoolOp::Difference,
        };
        let out = try_boolean(&frame.path(&a.ops), rule(a.even_odd), &frame.path(&b.ops), rule(b.even_odd), op, frame.precision).ok()?;
        Some(frame.ops(&out))
    }

    /// The non-zero path `ops` as simple contours.
    pub(super) fn normalize(ops: &[Op]) -> Option<Vec<Op>> {
        let frame = Scale::around(&[ops])?;
        // `try_normalize` takes no precision, so this is the union with an empty path.
        let none = PathData::default();
        let out = try_boolean(&frame.path(ops), FillRule::NonZero, &none, FillRule::NonZero, BoolOp::Union, frame.precision).ok()?;
        Some(frame.ops(&out))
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
        /// The precision of the merge, which leaves out any part of the result thinner than this. It
        /// is at most an eighth of a unit of the drawing, or 2^-23 of the farthest coordinate where
        /// that is more, up to half a unit: so a thin part of a long shape stays. A 32-bit float is
        /// stored in steps of at most that share of its value, and scaling the shapes keeps the
        /// share, where the steps at the scaled coordinates can be smaller.
        precision: f64,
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
            let farthest = [x0, y0, x1, y1].iter().fold(0.0, |m: f64, v| m.max(v.abs()));
            let thinnest = (farthest * f64::from(f32::EPSILON)).clamp(0.125, 0.5);
            let precision = (k * thinnest).clamp(LEAST, DEFAULT_PRECISION);
            (usable && budget::spend(pairs.saturating_mul(PAIR_STEPS))).then_some(Scale { origin: (x0, y0), k, precision })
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
    fn a_figure_of_too_many_sides_is_not_compared() {
        budget::start(budget::MAX_WORK);
        // A box whose lower side is made of curves, each cut into 16 pieces.
        let long = |curves: usize, y: f64| -> Vec<Op> {
            let side = (0..curves).map(|i| i as f64).map(|x| Op::C((x + 0.25, y), (x + 0.75, y), (x + 1.0, y)));
            [Op::M((0.0, y))].into_iter().chain(side).chain([Op::L((curves as f64, y + 1.0)), Op::L((0.0, y + 1.0)), Op::Z]).collect()
        };
        let most = MAX_SIDES / CURVE_PIECES - 1;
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

    /// A curve whose highest point, near y = 6770, is above each of its sixteen steps.
    const HILL: [Op; 2] = [Op::M((0.0, 0.0)), Op::C((0.0, 8000.0), (1000.0, 10000.0), (1000.0, 0.0))];

    #[test]
    fn a_figure_under_the_top_of_a_curve_is_not_taken_for_one_beside_it() {
        budget::start(budget::MAX_WORK);
        let hill = [&HILL[..], &[Op::Z]].concat();
        // Drawn the same way round as the hill, so the non-zero rule fills both.
        let inner = [Op::M((537.0, 6760.0)), Op::L((537.0, 6765.0)), Op::L((545.0, 6765.0)), Op::L((545.0, 6760.0)), Op::Z];
        assert!(fills_alike(&hill) && fills_alike(&inner));
        let both = [hill.as_slice(), &inner].concat();
        assert!(!fills_alike(&both));
        // The path itself under the even-odd rule would have a hole there.
        let outside = RawClipPath::new(both.clone(), false).inverted();
        assert_eq!(outside.is_some(), cfg!(feature = "clip-ops"));
        assert!(outside.is_none_or(|s| s.ops != both));
    }

    #[test]
    fn a_curve_that_meets_its_own_figure_between_two_steps_is_found() {
        budget::start(budget::MAX_WORK);
        // A figure that goes round the hill and back over it, through its top or above it.
        let back = |y: f64| [&HILL[..], &[Op::L((2000.0, 0.0)), Op::L((2000.0, y)), Op::L((-1000.0, y)), Op::L((-1000.0, 0.0)), Op::Z]].concat();
        assert!(fills_alike(&back(6800.0)) && !fills_alike(&back(6760.0)));
        // Curves with a loop from `t` - 0.017 to `t` + 0.017: inside one of the sixteen steps, and
        // over the end of one. With an `e` below 0 the curve has no loop.
        let looped = |t: f64, e: f64| {
            let at = |v: f64| {
                let s = v - t;
                (1.0e6 * (s * s * s / 3.0 - e * s), 1.0e6 * s * s)
            };
            let way = |v: f64| {
                let s = v - t;
                (1.0e6 * (s * s - e) / 3.0, 2.0e6 * s / 3.0)
            };
            let (p, a, b, c) = (at(0.0), way(0.0), way(1.0), at(1.0));
            [Op::M(p), Op::C((p.0 + a.0, p.1 + a.1), (c.0 - b.0, c.1 - b.1), c), Op::Z]
        };
        for t in [0.5, 0.531_25] {
            assert!(!fills_alike(&looped(t, 1.0e-4)), "a loop at {t}");
            assert!(fills_alike(&looped(t, -1.0e-2)), "no loop at {t}");
        }
    }

    #[test]
    fn figures_with_curves_that_stay_clear_of_themselves_are_not_merged() {
        budget::start(budget::MAX_WORK);
        // Two sides that swing in and out, and one that is a straight line drawn as a curve.
        let wave = [
            Op::M((0.0, 0.0)),
            Op::C((30.0, 20.0), (70.0, -20.0), (100.0, 0.0)),
            Op::C((100.0, 10.0), (100.0, 40.0), (100.0, 50.0)),
            Op::C((70.0, 30.0), (30.0, 70.0), (0.0, 50.0)),
            Op::Z,
        ];
        let shapes = [
            crate::geom::ellipse(0.0, 0.0, 30.0, 10.0),
            crate::geom::round_rect(0.0, 0.0, 30.0, 10.0, 6.0, 4.0),
            crate::geom::arc_shape(0.0, 0.0, 30.0, 10.0, (15.0, 0.0), (0.0, 5.0), crate::geom::ArcKind::Pie),
            crate::geom::arc_shape(0.0, 0.0, 30.0, 10.0, (0.0, 5.0), (15.0, 0.0), crate::geom::ArcKind::Pie),
            wave.to_vec(),
        ];
        for shape in shapes {
            for turn in [0.0f64, 0.3, 1.1, 2.0] {
                let (s, c) = turn.sin_cos();
                let to = |p: P| (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
                let turned: Vec<Op> = shape
                    .iter()
                    .map(|op| match *op {
                        Op::M(p) => Op::M(to(p)),
                        Op::L(p) => Op::L(to(p)),
                        Op::C(a, b, c) => Op::C(to(a), to(b), to(c)),
                        Op::Z => Op::Z,
                    })
                    .collect();
                assert!(fills_alike(&turned), "{shape:?} turned by {turn}");
            }
        }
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

    #[cfg(feature = "clip-ops")]
    #[test]
    fn a_thin_part_of_a_long_shape_stays_in_a_merge() {
        budget::start(budget::MAX_WORK);
        // A strip across a square, and an upright bar drawn as two rectangles that overlap.
        for (side, thin) in [(1.0e6, 0.3), (1.0e6, 2.0), (1.0e9, 16.0)] {
            let (mid, over) = (side / 2.0, side / 100.0);
            let square = square(0.0, 0.0, side);
            let strip = RawClipPath::new(rect(mid, -over, mid + thin, side + over), true);
            let within = mid + thin / 2.0;
            let points = [(1.0, mid), (within, mid), (within, -over / 2.0), (-over, -over / 2.0)];
            for how in ALL {
                check(&square, &strip, how, &combine(&square, &strip, how).unwrap(), points);
            }
            let bar = RawClipPath::rects(&[[0.0, 0.0, thin, mid + over], [0.0, mid, thin, side]]);
            assert!(!bar.even_odd, "the rectangles overlap");
            let outside = bar.inverted().unwrap();
            let shown = [(thin / 2.0, over), (thin / 2.0, mid + over / 2.0), (thin * 2.0, over)].map(|p| covers(&outside, p));
            assert_eq!(shown, [false, false, true], "a bar {thin} wide and {side} long");
        }
        // What the rounding of a 32-bit float leaves of a square cut by itself is not a part of it.
        let short = RawClipPath::new(rect(300.0, 0.0, 310.0 - 5.7e-6, 10.0), true);
        assert!(combine(&square(300.0, 0.0, 10.0), &short, Combine::Diff).unwrap().is_nothing());
        // Near three million those coordinates are a quarter of a unit apart.
        let short = RawClipPath::new(rect(0.0, 0.0, 3.0e6 - 0.25, 3.0e6), true);
        assert!(combine(&square(0.0, 0.0, 3.0e6), &short, Combine::Diff).unwrap().is_nothing());
        // Shapes are scaled before they are merged. A step of an eighth at 1,900,000 is 0.1375
        // here, more than the eighth between 32-bit coordinates just below 2^21.
        let (side, less) = (1.9e6 * 1.1, (1.9e6 - 0.125) * 1.1);
        let short = RawClipPath::new(rect(0.0, 0.0, less, side), true);
        assert!(combine(&square(0.0, 0.0, side), &short, Combine::Diff).unwrap().is_nothing(), "a scaled step");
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

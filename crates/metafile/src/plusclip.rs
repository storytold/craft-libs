//! EMF+ clips and regions: a convex polygon, which drawing is cut to (see `cliprect.rs`), with clip
//! paths for whatever a polygon cannot describe.

use std::sync::Arc;

use crate::budget;
use crate::canvas::{MAX_CLIP_PATHS, RawClipPath, Xform};
use crate::cliprect::{MAX_AREA_CLIP_WORK, clip_polygon_within, convex, cross, flatten, ops_bbox, pts_bbox, rect_poly};
use crate::combine::{self, Combine};
use crate::geom::{Op, P};

/// Steps of work charged for each point of an area that is copied, mapped or tested for convexity.
pub(crate) const STEPS_PER_POINT: usize = 16;

/// What a clip or region covers: the polygon and all of the paths together. A clone shares them.
#[derive(Clone, Default)]
pub(crate) struct Area {
    /// A convex polygon; fewer than three points cover nothing. None is unlimited.
    pub poly: Option<Arc<[P]>>,
    /// At most [`MAX_CLIP_PATHS`].
    pub paths: Vec<Arc<RawClipPath>>,
}

/// The combine modes of clip records and region nodes. Replace is the second area alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Replace,
    Intersect,
    Union,
    Xor,
    /// The first area without the second.
    Exclude,
    /// The second area without the first.
    Complement,
}

impl Mode {
    pub fn read(v: u32) -> Option<Mode> {
        [Mode::Replace, Mode::Intersect, Mode::Union, Mode::Xor, Mode::Exclude, Mode::Complement].get(v as usize).copied()
    }
}

impl Area {
    pub fn everything() -> Self {
        Area::default()
    }

    pub fn nothing() -> Self {
        Area::polygon(Vec::new())
    }

    /// A convex polygon.
    pub fn polygon(pts: Vec<P>) -> Self {
        Area { poly: Some(pts.into()), paths: Vec::new() }
    }

    /// What a filled path covers.
    pub fn path(ops: Vec<Op>) -> Self {
        Area::shape(RawClipPath::new(ops, true))
    }

    fn shape(shape: RawClipPath) -> Self {
        if shape.is_everything() {
            return Area::everything();
        }
        if shape.is_nothing() {
            return Area::nothing();
        }
        if !shape.inverse
            && let [(pts, _)] = flatten(&shape.ops).as_slice()
            && let Some(c) = convex(pts)
        {
            return Area::polygon(c);
        }
        Area { poly: None, paths: vec![Arc::new(shape)] }
    }

    pub fn is_everything(&self) -> bool {
        self.poly.is_none() && self.paths.is_empty()
    }

    pub fn is_nothing(&self) -> bool {
        self.poly.as_ref().is_some_and(|p| p.len() < 3 || poly_area(p) <= 0.0)
    }

    /// Bytes of the polygon.
    pub fn poly_bytes(&self) -> usize {
        self.poly.as_ref().map_or(0, |v| v.len().saturating_mul(std::mem::size_of::<P>()))
    }

    /// Bytes of the polygon and the paths.
    pub fn bytes(&self) -> usize {
        self.paths.iter().map(|p| p.bytes()).fold(self.poly_bytes(), usize::saturating_add)
    }

    /// Pays for reading through the area once. False when the file's work budget is used up.
    pub fn read(&self) -> bool {
        budget::spend(self.points().saturating_mul(STEPS_PER_POINT))
    }

    /// Corners of the polygon and operations of the paths.
    pub fn points(&self) -> usize {
        self.paths.iter().map(|p| p.ops.len()).fold(self.corners(), usize::saturating_add)
    }

    /// Corners of the polygon.
    pub fn corners(&self) -> usize {
        self.poly.as_ref().map_or(0, |p| p.len())
    }

    /// The box that the boxes around the polygon and the paths have in common, or None when nothing
    /// bounds the area. Its right or lower side is before the other one when two of them lie apart.
    pub fn shared_box(&self) -> Option<[f64; 4]> {
        let poly = self.poly.as_deref().and_then(pts_bbox);
        let paths = self.paths.iter().filter(|p| !p.inverse).filter_map(|p| ops_bbox(&p.ops));
        poly.into_iter().chain(paths).reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
    }

    /// The area through an affine map. None when the work or retained path limit prevents it.
    pub fn map(&self, m: Xform) -> Option<Self> {
        if !self.read() {
            return None;
        }
        let to = |p: P| (p.0 * m[0] + p.1 * m[2] + m[4], p.0 * m[1] + p.1 * m[3] + m[5]);
        let mut paths = Vec::with_capacity(self.paths.len());
        let mut poly = None;
        if let Some(pts) = &self.poly {
            let mapped: Vec<_> = pts.iter().copied().map(to).collect();
            if let Some(c) = convex(&mapped) {
                poly = Some(c.into());
            } else if has_area(&mapped) {
                // Rounding can turn a shallow convex corner inward.
                paths.push(Arc::new(polygon_path(&mapped)));
            } else {
                return Some(Area::nothing());
            }
        }
        for path in &self.paths {
            let ops: Vec<Op> = path
                .ops
                .iter()
                .map(|op| match *op {
                    Op::M(p) => Op::M(to(p)),
                    Op::L(p) => Op::L(to(p)),
                    Op::C(a, b, c) => Op::C(to(a), to(b), to(c)),
                    Op::Z => Op::Z,
                })
                .collect();
            if !finite(&ops) {
                return Some(Area::nothing());
            }
            paths.push(Arc::new(RawClipPath { ops, ..**path }));
        }
        capped(Area { poly, paths })
    }

    /// The polygon and the paths as one shape. None when they cannot be merged.
    fn one_shape(&self) -> Option<RawClipPath> {
        let poly = self.poly.as_deref().map(polygon_path);
        combine::fold(poly.iter().chain(self.paths.iter().map(|p| &**p)))
    }

    /// Combines two areas, each with a flag that says it already differs from what the file
    /// describes, and gives the same flag for the result. A combination that cannot be worked out
    /// gives the rectangle around a union, and the first area otherwise.
    pub fn combine((a, ia): (Area, bool), (b, ib): (Area, bool), mode: Mode) -> (Area, bool) {
        // An inexact area does not matter where the other one settles the result alone.
        let none = (!ia && a.is_nothing(), !ib && b.is_nothing());
        let all = (!ia && a.is_everything(), !ib && b.is_everything());
        let inexact = ia || ib;
        match mode {
            Mode::Replace => (b, ib),
            Mode::Intersect if none.0 || none.1 => (Area::nothing(), false),
            Mode::Intersect => or_first(a, inexact, |a| intersect(a, &b)),
            Mode::Union if all.0 || all.1 => (Area::everything(), false),
            Mode::Union => match union(&a, &b) {
                Some(out) => (out, inexact),
                None => (around(&a, &b), true),
            },
            Mode::Xor => or_first(a, inexact, |a| merge(a, &b, Combine::Xor)),
            Mode::Exclude if none.0 || all.1 => (Area::nothing(), false),
            Mode::Exclude => or_first(a, inexact, |a| exclude(a, &b)),
            Mode::Complement if none.1 || all.0 => (Area::nothing(), false),
            Mode::Complement => or_first(a, inexact, |a| exclude(&b, a)),
        }
    }
}

/// `f(a)`, or `a` itself and an inexact result when that is None.
fn or_first(a: Area, inexact: bool, f: impl FnOnce(&Area) -> Option<Area>) -> (Area, bool) {
    match f(&a) {
        Some(out) => (out, inexact),
        None => (a, true),
    }
}

fn intersect(a: &Area, b: &Area) -> Option<Area> {
    if a.is_nothing() || b.is_nothing() {
        return Some(Area::nothing());
    }
    let mut paths = [a.paths.as_slice(), &b.paths].concat();
    let poly = match (&a.poly, &b.poly) {
        (None, p) | (p, None) => p.clone(),
        (Some(p), Some(q)) => {
            let cut = budget::within(MAX_AREA_CLIP_WORK, |left| clip_polygon_within(p, q, left));
            if let Some(cut) = cut {
                if let Some(c) = convex(&cut) {
                    return capped(Area { poly: Some(c.into()), paths });
                }
                if !has_area(&cut) {
                    return Some(Area::nothing());
                }
            }
            // Keep both clips when cutting exceeds the budget or rounds a corner inward.
            paths.push(Arc::new(polygon_path(q)));
            Some(p.clone())
        }
    };
    capped(Area { poly, paths })
}

/// The part of `a` outside `b`.
fn exclude(a: &Area, b: &Area) -> Option<Area> {
    if b.is_nothing() || apart(a, b) {
        return Some(a.clone());
    }
    if a.is_nothing() || b.is_everything() {
        return Some(Area::nothing());
    }
    let outside = b.one_shape()?.inverted()?;
    if outside.is_everything() {
        return Some(a.clone());
    }
    let mut out = a.clone();
    out.paths.push(Arc::new(outside));
    capped(out)
}

fn union(a: &Area, b: &Area) -> Option<Area> {
    if a.is_nothing() || b.is_everything() {
        return Some(b.clone());
    }
    if b.is_nothing() || a.is_everything() {
        return Some(a.clone());
    }
    // Two polygons that make up a rectangle together stay a polygon.
    if a.paths.is_empty()
        && b.paths.is_empty()
        && let (Some(p), Some(q)) = (&a.poly, &b.poly)
        && fill_their_box(p, q)
    {
        return Some(around(a, b));
    }
    merge(a, b, Combine::Or)
}

fn merge(a: &Area, b: &Area, how: Combine) -> Option<Area> {
    if b.is_nothing() {
        return Some(a.clone());
    }
    if a.is_nothing() {
        return Some(b.clone());
    }
    combine::combine(&a.one_shape()?, &b.one_shape()?, how).map(Area::shape)
}

/// `area` with its paths merged into one when there are more than an item is drawn under.
fn capped(mut area: Area) -> Option<Area> {
    if area.paths.len() <= MAX_CLIP_PATHS {
        return Some(area);
    }
    let merged = Area::shape(combine::fold(area.paths.iter().map(|p| &**p))?);
    area.paths.clear();
    intersect(&area, &merged)
}

/// The convex polygon `pts` as a clip path.
pub(crate) fn polygon_path(pts: &[P]) -> RawClipPath {
    let mut ops: Vec<Op> = pts.iter().enumerate().map(|(i, p)| if i == 0 { Op::M(*p) } else { Op::L(*p) }).collect();
    ops.push(Op::Z);
    RawClipPath::new(ops, true)
}

fn finite(ops: &[Op]) -> bool {
    ops.iter().all(|op| match op {
        Op::M(p) | Op::L(p) => p.0.is_finite() && p.1.is_finite(),
        Op::C(a, b, c) => [a, b, c].iter().all(|p| p.0.is_finite() && p.1.is_finite()),
        Op::Z => true,
    })
}

/// The box around an area, or None when it has no bounds.
fn bounds(a: &Area) -> Option<[f64; 4]> {
    let inside = |p: &Arc<RawClipPath>| if p.inverse { None } else { ops_bbox(&p.ops) };
    match &a.poly {
        Some(p) => pts_bbox(p),
        None => a.paths.iter().find_map(inside),
    }
}

/// Whether the boxes around two areas do not meet.
fn apart(a: &Area, b: &Area) -> bool {
    let (Some(a), Some(b)) = (bounds(a), bounds(b)) else { return false };
    a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1]
}

/// The rectangle around two areas; everything when one has no bounds.
fn around(a: &Area, b: &Area) -> Area {
    match (bounds(a), bounds(b)) {
        (Some(a), Some(b)) => Area::polygon(rect_poly([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])),
        _ => Area::everything(),
    }
}

/// Whether two polygons fill the rectangle around them.
fn fill_their_box(a: &[P], b: &[P]) -> bool {
    let all: Vec<P> = a.iter().chain(b).copied().collect();
    let Some([l, t, r, bottom]) = pts_bbox(&all) else { return false };
    let Some(overlap) = budget::within(MAX_AREA_CLIP_WORK, |left| clip_polygon_within(a, b, left)) else { return false };
    let union = poly_area(a) + poly_area(b) - poly_area(&overlap);
    let rect = (r - l) * (bottom - t);
    rect <= union + 1e-9 * rect
}

/// The area a polygon encloses, whatever its orientation.
fn poly_area(pts: &[P]) -> f64 {
    let Some((&first, rest)) = pts.split_first() else { return 0.0 };
    let twice: f64 = rest.windows(2).map(|edge| cross(first, edge[0], edge[1])).sum();
    (twice / 2.0).abs()
}

fn has_area(pts: &[P]) -> bool {
    let area = poly_area(pts);
    area.is_finite() && area > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    fn square(x: f64, side: f64) -> Area {
        Area::path(rect(x, 0.0, x + side, side))
    }

    /// An L: not convex, so it stays a path.
    fn ell() -> Area {
        Area::path(
            [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)].iter().enumerate().map(corner).chain([Op::Z]).collect(),
        )
    }

    fn corner((i, p): (usize, &P)) -> Op {
        if i == 0 { Op::M(*p) } else { Op::L(*p) }
    }

    /// Whether `p` is in the area: even-odd crossings for the paths.
    fn covers(a: &Area, p: P) -> bool {
        let odd = |ops: &[Op]| {
            let mut crossings = 0;
            for (pts, _) in flatten(ops) {
                for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
                    if (a.1 <= p.1) != (b.1 <= p.1) && (a.0 - p.0) + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) > 0.0 {
                        crossings += 1;
                    }
                }
            }
            crossings % 2 == 1
        };
        a.poly.as_deref().is_none_or(|pts| odd(&polygon_path(pts).ops)) && a.paths.iter().all(|s| odd(&s.ops) != s.inverse)
    }

    fn combined(a: &Area, b: &Area, mode: Mode) -> (Area, bool) {
        Area::combine((a.clone(), false), (b.clone(), false), mode)
    }

    #[test]
    fn intersect_keeps_coverage_when_a_triangle_vertex_is_near_the_clip_edge() {
        let window = Area::path(rect(-5.0, 0.0, 5.0, 2.0));
        for y in [0.0, f64::EPSILON / 32.0] {
            let triangle = Area::polygon(vec![(2.0, -1.0), (-f64::EPSILON / 4.0, y), (-4.0, 1.0)]);
            let (cut, inexact) = combined(&triangle, &window, Mode::Intersect);
            assert!(!inexact);
            assert!(covers(&cut, (-1.5, 0.25)));
            assert!(!covers(&cut, (0.0, -0.25)));
        }
    }

    #[test]
    fn intersect_keeps_a_narrow_clip_mapped_far_from_the_origin() {
        let far = f64::from(1 << 27);
        let original = square(0.0, 1.0);
        assert!(covers(&original, (0.5, 0.5)));
        let translated = original.map([1.0, 0.0, 0.0, 1.0, far, far]).expect("the narrow clip maps to the page");
        let window = Area::path(rect(far + 0.25, far - 1.0, far + 2.0, far + 2.0));
        let (cut, inexact) = combined(&translated, &window, Mode::Intersect);
        assert!(!inexact);
        assert!(covers(&cut, (far + 0.5, far + 0.5)));
        assert!(!covers(&cut, (far + 0.125, far + 0.5)));
        assert!(!covers(&cut, (far + 1.5, far + 0.5)));
    }

    #[test]
    fn intersect_keeps_both_clips_when_a_rounded_cut_turns_inward() {
        let far = 4_503_599_627_370_496.0; // 2^52, where the spacing above `far` is one.
        // The crossing at x = far + 1.5 rounds to far + 2, reversing the turn at the next vertex.
        let subject = Area::polygon(vec![(far + 1.0, -1.0), (far + 2.0, 1.0), (far + 3.0, 4.0), (far - 2.0, 4.0), (far - 2.0, -1.0)]);
        let window = Area::path(rect(far - 3.0, 0.0, far + 4.0, 5.0));
        let (cut, inexact) = combined(&subject, &window, Mode::Intersect);
        assert!(!inexact);
        assert!(covers(&cut, (far + 2.0, 1.25)));
        assert!(!covers(&cut, (far + 1.0, -0.75)));
        assert!(!covers(&cut, (far + 3.0, 1.25)));

        let touching = Area::path(rect(far - 3.0, 4.0, far + 4.0, 5.0));
        let (cut, inexact) = combined(&subject, &touching, Mode::Intersect);
        assert!(!inexact);
        assert!(cut.is_nothing());
    }

    #[test]
    fn mapping_retains_area_when_a_rounded_corner_turns_inward() {
        let far = 4_503_599_627_370_496.0; // 2^52
        let original = Area::polygon(vec![(1.0, 0.0), (1.5, 0.0), (2.0, 1.0), (3.0, 4.0)]);
        let mapped = original.map([1.0, 0.0, 0.0, 1.0, far, 0.0]).expect("the translated clip is retained");
        assert!(covers(&mapped, (far + 2.0, 1.25)));
        assert!(!covers(&mapped, (far + 3.0, 1.25)));
    }

    const POINTS: [P; 5] = [(2.0, 5.0), (7.0, 5.0), (12.0, 5.0), (5.0, 15.0), (40.0, 40.0)];

    #[test]
    fn intersect_exclude_complement_and_xor_are_exact_without_merging_outlines() {
        budget::start(budget::MAX_WORK);
        for (a, b) in [(square(0.0, 10.0), square(5.0, 10.0)), (ell(), square(5.0, 10.0)), (square(5.0, 10.0), ell())] {
            for mode in [Mode::Intersect, Mode::Exclude, Mode::Complement, Mode::Xor] {
                let (out, inexact) = combined(&a, &b, mode);
                assert!(!inexact, "{mode:?}");
                for p in POINTS {
                    let (x, y) = (covers(&a, p), covers(&b, p));
                    let want = match mode {
                        Mode::Intersect => x && y,
                        Mode::Exclude => x && !y,
                        Mode::Complement => y && !x,
                        _ => x != y,
                    };
                    assert_eq!(covers(&out, p), want, "{mode:?} at {p:?}");
                }
            }
        }
    }

    #[test]
    fn a_union_of_overlapping_areas_needs_the_outlines_merged() {
        budget::start(budget::MAX_WORK);
        let (out, inexact) = combined(&ell(), &square(5.0, 13.0), Mode::Union);
        assert_eq!(inexact, cfg!(not(feature = "clip-ops")));
        for p in [(2.0, 5.0), (12.0, 12.0), (5.0, 15.0)] {
            assert!(covers(&out, p), "{p:?}");
        }
        // The notch right of the square is in the rectangle around both, not in the union.
        assert_eq!(covers(&out, (19.0, 19.0)), cfg!(not(feature = "clip-ops")));
        // Two halves of a rectangle are that rectangle, still a polygon that drawing is cut to.
        let (whole, inexact) = combined(&square(0.0, 10.0), &square(10.0, 10.0), Mode::Union);
        assert!(!inexact && whole.paths.is_empty());
        assert_eq!(pts_bbox(whole.poly.as_deref().unwrap_or_default()), Some([0.0, 0.0, 20.0, 10.0]));
    }

    #[test]
    fn an_exact_empty_or_unlimited_area_settles_a_combination_with_an_inexact_one() {
        budget::start(budget::MAX_WORK);
        let a = square(0.0, 10.0);
        let none = Area::combine((a.clone(), true), (Area::nothing(), false), Mode::Intersect);
        assert!(none.0.is_nothing() && !none.1);
        let all = Area::combine((a.clone(), true), (Area::everything(), false), Mode::Union);
        assert!(all.0.is_everything() && !all.1);
        let cut = Area::combine((a.clone(), true), (Area::everything(), false), Mode::Exclude);
        assert!(cut.0.is_nothing() && !cut.1);
        for mode in [Mode::Intersect, Mode::Union, Mode::Xor, Mode::Exclude, Mode::Complement] {
            assert!(Area::combine((a.clone(), true), (square(5.0, 10.0), false), mode).1, "{mode:?}");
        }
    }

    #[test]
    fn a_combination_without_a_work_budget_is_inexact() {
        budget::start(0);
        let (out, inexact) = combined(&square(0.0, 10.0), &square(5.0, 10.0), Mode::Exclude);
        assert!(inexact && out.paths.is_empty(), "the first area stays");
        assert!(ell().map([1.0, 0.0, 0.0, 1.0, 5.0, 0.0]).is_none());
        budget::start(budget::MAX_WORK);
        let moved = ell().map([1.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
        assert!(moved.is_some_and(|m| covers(&m, (24.0, 5.0)) && !covers(&m, (2.0, 5.0))));
    }

    #[test]
    fn more_paths_than_an_item_takes_are_merged_or_the_clip_stays() {
        budget::start(budget::MAX_WORK);
        let mut clip = square(0.0, 1000.0);
        for i in 0..MAX_CLIP_PATHS {
            let (out, inexact) = combined(&clip, &square(i as f64 * 20.0, 10.0), Mode::Exclude);
            assert!(!inexact && out.paths.len() == i + 1);
            clip = out;
        }
        // The merged holes lie side by side, so their outlines need no merging.
        let (out, inexact) = combined(&clip, &square(900.0, 10.0), Mode::Exclude);
        assert!(!inexact && out.paths.len() == 1);
        for i in 0..MAX_CLIP_PATHS {
            assert!(!covers(&out, (i as f64 * 20.0 + 5.0, 5.0)) && covers(&out, (i as f64 * 20.0 + 15.0, 5.0)));
        }
        budget::start(0);
        assert!(combined(&clip, &square(900.0, 10.0), Mode::Exclude).1);
    }
}

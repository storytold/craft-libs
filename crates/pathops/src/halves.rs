//! The non-zero area of many contours that lie over each other, swept a few contours at a time.
//!
//! One sweep over hundreds of nearly equal contours finds every crossing of every pair, and most of
//! them lie inside the area and are left out of the result. Here neighboring contours are united
//! first and then the unions with each other, so the crossings inside one part are gone before the
//! next sweep.

use craft_geom::signed_area;
use kurbo::{BezPath, PathEl, Rect, Shape as _};
use linesweeper::topology::Contours;

use crate::PathOpsError;
use crate::boolean::{contours_of, snap_horizontals, sweep_path, winding_range};
use crate::budget::pairs_within;

/// The overlapping pairs of segments, past four for each segment, that are always swept at once.
const PAIRS_AT_ONCE: usize = 1 << 14;

/// The fewest parts that are swept on their own.
const FEWEST_PARTS: usize = 4;

/// How many contours before a hole are looked through for the one around it.
const HOLE_REACH: usize = 256;

/// The contours of `bp` under the non-zero rule, swept with tolerance `eps`. `pairs` counts the
/// segments of `bp` whose bounds overlap, two by two. `None` when `bp` is better swept at once:
///
/// - few segments overlap;
/// - [`unite_within`] does not unite it within half of `pairs`. So a path that is swept at once after
///   all takes at most about half as much work again.
pub(crate) fn unite_in_halves(bp: &BezPath, eps: f64, pairs: usize) -> Option<Contours> {
    if pairs <= PAIRS_AT_ONCE.saturating_add(bp.segments().count().saturating_mul(4)) {
        return None;
    }
    unite_within(bp, eps, pairs / 2).ok()
}

/// The contours of `bp` under the non-zero rule, united a few at a time with tolerance `eps`.
/// [`PathOpsError::Degenerate`] when the sweep panics or a contour pass fails, and
/// [`PathOpsError::TooComplex`] when they can't be united that way:
///
/// - there are few contours;
/// - the winding of one part has another sign than that of another: the parts then cancel where they
///   overlap, so their union is not the area;
/// - the sweeps are given more than `most` overlapping pairs of segments in all.
pub(crate) fn unite_within(bp: &BezPath, eps: f64, most: usize) -> Result<Contours, PathOpsError> {
    let parts = parts(bp).ok_or(PathOpsError::TooComplex)?;
    if parts.len() < FEWEST_PARTS {
        return Err(PathOpsError::TooComplex);
    }
    let mut left = most;
    let (mut lo, mut hi) = (0, 0);
    let mut resolved = Vec::with_capacity(parts.len());
    for part in parts {
        let (contours, range) = sweep(part, eps, &mut left)?;
        (lo, hi) = (lo.min(range.0), hi.max(range.1));
        if lo < 0 && hi > 0 {
            return Err(PathOpsError::TooComplex);
        }
        resolved.extend(Part::new(outlines(&contours)));
    }
    let (a, b) = halves(resolved);
    let (a, b) = (united(a, eps, &mut left)?, united(b, eps, &mut left)?);
    // The last sweep takes every contour, also those that nothing touches.
    let mut all = BezPath::new();
    for outline in a.outlines.iter().chain(&b.outlines) {
        all.extend(outline.path.iter());
    }
    let (contours, (lo, hi)) = sweep(all, eps, &mut left)?;
    (lo >= 0 || hi <= 0).then_some(contours).ok_or(PathOpsError::TooComplex)
}

/// One contour of an area, with its bounds.
struct Outline {
    path: BezPath,
    bounds: Rect,
}

/// An area as its outer contours and holes, with the bounds of them all.
struct Part {
    outlines: Vec<Outline>,
    bounds: Rect,
}

impl Part {
    /// The area inside `outlines`, or `None` when there are none.
    fn new(outlines: Vec<Outline>) -> Option<Self> {
        let bounds = outlines.iter().map(|o| o.bounds).reduce(|a, b| a.union(b))?;
        Some(Self { outlines, bounds })
    }
}

fn outlines(contours: &Contours) -> Vec<Outline> {
    contours.contours().map(|c| Outline { bounds: c.path.bounding_box(), path: c.path.clone() }).collect()
}

/// `parts` in two halves, split across the longer side of their bounds: neighbors stay together, so
/// more of what they cover is gone before the halves meet.
fn halves(mut parts: Vec<Part>) -> (Vec<Part>, Vec<Part>) {
    let bounds = parts.iter().map(|p| p.bounds).reduce(|a, b| a.union(b)).unwrap_or_default();
    if bounds.width() >= bounds.height() {
        parts.sort_by(|a, b| a.bounds.center().x.total_cmp(&b.bounds.center().x));
    } else {
        parts.sort_by(|a, b| a.bounds.center().y.total_cmp(&b.bounds.center().y));
    }
    let second = parts.split_off(parts.len() / 2);
    (parts, second)
}

/// The union of `parts`. The contours of one half that lie outside the bounds of the other are not
/// swept again.
fn united(mut parts: Vec<Part>, eps: f64, left: &mut usize) -> Result<Part, PathOpsError> {
    if parts.len() < 2 {
        return parts.pop().ok_or(PathOpsError::TooComplex);
    }
    let (a, b) = halves(parts);
    let (a, b) = (united(a, eps, left)?, united(b, eps, left)?);
    // The sweep joins contours that lie within its tolerance of each other.
    let (near_a, near_b) = (a.bounds.inflate(2.0 * eps, 2.0 * eps), b.bounds.inflate(2.0 * eps, 2.0 * eps));
    let (mut meet, mut apart) = (BezPath::new(), vec![]);
    for (outlines, other) in [(a.outlines, near_b), (b.outlines, near_a)] {
        for outline in outlines {
            if outline.bounds.overlaps(other) {
                meet.extend(outline.path.iter());
            } else {
                apart.push(outline);
            }
        }
    }
    let (contours, (lo, hi)) = sweep(meet, eps, left)?;
    if lo < 0 && hi > 0 {
        return Err(PathOpsError::TooComplex);
    }
    apart.extend(outlines(&contours));
    Part::new(apart).ok_or(PathOpsError::TooComplex)
}

/// The contours of `bp` in the parts that are swept on their own: each contour that turns the way the
/// first one does, with its holes. A contour that turns the other way is taken as a hole of the last
/// one before it, of [`HOLE_REACH`], whose bounds hold it, or else of the one just before it. When it
/// lies outside that one, the part has both signs of winding, which [`unite_in_halves`] refuses.
fn parts(bp: &BezPath) -> Option<Vec<BezPath>> {
    let mut contours: Vec<BezPath> = vec![];
    for el in bp.iter() {
        if let PathEl::MoveTo(_) = el {
            contours.push(BezPath::new());
        }
        contours.last_mut()?.push(el);
    }
    let mut way = 0.0;
    let mut parts: Vec<(BezPath, Rect)> = vec![];
    for contour in contours {
        let (area, bounds) = (signed_area(&contour), contour.bounding_box());
        if way == 0.0 && area != 0.0 {
            way = area.signum();
        }
        if area * way < 0.0 {
            let (from, last) = (parts.len().saturating_sub(HOLE_REACH), parts.len().saturating_sub(1));
            let around = parts.iter().skip(from).rposition(|(_, outer)| outer.contains_rect(bounds)).map_or(last, |i| from + i);
            if let Some((part, _)) = parts.get_mut(around) {
                part.extend(contour.iter());
                continue;
            }
        }
        parts.push((contour, bounds));
    }
    Some(parts.into_iter().map(|(part, _)| part).collect())
}

/// The non-zero contours of `bp`, and the lowest and highest winding in it. The overlapping pairs of
/// segments are taken from `left`. A panic in the sweep or a failed contour pass gives
/// [`PathOpsError::Degenerate`].
fn sweep(mut bp: BezPath, eps: f64, left: &mut usize) -> Result<(Contours, (i32, i32)), PathOpsError> {
    snap_horizontals(&mut [&mut bp], eps);
    *left -= pairs_within([&bp], *left).ok_or(PathOpsError::TooComplex)?;
    sweep_path(&bp, eps, |top| Ok((contours_of(top, |w| *w != 0)?, winding_range(top, |w| *w))))?
}

#[cfg(test)]
mod tests {
    use craft_geom::FillRule;
    use kurbo::{Affine, Circle};

    use super::*;
    use crate::boolean::{MOST_SWEPT, eps_for, normalize_bez, normalize_bez_budgeted, normalize_bez_in_parts, with_failing_passes};
    use crate::budget::MAX_SEGMENT_PAIRS;

    const COPIES: usize = 32;

    /// `shape` and its copies, each a little to the right of the one before.
    fn copies(shape: &BezPath) -> BezPath {
        let mut bp = BezPath::new();
        for i in 0..COPIES {
            bp.extend((Affine::translate((0.02 * i as f64, 0.0)) * shape).iter());
        }
        bp
    }

    /// A circle of 32 curves about the origin.
    fn circle(radius: f64) -> BezPath {
        let mut bp = BezPath::new();
        let arc = kurbo::Arc::new((0.0, 0.0), (radius, radius), 0.0, std::f64::consts::TAU / 32.0, 0.0);
        for i in 0..32 {
            let turned = Affine::rotate(std::f64::consts::TAU * f64::from(i) / 32.0);
            bp.extend((turned * arc.to_path(1e-3)).iter().filter(|el| i == 0 || !matches!(el, PathEl::MoveTo(_))));
        }
        // The last curve ends exactly where the first one starts, so closing adds no segment.
        if let Some(PathEl::CurveTo(_, _, end)) = bp.elements_mut().last_mut() {
            *end = (radius, 0.0).into();
        }
        bp.close_path();
        bp
    }

    /// `bp` normalized under `rule`: its area, its contours, and the segments of its largest sweep.
    fn normalized(bp: &BezPath, rule: FillRule) -> (f64, usize, usize) {
        MOST_SWEPT.with(|n| n.set(0));
        let c = normalize_bez(bp, rule).unwrap();
        (area(&c), c.contours().count(), MOST_SWEPT.with(std::cell::Cell::get))
    }

    fn area(c: &Contours) -> f64 {
        c.contours().map(|c| signed_area(&c.path)).sum::<f64>().abs()
    }

    /// `bp` swept at once.
    fn at_once(bp: &BezPath) -> Contours {
        sweep(bp.clone(), eps_for([bp]).unwrap(), &mut MAX_SEGMENT_PAIRS.clone()).unwrap().0
    }

    /// `bp` united in halves, when that is what [`unite_in_halves`] does with it.
    fn in_halves(bp: &BezPath, pairs: usize) -> Option<Contours> {
        unite_in_halves(bp, eps_for([bp]).unwrap(), pairs)
    }

    /// The copies of a shape are its outline swept to the right, and no sweep is given them all.
    #[test]
    fn many_copies_are_united_without_sweeping_all_of_them_at_once() {
        let bp = copies(&circle(5.0));
        let (area_of, contours, most) = normalized(&bp, FillRule::NonZero);
        assert!((area_of - area(&at_once(&bp))).abs() < 1e-3, "{area_of}");
        assert_eq!(contours, 1);
        let all = bp.segments().count();
        assert!(most < all / 2, "a sweep of {most} of {all} segments");
    }

    /// Copies one above another are united from neighbor to neighbor in whatever order they come.
    #[test]
    fn copies_down_the_page_in_any_order_are_united() {
        let mut bp = BezPath::new();
        for i in 0..COPIES {
            let at = 0.02 * (i * 13 % COPIES) as f64;
            bp.extend((Affine::translate((0.0, at)) * circle(5.0)).iter());
        }
        let (area_of, contours, most) = normalized(&bp, FillRule::NonZero);
        assert!((area_of - area(&at_once(&bp))).abs() < 1e-3, "{area_of}");
        assert_eq!(contours, 1);
        assert!(most < bp.segments().count() / 2);
    }

    /// A hole belongs to the contour before it, and is what all the copies leave open.
    #[test]
    fn copies_of_a_ring_keep_the_hole_they_share() {
        let mut ring = circle(5.0);
        ring.extend(circle(3.0).reverse_subpaths().iter());
        let bp = copies(&ring);
        let (area_of, contours, most) = normalized(&bp, FillRule::NonZero);
        assert!((area_of - area(&at_once(&bp))).abs() < 1e-3, "{area_of}");
        assert_eq!(contours, 2);
        assert!(most < bp.segments().count() / 2);
    }

    /// A hole that does not come right after its outer contour is found by its place.
    #[test]
    fn copies_of_two_rings_with_their_holes_last_are_united() {
        let beside = Affine::translate((20.0, 0.0));
        let mut rings = circle(5.0);
        rings.extend((beside * circle(5.0)).iter());
        let hole = circle(3.0).reverse_subpaths();
        rings.extend(hole.iter());
        rings.extend((beside * hole).iter());
        let bp = copies(&rings);
        let (area_of, contours, most) = normalized(&bp, FillRule::NonZero);
        assert!((area_of - area(&at_once(&bp))).abs() < 1e-3, "{area_of}");
        assert_eq!(contours, 4);
        assert!(most < bp.segments().count() / 2);
    }

    #[test]
    fn a_small_hole_far_from_the_origin_stays_with_its_contour() {
        for at in [0.0, 1e9] {
            let mut bp = Rect::new(at, at, at + 10.0, at + 10.0).to_path(0.1);
            bp.extend(Rect::new(at + 2.0, at + 2.0, at + 7.0, at + 7.0).to_path(0.1).reverse_subpaths().iter());
            assert_eq!(parts(&bp).map(|p| p.len()), Some(1), "at {at}");
        }
    }

    /// The contours that nothing overlaps stay as they are beside the copies, and are not swept
    /// again each time parts are united.
    #[test]
    fn copies_are_united_beside_many_contours_apart() {
        let mut bp = copies(&circle(5.0));
        let apart = 400;
        for i in 0..apart {
            let at = f64::from(i) * 2.0 + 20.0;
            bp.extend(Rect::new(at, 0.0, at + 1.0, 1.0).to_path(0.1).iter());
        }
        let pairs = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap();
        let united = in_halves(&bp, pairs).unwrap();
        assert!((area(&united) - area(&at_once(&bp))).abs() < 1e-3);
        assert_eq!(united.contours().count(), apart as usize + 1);
    }

    /// Contours that turn the other way cancel the ones they lie over, so the area is not the union
    /// of the parts and the path is swept at once.
    #[test]
    fn contours_that_cancel_are_swept_at_once() {
        let mut bp = copies(&circle(5.0));
        bp.extend(Rect::new(-1.0, -20.0, 1.0, 20.0).to_path(0.1).reverse_subpaths().iter());
        assert!(in_halves(&bp, MAX_SEGMENT_PAIRS).is_none());
        let (area_of, _, most) = normalized(&bp, FillRule::NonZero);
        assert_eq!(area_of, area(&at_once(&bp)));
        assert_eq!(most, bp.segments().count());
    }

    /// Under the even-odd rule the overlaps of the copies are holes, so they are swept at once.
    #[test]
    fn copies_under_the_even_odd_rule_are_swept_at_once() {
        let bp = copies(&circle(5.0));
        assert_eq!(normalized(&bp, FillRule::EvenOdd).2, bp.segments().count());
    }

    /// Art whose contours lie apart is swept once, as it is.
    #[test]
    fn contours_apart_are_swept_at_once() {
        let mut bp = BezPath::new();
        for i in 0..COPIES {
            bp.extend(Circle::new((12.0 * i as f64, 0.0), 5.0).to_path(1e-3).iter());
        }
        let (_, contours, most) = normalized(&bp, FillRule::NonZero);
        assert_eq!((contours, most), (COPIES, bp.segments().count()));
    }

    /// Two sets of thin bars that cross keep every crossing in their union, so the sweeps of the parts
    /// would take as much as the one sweep, which is made instead.
    #[test]
    fn bars_that_cross_are_swept_at_once() {
        let mut bp = BezPath::new();
        for i in 0..80 {
            let at = f64::from(i);
            bp.extend(Rect::new(0.0, at, 80.0, at + 0.5).to_path(0.1).iter());
            bp.extend(Rect::new(at, 0.0, at + 0.5, 80.0).to_path(0.1).iter());
        }
        let pairs = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap();
        assert!(in_halves(&bp, pairs).is_none());
        assert!(in_halves(&bp, MAX_SEGMENT_PAIRS).is_some(), "the count of pairs decides");
    }

    /// Copies whose overlapping pairs pass the limit are united when the sweeps of the parts stay
    /// within it.
    #[test]
    fn copies_past_the_limit_are_united_in_parts() {
        let bp = copies(&circle(5.0));
        let cap = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap() / 2;
        assert_eq!(normalize_bez_budgeted(&bp, FillRule::NonZero, cap).err(), Some(PathOpsError::TooComplex));
        let united = normalize_bez_in_parts(&bp, FillRule::NonZero, cap).unwrap();
        assert!((area(&united) - area(&at_once(&bp))).abs() < 1e-3);
        assert_eq!(united.contours().count(), 1);
    }

    /// A contour pass that fails in a part leaves a path within the limit to one sweep of all of it. A
    /// path past the limit has only its parts.
    #[test]
    fn a_contour_pass_that_fails_in_a_part_is_degenerate_past_the_limit() {
        let bp = copies(&circle(5.0));
        let normalize = || normalize_bez_budgeted(&bp, FillRule::NonZero, MAX_SEGMENT_PAIRS).map(|c| area(&c));
        let swept = with_failing_passes(0..1, normalize).unwrap();
        assert!((swept - area(&at_once(&bp))).abs() < 1e-3, "{swept}");
        assert_eq!(with_failing_passes(0..usize::MAX, normalize), Err(PathOpsError::Degenerate));

        let square = craft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        let path = craft_geom::PathData::new(vec![square.subpaths[0].clone(); 1536]);
        assert_eq!(crate::try_normalize(&path, FillRule::NonZero), Err(PathOpsError::TooComplex));
        assert_eq!(with_failing_passes(0..1, || crate::try_normalize_in_parts(&path, FillRule::NonZero)), Err(PathOpsError::Degenerate));
    }

    /// Past the limit, a path is refused when the union of its parts is not its area, or when the
    /// sweeps of the parts pass the limit too.
    #[test]
    fn a_path_past_the_limit_that_parts_do_not_resolve_is_refused() {
        let refused = |bp: &BezPath, rule, cap| normalize_bez_in_parts(bp, rule, cap).err() == Some(PathOpsError::TooComplex);
        let bp = copies(&circle(5.0));
        let cap = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap() / 2;
        assert!(refused(&bp, FillRule::EvenOdd, cap));
        assert!(refused(&bp, FillRule::NonZero, bp.segments().count()));
        let mut canceled = bp;
        canceled.extend(Rect::new(-1.0, -20.0, 1.0, 20.0).to_path(0.1).reverse_subpaths().iter());
        assert!(refused(&canceled, FillRule::NonZero, cap));
    }

    /// Small shapes inside copies of a ring take little to unite, but every curve of theirs in the
    /// result is measured against the curves of every copy, which the limit holds for too.
    #[test]
    fn a_result_with_too_many_curves_over_those_of_the_path_is_refused() {
        // Four curves each, so the bounds of a ring's curves reach its middle and hold the small discs.
        let disc = |x: f64, y: f64, radius: f64| Circle::new((x, y), radius).to_path(0.1);
        let mut bp = BezPath::new();
        for _ in 0..64 {
            bp.extend(disc(0.0, 0.0, 100.0).iter());
            bp.extend(disc(0.0, 0.0, 90.0).reverse_subpaths().iter());
        }
        for i in 0..100 {
            bp.extend(disc(f64::from(i % 10) * 10.0 - 45.0, f64::from(i / 10) * 10.0 - 45.0, 1.0).iter());
        }
        let cap = 40_000;
        assert!(unite_within(&bp, eps_for([&bp]).unwrap(), cap).is_ok());
        assert_eq!(normalize_bez_in_parts(&bp, FillRule::NonZero, cap).err(), Some(PathOpsError::TooComplex));
    }
}

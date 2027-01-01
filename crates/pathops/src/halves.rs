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
use crate::thickness::hull_width;

/// The overlapping pairs of segments, past four for each segment, that are always swept at once.
const PAIRS_AT_ONCE: usize = 1 << 14;

/// The fewest parts of a path that is united in groups, and the fewest that each group gets when the
/// parts are halved more than once.
const FEWEST_PARTS: usize = 4;

/// Neighboring parts of no more path elements than this are swept together as they are, unless they
/// have more than [`PAIRS_PER_ELEMENT`].
const SWEPT_TOGETHER: usize = 256;

/// The most overlapping pairs of segments, for each path element, in neighboring parts that are swept
/// together as they are.
const PAIRS_PER_ELEMENT: usize = 8;

/// How many times at most larger sets of parts are halved into the groups that are united first, when
/// the path could also be swept at once.
const HALVINGS: usize = 4;

/// How many contours before a hole are looked through for the one around it.
const HOLE_REACH: usize = 256;

/// The most bounds and path elements looked at to find the slivers that lie together.
const MOST_COMPARED: usize = 1 << 20;

/// The contours of `bp` under the non-zero rule, swept with tolerance `eps`. `pairs` counts the
/// segments of `bp` whose bounds overlap, two by two. `None` when `bp` is better swept at once:
///
/// - few segments overlap;
/// - its contours can't be united a few at a time, as for [`unite_within`], except that areas wound the
///   other way than the rest count as covered when a strip of width `thinnest` holds each of them, and
///   those that lie together;
/// - that takes more than half of `pairs`. So a path that is swept at once after all takes at most about
///   half as much work again.
pub(crate) fn unite_in_halves(bp: &BezPath, eps: f64, pairs: usize, thinnest: f64) -> Option<Contours> {
    if pairs <= PAIRS_AT_ONCE.saturating_add(bp.segments().count().saturating_mul(4)) {
        return None;
    }
    Sweeps { eps, thinnest, halvings: HALVINGS, left: pairs / 2, winding: (0, 0), slivers: Vec::new() }.unite(bp).ok()
}

/// The contours of `bp` under the non-zero rule, united two groups at a time with tolerance `eps`. That
/// takes the most sweeps, and the fewest overlapping pairs of segments where the contours lie over each
/// other. [`PathOpsError::Degenerate`] when the sweep panics or a contour pass fails, and
/// [`PathOpsError::TooComplex`] when they can't be united that way:
///
/// - there are few contours;
/// - the winding of one part has another sign than that of another: the parts then cancel where they
///   overlap, so their union is not the area;
/// - the sweeps are given more than `most` overlapping pairs of segments in all.
pub(crate) fn unite_within(bp: &BezPath, eps: f64, most: usize) -> Result<Contours, PathOpsError> {
    Sweeps { eps, thinnest: 0.0, halvings: 1, left: most, winding: (0, 0), slivers: Vec::new() }.unite(bp)
}

/// The sweeps that unite the parts of one path.
struct Sweeps {
    /// Their tolerance.
    eps: f64,
    /// The strip width in which an area wound the other way must fit to count as covered.
    thinnest: f64,
    /// How many times at most sets of parts are halved into the groups that are united first.
    halvings: usize,
    /// The overlapping pairs of segments that they can still be given.
    left: usize,
    /// The lowest and highest winding of the parts so far.
    winding: (i32, i32),
    /// The areas wound the other way that count as covered, with bounds that hold all that the sweep
    /// joins them to.
    slivers: Vec<Outline>,
}

impl Sweeps {
    /// The contours of `bp`, united from its parts.
    fn unite(&mut self, bp: &BezPath) -> Result<Contours, PathOpsError> {
        let parts = parts(bp).ok_or(PathOpsError::TooComplex)?;
        if parts.len() < FEWEST_PARTS {
            return Err(PathOpsError::TooComplex);
        }
        let groups = self.groups(parts)?;
        if !fit_together(std::mem::take(&mut self.slivers), self.thinnest) {
            return Err(PathOpsError::TooComplex);
        }
        // The last sweep takes every contour, also those that nothing touches.
        self.sweep(joined(&groups)).map(|(contours, _)| contours)
    }

    /// The area inside `parts` of the path, neighbors united first. `None` when there is none.
    fn united(&mut self, parts: Vec<Part>) -> Result<Option<Part>, PathOpsError> {
        if let Some(together) = self.swept_together(&parts) {
            let (contours, (lo, hi)) = self.sweep(together)?;
            self.winding = one_way(self.winding.0.min(lo), self.winding.1.max(hi))?;
            return Ok(Part::new(outlines(&contours)));
        }
        let groups = self.groups(parts)?;
        // The sweep joins contours that lie within its tolerance of each other. Those of one group that
        // lie outside the bounds of the others are not swept again.
        let near: Vec<Rect> = groups.iter().map(|g| g.bounds.inflate(2.0 * self.eps, 2.0 * self.eps)).collect();
        let (mut meet, mut apart) = (BezPath::new(), vec![]);
        for (i, group) in groups.into_iter().enumerate() {
            for outline in group.outlines {
                if near.iter().enumerate().any(|(j, other)| j != i && outline.bounds.overlaps(*other)) {
                    meet.extend(outline.path.iter());
                } else {
                    apart.push(outline);
                }
            }
        }
        apart.extend(outlines(&self.sweep(meet)?.0));
        Ok(Part::new(apart))
    }

    /// All of `parts` as one path, unless some of them are better united before the rest.
    fn swept_together(&self, parts: &[Part]) -> Option<BezPath> {
        if parts.len() < 2 {
            return Some(joined(parts));
        }
        let elements: usize = parts.iter().flat_map(|p| &p.outlines).map(|o| o.path.elements().len()).sum();
        if self.halvings < 2 || elements > SWEPT_TOGETHER {
            return None;
        }
        let together = joined(parts);
        pairs_within([&together], elements * PAIRS_PER_ELEMENT).map(|_| together)
    }

    /// The areas inside the groups that `parts` are halved into, without the empty ones. They are halved
    /// once, or up to [`halvings`](Self::halvings) times when each group then has [`FEWEST_PARTS`] or more.
    /// Groups of one part each would leave all of their overlapping pairs to the sweep of the groups.
    fn groups(&mut self, parts: Vec<Part>) -> Result<Vec<Part>, PathOpsError> {
        let most = (parts.len() / FEWEST_PARTS).checked_ilog2().unwrap_or(0) as usize;
        let mut groups = vec![parts];
        for _ in 0..self.halvings.min(most).max(1) {
            groups = groups.into_iter().flat_map(halves).filter(|g| !g.is_empty()).collect();
        }
        let united: Result<Vec<_>, _> = groups.into_iter().map(|g| self.united(g)).collect();
        Ok(united?.into_iter().flatten().collect())
    }

    /// The non-zero contours of `bp`, and the lowest and highest winding in it. When both signs occur, one
    /// whose areas are all [slivers](Self::cover_slivers) counts as 0. [`PathOpsError::TooComplex`] when
    /// both signs remain or when too few pairs of segments are [`left`](Self::left), and
    /// [`PathOpsError::Degenerate`] for a panic in the sweep or a failed contour pass.
    fn sweep(&mut self, mut bp: BezPath) -> Result<(Contours, (i32, i32)), PathOpsError> {
        snap_horizontals(&mut [&mut bp], self.eps);
        self.left -= pairs_within([&bp], self.left).ok_or(PathOpsError::TooComplex)?;
        sweep_path(&bp, self.eps, |top| {
            let contours = contours_of(top, |w| *w != 0)?;
            let (mut lo, mut hi) = winding_range(top, |w| *w);
            if lo < 0 && hi > 0 && self.thinnest > 0.0 {
                if self.cover_slivers(&contours_of(top, |w| *w < 0)?) {
                    lo = 0;
                } else if self.cover_slivers(&contours_of(top, |w| *w > 0)?) {
                    hi = 0;
                }
            }
            one_way(lo, hi).map(|winding| (contours, winding))
        })?
    }

    /// Whether a strip of width [`Self::thinnest`] holds each of `contours`. They are added to
    /// [`Self::slivers`] then.
    fn cover_slivers(&mut self, contours: &Contours) -> bool {
        let thin = contours.contours().all(|c| hull_width(&c.path) <= self.thinnest);
        if thin {
            let reach = 2.0 * self.eps;
            let sliver = |o: Outline| Outline { bounds: o.bounds.inflate(reach, reach), ..o };
            self.slivers.extend(outlines(contours).into_iter().map(sliver));
        }
        thin
    }
}

/// Whether a strip of this width also holds all of `slivers` that lie together, by their bounds. No as
/// well when finding out takes more than [`MOST_COMPARED`].
fn fit_together(mut slivers: Vec<Outline>, width: f64) -> bool {
    slivers.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let mut open: Vec<Outline> = vec![];
    let mut compared = 0;
    for mut sliver in slivers {
        open.retain(|o| o.bounds.x1 >= sliver.bounds.x0);
        compared += open.len();
        while let Some(i) = open.iter().position(|o| o.bounds.overlaps(sliver.bounds)) {
            let other = open.swap_remove(i);
            sliver.path.extend(other.path.iter());
            sliver.bounds = sliver.bounds.union(other.bounds);
            compared += open.len() + sliver.path.elements().len();
            if compared > MOST_COMPARED || hull_width(&sliver.path) > width {
                return false;
            }
        }
        if compared > MOST_COMPARED {
            return false;
        }
        open.push(sliver);
    }
    true
}

/// The lowest and the highest winding, unless they have different signs.
fn one_way(lo: i32, hi: i32) -> Result<(i32, i32), PathOpsError> {
    if lo < 0 && hi > 0 { Err(PathOpsError::TooComplex) } else { Ok((lo, hi)) }
}

/// One contour of an area, or one of the path with its holes, with its bounds.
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

/// The outlines of all `parts` as one path.
fn joined(parts: &[Part]) -> BezPath {
    parts.iter().flat_map(|p| &p.outlines).flat_map(|o| o.path.iter()).collect()
}

/// `parts` in two halves, split across the longer side of their bounds: neighbors stay together, so
/// more of what they cover is gone before the halves meet.
fn halves(mut parts: Vec<Part>) -> [Vec<Part>; 2] {
    let bounds = parts.iter().map(|p| p.bounds).reduce(|a, b| a.union(b)).unwrap_or_default();
    if bounds.width() >= bounds.height() {
        parts.sort_by(|a, b| a.bounds.center().x.total_cmp(&b.bounds.center().x));
    } else {
        parts.sort_by(|a, b| a.bounds.center().y.total_cmp(&b.bounds.center().y));
    }
    let second = parts.split_off(parts.len() / 2);
    [parts, second]
}

/// The contours of `bp` in parts that can be swept apart: each contour that turns the way the first
/// one does, with its holes. A contour that turns the other way is taken as a hole of the last one
/// before it, of [`HOLE_REACH`], whose bounds hold it, or else of the one just before it. When it
/// lies outside that one, the part has both signs of winding, which [`unite_within`] refuses.
fn parts(bp: &BezPath) -> Option<Vec<Part>> {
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
    // Contours may also have been added to a part that lie outside its first one.
    let part = |(path, _): (BezPath, Rect)| Part::new(vec![Outline { bounds: path.bounding_box(), path }]);
    Some(parts.into_iter().filter_map(part).collect())
}

#[cfg(test)]
mod tests {
    use craft_geom::FillRule;
    use kurbo::{Affine, Circle};

    use super::*;
    use crate::boolean::{
        DEFAULT_PRECISION, MOST_SWEPT, SWEEPS, eps_for, normalize_bez, normalize_bez_budgeted, normalize_bez_in_parts, normalize_stroke_outline,
        with_failing_passes,
    };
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
        circle_of(32, radius)
    }

    /// A circle about the origin made of this many `curves`.
    fn circle_of(curves: i32, radius: f64) -> BezPath {
        let mut bp = BezPath::new();
        let turn = std::f64::consts::TAU / f64::from(curves);
        let arc = kurbo::Arc::new((0.0, 0.0), (radius, radius), 0.0, turn, 0.0);
        for i in 0..curves {
            let turned = Affine::rotate(turn * f64::from(i));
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
        let eps = eps_for([bp]).unwrap();
        let mut bp = bp.clone();
        snap_horizontals(&mut [&mut bp], eps);
        sweep_path(&bp, eps, |top| contours_of(top, |w| *w != 0)).unwrap().unwrap()
    }

    /// `bp` united in halves, when that is what [`unite_in_halves`] does with it.
    fn in_halves(bp: &BezPath, pairs: usize) -> Option<Contours> {
        unite_in_halves(bp, eps_for([bp]).unwrap(), pairs, 0.0)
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

    /// A few contours that lie over each other are united in groups of several. Groups of one contour each
    /// would leave every overlapping pair to the last sweep, and the sweeps are given half of the pairs.
    #[test]
    fn a_few_equal_contours_are_united_in_groups() {
        let one = circle_of(128, 5.0);
        for n in [12, 16, 20, 24] {
            let bp: BezPath = (0..n).flat_map(|_| one.iter()).collect();
            let pairs = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap();
            let united = in_halves(&bp, pairs).unwrap_or_else(|| panic!("{n} circles are swept at once"));
            assert_eq!(united.contours().count(), 1, "{n} circles");
            assert!((area(&united) - signed_area(&one).abs()).abs() < 1e-3, "{} for {n} circles", area(&united));
        }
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

    /// An arm that starts among the copies on the left crosses its own edges just before its end, which
    /// is so wound the other way, and ends over a bar beside the copies on the right. A stroke covers the
    /// end too. As long as it is a sliver, the contours of a stroke outline are united a few at a time
    /// and the bar stays whole. A fill has a hole there.
    #[test]
    fn a_sliver_wound_back_does_not_keep_a_stroke_outline_from_being_united() {
        let outline = |width: f64| {
            let mut bp = copies(&circle(5.0));
            bp.extend((Affine::translate((30.0, 0.0)) * copies(&circle(5.0))).iter());
            bp.extend(Rect::new(19.0, -1.0, 21.0, 1.0).to_path(0.1).iter());
            bp.move_to((0.0, -1.0));
            bp.line_to((20.0, width / 2.0));
            bp.line_to((20.0, -width / 2.0));
            bp.line_to((0.0, 1.0));
            bp.close_path();
            bp
        };
        let swept = |normalize: &dyn Fn() -> Result<Contours, PathOpsError>| {
            MOST_SWEPT.with(|n| n.set(0));
            (normalize().unwrap().contours().count(), MOST_SWEPT.with(std::cell::Cell::get))
        };
        let both = |bp: &BezPath| (swept(&|| normalize_stroke_outline(bp)), swept(&|| normalize_bez(bp, FillRule::NonZero)));
        // The triangular end fits in a strip narrower than twice the simplification tolerance.
        let bp = outline(0.015);
        let all = bp.segments().count();
        let ((stroke, most), fill) = both(&bp);
        assert!(most < all / 2, "a sweep of {most} of {all} segments");
        assert_eq!((stroke, fill), (2, (3, all)));
        // The wider end leaves a gap in the bar.
        assert_eq!(both(&outline(0.04)), ((3, all), (3, all)));
    }

    /// A lobe wound the other way, a point wide, lies over a bar in another group. It has so long a tail
    /// that its mean width is that of a sliver. The outline is swept at once, which leaves its gap.
    #[test]
    fn a_wide_lobe_on_a_thin_tail_keeps_its_gap() {
        let mut bp = BezPath::new();
        for x in [150.0, 300.0] {
            for _ in 0..2 * COPIES {
                bp.extend(Rect::new(x, 5.0, x + 5.0, 10.0).to_path(0.1).iter());
            }
        }
        bp.extend(Rect::new(198.0, -1.0, 202.0, 1.0).to_path(0.1).iter());
        bp.extend(Rect::new(-2.0, -1.0, -1.0, 1.0).to_path(0.1).iter());
        // The tail starts on the left and the lobe overlaps the bar in a different group.
        let mut lobe = BezPath::new();
        lobe.move_to((0.0, -0.002));
        for point in [(199.0, -0.002), (199.0, -0.5), (200.0, -0.5), (200.0, 0.5), (199.0, 0.5), (199.0, 0.002), (0.0, 0.002)] {
            lobe.line_to(point);
        }
        lobe.close_path();
        assert!(2.0 * signed_area(&lobe).abs() / lobe.perimeter(1e-6) < DEFAULT_PRECISION);
        bp.extend(lobe.reverse_subpaths().iter());

        MOST_SWEPT.with(|n| n.set(0));
        let outline = normalize_stroke_outline(&bp).unwrap();
        assert_eq!(MOST_SWEPT.with(std::cell::Cell::get), bp.segments().count());
        assert!((area(&outline) - area(&at_once(&bp))).abs() < 1e-6);
    }

    /// Two slivers from different groups lie beside each other over a bar. One strip has to hold them both,
    /// or else the outline is swept at once, which leaves their gap in the bar.
    #[test]
    fn slivers_that_lie_together_share_a_strip() {
        let mut art = BezPath::new();
        for x in [150.0, 180.0, 300.0] {
            for _ in 0..2 * COPIES {
                art.extend(Rect::new(x, 5.0, x + 5.0, 10.0).to_path(0.1).iter());
            }
        }
        art.extend(Rect::new(198.0, -1.0, 202.0, 1.0).to_path(0.1).iter());
        for (width, at_once_too) in [(0.75 * DEFAULT_PRECISION, false), (1.5 * DEFAULT_PRECISION, true)] {
            let mut bp = art.clone();
            for (start, low, high) in [(0.0, -width, 0.0), (120.0, 0.0, width)] {
                bp.extend(Rect::new(start - 2.0, -1.0, start - 1.0, 1.0).to_path(0.1).iter());
                let sliver = Rect::new(start, low, 200.0, high).to_path(0.1);
                assert!(hull_width(&sliver) < 2.0 * DEFAULT_PRECISION);
                bp.extend(sliver.reverse_subpaths().iter());
            }
            MOST_SWEPT.with(|n| n.set(0));
            let outline = normalize_stroke_outline(&bp).unwrap();
            let (most, all) = (MOST_SWEPT.with(std::cell::Cell::get), bp.segments().count());
            assert_eq!(most == all, at_once_too, "a sweep of {most} of {all} segments for slivers {width} wide");
            let gap = area(&outline) - area(&at_once(&bp));
            assert_eq!(gap.abs() < 1e-6, at_once_too, "{gap} for slivers {width} wide");
        }
    }

    /// Slivers above each other are all open at once, so each is compared with all before it.
    #[test]
    fn slivers_above_each_other_are_compared_up_to_a_limit() {
        let above_each_other = |n: usize| -> Vec<Outline> {
            let bounds = (0..n).map(|i| i as f64).map(|y| Rect::new(0.0, y, 5.0, y + 0.01));
            bounds.map(|bounds| Outline { path: bounds.to_path(0.1), bounds }).collect()
        };
        assert!(fit_together(above_each_other(64), 0.02));
        assert!(!fit_together(above_each_other(4096), 0.02));
    }

    /// Small contours are swept together with their neighbors, so there are far fewer sweeps than contours.
    #[test]
    fn small_neighbors_share_a_sweep() {
        let many = 500;
        let bp: BezPath = (0..many).map(|i| f64::from(i) * 0.1).flat_map(|at| Rect::new(at, at, at + 5.0, at + 5.0).to_path(0.1)).collect();
        let pairs = pairs_within([&bp], MAX_SEGMENT_PAIRS).unwrap();
        assert!(in_halves(&bp, pairs).is_some(), "the groups take more than half of the {pairs} pairs");
        SWEEPS.with(|n| n.set(0));
        let c = normalize_bez(&bp, FillRule::NonZero).unwrap();
        let sweeps = SWEEPS.with(std::cell::Cell::get);
        assert!(sweeps > 1 && sweeps < many as usize / 10, "{sweeps} sweeps of {many} squares");
        assert!((area(&c) - area(&at_once(&bp))).abs() < 1e-3);
    }

    /// Equal squares are few path elements with many pairs of segments. Neighbors among them are not
    /// swept together, which would take every pair of them.
    #[test]
    fn neighbors_with_many_pairs_are_halved_too() {
        let (groups, each) = (1 << HALVINGS, 32);
        let squares = |n: usize| -> BezPath { (0..n).flat_map(|_| Rect::new(0.0, 0.0, 5.0, 5.0).to_path(0.1)).collect() };
        let neighbors = squares(each);
        assert!(neighbors.elements().len() <= SWEPT_TOGETHER);
        let together = groups * pairs_within([&neighbors], MAX_SEGMENT_PAIRS).unwrap();
        let mut sweeps = Sweeps { eps: 1e-9, thinnest: 0.0, halvings: HALVINGS, left: MAX_SEGMENT_PAIRS, winding: (0, 0), slivers: Vec::new() };
        let united = sweeps.unite(&squares(groups * each)).unwrap();
        assert_eq!((united.contours().count(), area(&united)), (1, 25.0));
        let used = MAX_SEGMENT_PAIRS - sweeps.left;
        assert!(used < together / 2, "{used} pairs, {together} in sweeps of {each} squares");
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

    /// A sweep of many equal contours has more pairs than many sweeps of two. Past the limit of one
    /// sweep, they are united two at a time.
    #[test]
    fn equal_contours_past_the_limit_are_united_two_at_a_time() {
        let (many, square) = (1024, Rect::new(0.0, 0.0, 5.0, 5.0));
        let bp: BezPath = (0..many).flat_map(|_| square.to_path(0.1)).collect();
        let two: BezPath = [square; 2].iter().flat_map(|s| s.to_path(0.1)).collect();
        let pairs = |bp: &BezPath| pairs_within([bp], MAX_SEGMENT_PAIRS).unwrap();
        // What each square takes alone, and each of two after that.
        let cap = many * (pairs(&square.to_path(0.1)) + pairs(&two)) + pairs(&two);
        SWEEPS.with(|n| n.set(0));
        let united = normalize_bez_in_parts(&bp, FillRule::NonZero, cap).unwrap();
        assert_eq!((united.contours().count(), area(&united)), (1, square.area()));
        let sweeps = SWEEPS.with(std::cell::Cell::get);
        assert!(sweeps > many, "{sweeps} sweeps of {many} squares");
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

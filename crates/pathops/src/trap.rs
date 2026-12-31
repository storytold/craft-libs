//! The geometry of a trap (Pathfinder › Trap): the thin strip where one colour is spread into the
//! area of an adjoining colour, so a slight misregistration on press leaves no paper gap between
//! them. See `vectorcraft_effects::trap` for which colour spreads and how the strip is painted.

use craft_geom::{FillRule, PathData};
use kurbo::Affine;

use crate::PathOpsError;
use crate::boolean::{BoolOp, DEFAULT_PRECISION, try_boolean, try_normalize};
use crate::offset::{Cap, Join, outline_stroke_or_refusal};

/// Largest trap width, in points, as the public Trap options allow (0.01–5000 pt).
pub const TRAP_MAX_WIDTH: f64 = 5000.0;
/// Smallest trap width, in points.
pub const TRAP_MIN_WIDTH: f64 = 0.01;
/// Height/Width range (horizontal edges' trap as a fraction of vertical edges').
pub const TRAP_HEIGHT_WIDTH_RANGE: (f64, f64) = (0.01, 10.0);

/// Does every anchor and handle of `p` have finite coordinates?
fn finite(p: &PathData) -> bool {
    p.subpaths.iter().flat_map(|sp| sp.anchors.iter()).all(|a| [a.p, a.h_in, a.h_out].iter().all(|q| q.x.is_finite() && q.y.is_finite()))
}

/// The strip of `into` (with `into_rule`) within `width` of the edge of `spread` (with
/// `spread_rule`): where `spread`'s colour reaches when it grows by `width` across vertical edges
/// and by `width × height_width` across horizontal edges. Where the shapes overlap, the strip
/// also covers the overlap, so callers pass areas that don't overlap (the visible parts of two
/// objects). `precision` is the refit tolerance of the boolean that cuts the strip, in points.
///
/// Empty when the shapes don't come within `width` of each other, when either is empty or has a
/// coordinate that isn't finite, or when `width` or `height_width` isn't a finite positive number.
/// `width` is capped at [`TRAP_MAX_WIDTH`] and `height_width` at [`TRAP_HEIGHT_WIDTH_RANGE`].
///
/// Also empty when the shapes are too complex to combine; [`try_trap_band`] tells that apart from
/// shapes that need no trap.
pub fn trap_band(
    spread: &PathData,
    spread_rule: FillRule,
    into: &PathData,
    into_rule: FillRule,
    width: f64,
    height_width: f64,
    precision: f64,
) -> PathData {
    try_trap_band(spread, spread_rule, into, into_rule, width, height_width, precision).unwrap_or_default()
}

/// [`trap_band`], or why the strip could not be made: [`PathOpsError::NonFinite`] when `width`,
/// `height_width` or a coordinate isn't finite, and the error of the operation that failed when
/// `spread` cannot be resolved, the outline of its edge cannot be swept, or the strip cannot be cut.
///
/// With finite sizes, the function returns an empty path before checking coordinates if `width` or
/// `height_width` is zero or less or either shape is empty. It also returns an empty path if the
/// bounds are farther apart than `width` across or `width × height_width` down, using the limits
/// below. The sweeps can find no strip if the shapes are too far apart, either shape fills no
/// area, the parts of `spread` that adjoin `into` are thinner than [`DEFAULT_PRECISION`], or the
/// strip is thinner than `precision`.
///
/// A positive `width` counts as at least [`TRAP_MIN_WIDTH`] and at most [`TRAP_MAX_WIDTH`], and
/// `height_width` is held to [`TRAP_HEIGHT_WIDTH_RANGE`]. A `precision` that isn't a finite positive
/// number stands for [`DEFAULT_PRECISION`], and one above 10 for 10.
pub fn try_trap_band(
    spread: &PathData,
    spread_rule: FillRule,
    into: &PathData,
    into_rule: FillRule,
    width: f64,
    height_width: f64,
    precision: f64,
) -> Result<PathData, PathOpsError> {
    if !(width.is_finite() && height_width.is_finite()) {
        return Err(PathOpsError::NonFinite);
    }
    if width <= 0.0 || height_width <= 0.0 || spread.is_empty() || into.is_empty() {
        return Ok(PathData::default());
    }
    if !finite(spread) || !finite(into) {
        return Err(PathOpsError::NonFinite);
    }
    let w = width.clamp(TRAP_MIN_WIDTH, TRAP_MAX_WIDTH);
    let r = height_width.clamp(TRAP_HEIGHT_WIDTH_RANGE.0, TRAP_HEIGHT_WIDTH_RANGE.1);
    let precision = if precision.is_finite() && precision > 0.0 { precision.min(10.0) } else { DEFAULT_PRECISION };
    // Quick reject: bounds farther apart than the trap reaches. An empty shape has no bounds.
    let (Some(sb), Some(ib)) = (spread.bounds(), into.bounds()) else { return Ok(PathData::default()) };
    let reach = sb.inflate(w, w * r);
    if reach.x1 < ib.x0 || ib.x1 < reach.x0 || reach.y1 < ib.y0 || ib.y1 < reach.y0 {
        return Ok(PathData::default());
    }
    // Grow uniformly in a space squashed vertically by `r`, then stretch back: horizontal edges'
    // strip comes out `r` times as tall as vertical edges' is wide.
    let outline = try_normalize(spread, spread_rule)?;
    let squash = Affine::scale_non_uniform(1.0, 1.0 / r);
    let ring = outline_stroke_or_refusal(&outline.transformed(squash), 2.0 * w, Cap::Butt, Join::Miter, 4.0)?;
    if ring.is_empty() {
        return Ok(PathData::default());
    }
    let ring = ring.transformed(Affine::scale_non_uniform(1.0, r));
    try_boolean(&ring, FillRule::NonZero, into, into_rule, BoolOp::Intersect, precision)
}

#[cfg(test)]
mod tests {
    use craft_geom::Rect;
    use craft_geom::shapes::rectangle;

    use super::*;

    fn bounds(p: &PathData) -> Rect {
        p.bounds().unwrap_or_default()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn abutting_rectangles_trap_along_their_shared_edge() {
        let light = rectangle(Rect::new(0.0, 0.0, 50.0, 40.0));
        let dark = rectangle(Rect::new(50.0, 0.0, 100.0, 40.0));
        let band = trap_band(&light, FillRule::NonZero, &dark, FillRule::NonZero, 2.0, 1.0, 0.01);
        let b = bounds(&band);
        assert!(near(b.x0, 50.0) && near(b.x1, 52.0) && near(b.y0, 0.0) && near(b.y1, 40.0), "{b:?}");
        assert!(near(crate::area(&band, FillRule::NonZero), 80.0));
    }

    #[test]
    fn height_width_scales_the_trap_on_horizontal_edges() {
        let light = rectangle(Rect::new(0.0, 0.0, 40.0, 50.0));
        let dark = rectangle(Rect::new(0.0, 50.0, 40.0, 100.0));
        let band = trap_band(&light, FillRule::NonZero, &dark, FillRule::NonZero, 2.0, 2.0, 0.01);
        let b = bounds(&band);
        assert!(near(b.y0, 50.0) && near(b.y1, 54.0), "a horizontal edge's trap is twice the width: {b:?}");
    }

    #[test]
    fn far_apart_shapes_and_bad_numbers_give_nothing() {
        let a = rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        let b = rectangle(Rect::new(30.0, 0.0, 40.0, 10.0));
        assert!(trap_band(&a, FillRule::NonZero, &b, FillRule::NonZero, 2.0, 1.0, 0.01).is_empty());
        let c = rectangle(Rect::new(10.0, 0.0, 20.0, 10.0));
        for (w, r) in [(f64::NAN, 1.0), (f64::INFINITY, 1.0), (-1.0, 1.0), (0.0, 1.0), (1.0, f64::NAN), (1.0, 0.0)] {
            assert!(trap_band(&a, FillRule::NonZero, &c, FillRule::NonZero, w, r, 0.01).is_empty(), "{w} {r}");
        }
        let mut bad = a.clone();
        bad.subpaths[0].anchors[0].p.x = f64::NAN;
        assert!(trap_band(&bad, FillRule::NonZero, &c, FillRule::NonZero, 1.0, 1.0, 0.01).is_empty());
    }

    #[test]
    fn a_huge_width_is_capped_and_stays_inside_the_darker_shape() {
        let a = rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        let c = rectangle(Rect::new(10.0, 0.0, 20.0, 10.0));
        let band = trap_band(&a, FillRule::NonZero, &c, FillRule::NonZero, 1e300, 1e300, f64::NAN);
        let b = bounds(&band);
        assert!(near(b.x0, 10.0) && near(b.x1, 20.0), "the whole darker square at most: {b:?}");
    }

    /// `count` thin bars side by side from x = 0, each 550 high and none touching another.
    fn upright_bars(count: u32) -> PathData {
        let bar = |i: u32| rectangle(Rect::new(f64::from(i) * 0.5, 0.0, f64::from(i) * 0.5 + 0.25, 550.0)).subpaths;
        PathData::new((0..count).flat_map(bar).collect())
    }

    /// Bars crossed by bars, with more crossings than a sweep accepts.
    fn too_many_crossings() -> PathData {
        let across = |i: u32| rectangle(Rect::new(0.0, f64::from(i) * 0.5, 550.0, f64::from(i) * 0.5 + 0.25)).subpaths;
        let mut path = upright_bars(1100);
        path.subpaths.extend((0..1100).flat_map(across));
        path
    }

    #[test]
    fn a_band_that_cannot_be_made_is_an_error_at_every_step() {
        let refused = |spread: &PathData, into: &PathData, width: f64| {
            let band = try_trap_band(spread, FillRule::NonZero, into, FillRule::NonZero, width, 1.0, 0.01);
            assert!(trap_band(spread, FillRule::NonZero, into, FillRule::NonZero, width, 1.0, 0.01).is_empty());
            band.err()
        };
        let neighbor = rectangle(Rect::new(-10.0, 0.0, 0.0, 550.0));
        assert_eq!(refused(&too_many_crossings(), &neighbor, 2.0), Some(PathOpsError::TooComplex), "resolving the lighter shape");
        assert_eq!(refused(&neighbor, &too_many_crossings(), 2.0), Some(PathOpsError::TooComplex), "cutting the band");
        // The bars themselves resolve; only the outlines around them, each wider than the row, overlap too often.
        let bars = upright_bars(2000);
        assert!(try_normalize(&bars, FillRule::NonZero).is_ok_and(|p| p.subpaths.len() == 2000));
        assert_eq!(refused(&bars, &neighbor, 1000.0), Some(PathOpsError::TooComplex), "outlining the edge");
    }

    #[test]
    fn a_row_of_bars_whose_outline_is_swept_turned_traps_at_its_last_bar() {
        let bars = upright_bars(600);
        let into = rectangle(Rect::new(299.75, 0.0, 320.0, 550.0));
        let turns = || crate::sweep_axis::TURNS.with(std::cell::Cell::get);
        let before = turns();
        let band = try_trap_band(&bars, FillRule::NonZero, &into, FillRule::NonZero, 0.1, 1.0, 0.01).unwrap();
        assert!(turns() > before, "the outline of the bars is swept turned");
        let b = bounds(&band);
        assert!(near(b.x0, 299.75) && near(b.x1, 299.85) && near(b.y0, 0.0) && near(b.y1, 550.0), "{b:?}");
    }

    #[test]
    fn a_shape_without_area_needs_no_trap_whatever_it_adjoins() {
        // Two equal contours cancel under the even-odd rule, so no strip is cut from the other shape.
        let mut twice = rectangle(Rect::new(-10.0, 0.0, 0.0, 550.0));
        twice.subpaths.extend(twice.subpaths.clone());
        let band = try_trap_band(&twice, FillRule::EvenOdd, &too_many_crossings(), FillRule::NonZero, 2.0, 1.0, 0.01);
        assert_eq!(band, Ok(PathData::default()));
    }

    #[test]
    fn no_trap_and_a_number_that_is_not_finite_are_told_apart() {
        let a = rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        let c = rectangle(Rect::new(10.0, 0.0, 20.0, 10.0));
        let far = rectangle(Rect::new(30.0, 0.0, 40.0, 10.0));
        let band = |spread: &PathData, into: &PathData, w: f64, r: f64| try_trap_band(spread, FillRule::NonZero, into, FillRule::NonZero, w, r, 0.01);
        assert!(band(&a, &c, 1.0, 1.0).is_ok_and(|b| near(crate::area(&b, FillRule::NonZero), 10.0)));
        let none = PathData::default();
        for (spread, into, w, r) in [(&a, &far, 1.0, 1.0), (&none, &c, 1.0, 1.0), (&a, &none, 1.0, 1.0), (&a, &c, 0.0, 1.0), (&a, &c, 1.0, -1.0)] {
            assert_eq!(band(spread, into, w, r), Ok(PathData::default()), "{w} {r}");
        }
        let mut bad = a.clone();
        bad.subpaths[0].anchors[0].p.x = f64::NAN;
        assert_eq!(band(&bad, &none, 1.0, 1.0), Ok(PathData::default()), "an empty shape needs no trap");
        for (spread, into, w, r) in [(&a, &c, f64::NAN, 1.0), (&a, &c, 1.0, f64::INFINITY), (&bad, &c, 1.0, 1.0), (&a, &bad, 1.0, 1.0)] {
            assert_eq!(band(spread, into, w, r), Err(PathOpsError::NonFinite), "{w} {r}");
        }
    }
}

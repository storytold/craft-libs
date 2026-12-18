//! [`try_outline_stroke`]: Outline Stroke, with a refusal told apart from an empty result.

use craft_geom::{PathData, Point, SubPath};
use craft_pathops::*;

fn poly(pts: &[(f64, f64)], closed: bool) -> PathData {
    PathData::single(SubPath::polyline(&pts.iter().map(|&(x, y)| Point::new(x, y)).collect::<Vec<_>>(), closed))
}

fn zigzag(n: u32) -> PathData {
    let pts: Vec<(f64, f64)> = (0..=n).map(|i| (f64::from(i) * 3.0, if i % 2 == 0 { 0.0 } else { 7.0 })).collect();
    poly(&pts, false)
}

/// An open star of 2,001 points whose every edge crosses most of the others: its stroke's outline
/// crosses itself millions of times.
fn open_star() -> PathData {
    let n = 2001_u32;
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from((1000 * i) % n) / f64::from(n);
            (5000.0 + 5000.0 * a.cos(), 5000.0 + 5000.0 * a.sin())
        })
        .collect();
    poly(&pts, false)
}

/// A coordinate or a width that is not a number is an error, where Outline Stroke gives nothing.
#[test]
fn a_coordinate_or_width_that_is_not_a_number_is_an_error() {
    let mut bad = zigzag(4);
    bad.subpaths[0].anchors[2].p.y = f64::NAN;
    assert!(outline_stroke(&bad, 2.0, Cap::Butt, Join::Miter, 4.0).is_empty());
    assert_eq!(try_outline_stroke(&bad, 2.0, Cap::Butt, Join::Miter, 4.0), Err(PathOpsError::NonFinite));
    assert_eq!(try_outline_stroke(&zigzag(4), f64::NAN, Cap::Butt, Join::Miter, 4.0), Err(PathOpsError::NonFinite));
}

/// A stroke past the limits is refused, where Outline Stroke gives nothing.
#[test]
fn a_stroke_past_the_limits_is_refused() {
    let star = open_star();
    let low = Limits::default().with_sweep_work(2_000_000);
    let (plain, checked) = with_limits(low, || {
        (outline_stroke(&star, 500.0, Cap::Butt, Join::Miter, 4.0), try_outline_stroke(&star, 500.0, Cap::Butt, Join::Miter, 4.0))
    });
    assert!(plain.is_empty());
    assert_eq!(checked, Err(PathOpsError::TooComplex));
    let few = Limits::default().with_elements(100);
    assert_eq!(with_limits(few, || try_outline_stroke(&zigzag(200), 2.0, Cap::Butt, Join::Miter, 4.0)), Err(PathOpsError::TooComplex), "the spine");
    assert_eq!(with_limits(few, || try_outline_stroke(&zigzag(40), 2.0, Cap::Round, Join::Round, 4.0)), Err(PathOpsError::TooComplex), "the outline");
}

/// Within the limits it gives what Outline Stroke gives, and nothing for no width or no path.
#[test]
fn within_the_limits_it_gives_what_outline_stroke_gives() {
    let half_circle = PathData::from_bezpath(&kurbo::BezPath::from_svg("M10 0 C10 5.5 5.5 10 0 10 C-5.5 10 -10 5.5 -10 0").unwrap());
    for path in [zigzag(10), half_circle, poly(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], true)] {
        for (cap, join) in [(Cap::Butt, Join::Miter), (Cap::Round, Join::Round), (Cap::Square, Join::Bevel)] {
            assert_eq!(try_outline_stroke(&path, 2.0, cap, join, 4.0).unwrap(), outline_stroke(&path, 2.0, cap, join, 4.0), "{cap:?} {join:?}");
        }
    }
    assert_eq!(try_outline_stroke(&zigzag(4), 0.0, Cap::Butt, Join::Miter, 4.0), Ok(PathData::default()));
    assert_eq!(try_outline_stroke(&PathData::default(), 2.0, Cap::Butt, Join::Miter, 4.0), Ok(PathData::default()));
}

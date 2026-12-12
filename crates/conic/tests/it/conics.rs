//! Implicit conics: ellipse round trips and pencil members.

use crate::close;
use craft_conic::{Conic, Ellipse, Vec2};

/// The conic of an ellipse vanishes on it, is an ellipse, and converts back to the same centre,
/// axes and direction.
#[test]
fn an_ellipse_survives_the_round_trip_through_its_conic() {
    let e = Ellipse::full(Vec2::new(12.0, -3.0), Vec2::new(3.0, 4.0), 0.3);
    let q = Conic::from_ellipse(&e).unwrap();
    assert!(q.discriminant() < 0.0 && q.det().abs() > 1e-12);
    for i in 0..16 {
        assert!(q.eval(e.at_param(i as f64 * 0.4)).abs() < 1e-9);
    }
    let back = q.to_ellipse().unwrap();
    assert!(close(back.center, e.center, 1e-9));
    assert!((back.major.len() - e.major.len()).abs() < 1e-9 && (back.ratio - e.ratio).abs() < 1e-9);
    assert!(back.major.cross(e.major).abs() < 1e-9 * back.major.len() * e.major.len());
}

/// A pencil member of two concentric circles is the concentric circle in between, and a line
/// pair is degenerate, so it is not an ellipse.
#[test]
fn pencil_members_and_line_pairs_classify_as_expected() {
    let c1 = Conic::from_circle(Vec2::ZERO, 1.0).unwrap();
    let c3 = Conic::from_circle(Vec2::ZERO, 3.0).unwrap();
    let mid = c1.add_scaled(&c3, 1.0).to_ellipse().unwrap();
    assert!(close(mid.center, Vec2::ZERO, 1e-12) && (mid.major.len() - 5f64.sqrt()).abs() < 1e-12);
    let lines = Conic::from_line_pair(Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 2.0), Vec2::new(2.0, 0.0));
    assert!(lines.det().abs() < 1e-12 && lines.to_ellipse().is_none());
}

/// A circle too small for its world-coordinate equation to hold its radius has no conic, instead
/// of a point conic at its centre; a small circle near the origin keeps its radius through `to_ellipse`.
#[test]
fn a_circle_keeps_its_radius_or_has_no_conic() {
    assert!(Conic::from_circle(Vec2::new(1e7, 0.0), 0.0625).is_none());
    let small = Conic::from_circle(Vec2::ZERO, 1e-8).unwrap().to_ellipse().unwrap();
    assert!((small.major.len() - 1e-8).abs() < 1e-14, "{small:?}");
}

/// A very flat but real ellipse (ratio 1e-7) survives the round trip through its conic.
#[test]
fn a_very_flat_ellipse_survives_the_round_trip() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(1e7, 0.0), 1e-7);
    let back = Conic::from_ellipse(&e).unwrap().to_ellipse().unwrap();
    assert!((back.major.len() / e.major.len() - 1.0).abs() < 1e-6 && (back.ratio / e.ratio - 1.0).abs() < 1e-6, "{back:?}");
}

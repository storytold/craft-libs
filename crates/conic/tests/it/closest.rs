//! The closest point on an ellipse or elliptical arc.

use crate::{Rng, budget, close};
use craft_conic::{Ellipse, Vec2, ellipse_arc_closest_param, ellipse_closest_param, on_ellipse_arc};
use std::f64::consts::TAU;

/// Reference distance from `p` to the curve by dense sampling.
fn sampled_distance(e: &Ellipse, p: Vec2) -> f64 {
    let n = 40_000;
    let sweep = e.sweep();
    (0..=n).map(|i| e.at_param(e.start + sweep * i as f64 / n as f64).dist(p)).fold(f64::INFINITY, f64::min)
}

/// On the axes the nearest point is the vertex; inside near the centre on the major axis it is
/// off the axis, at `x = a²x₀/(a² − b²)`.
#[test]
fn closest_points_on_and_near_the_axes_are_the_closed_form_feet() {
    let e = Ellipse::full(Vec2::new(1.0e6, 1.0e6), Vec2::new(4.0, 0.0), 0.5);
    for (q, want) in [
        (Vec2::new(10.0, 0.0), Vec2::new(4.0, 0.0)),
        (Vec2::new(0.0, 7.0), Vec2::new(0.0, 2.0)),
        (Vec2::new(0.0, -0.5), Vec2::new(0.0, -2.0)),
        (Vec2::new(-10.0, 0.0), Vec2::new(-4.0, 0.0)),
    ] {
        let got = e.closest(e.center + q).unwrap();
        assert!(close(got, e.center + want, 1e-3), "{q:?}: {got:?}");
    }
    let got = e.closest(e.center + Vec2::new(1.5, 0.0)).unwrap() - e.center;
    assert!((got.x - 2.0).abs() < 1e-9 && (got.y.abs() - 3f64.sqrt()).abs() < 1e-9, "{got:?}");
}

/// Points almost on the major axis keep their off-axis feet: the root search works with
/// `u = s + 1`, which would otherwise cancel to zero.
#[test]
fn closest_points_very_near_the_major_axis_keep_their_off_axis_feet() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(4.0, 0.0), 0.5);
    for y in [1e-300, 1e-20, 1e-16, 1e-12, 1e-9, 1e-6] {
        // Off the axis the foot moves by O(y), so allow for that.
        let tol = 1e-9 + y;
        let got = e.closest(Vec2::new(1.5, y)).unwrap();
        assert!((got.x - 2.0).abs() < tol && (got.y - 3f64.sqrt()).abs() < tol, "y = {y:e}: {got:?}");
        let mirrored = e.closest(Vec2::new(-1.5, -y)).unwrap();
        assert!((mirrored.x + 2.0).abs() < tol && (mirrored.y + 3f64.sqrt()).abs() < tol, "y = -{y:e}: {mirrored:?}");
    }
    // A ratio above 1 (the long axis along x here) and far from the origin.
    let far = Ellipse::full(Vec2::new(3.0e6, -2.0e6), Vec2::new(0.0, 2.0), 2.0);
    let got = far.closest(far.center + Vec2::new(1.5, 1e-20)).unwrap() - far.center;
    assert!((got.x - 2.0).abs() < 1e-6 && (got.y.abs() - 3f64.sqrt()).abs() < 1e-6, "{got:?}");
}

/// On random ellipses and arcs the closest point lies on the arc and is never farther than the
/// best of dense sampling.
#[test]
fn closest_points_on_random_ellipses_and_arcs_are_no_farther_than_sampling() {
    let mut rng = Rng(0xA0761D6478BD642F);
    for case in 0..budget(600, 80) {
        let mut e = rng.ellipse(Vec2::ZERO, 20.0);
        if case % 2 == 1 {
            e.start = rng.range(0.0, TAU);
            e.end = e.start + rng.range(0.2, 5.5);
        }
        let p = Vec2::new(rng.range(-40.0, 40.0), rng.range(-40.0, 40.0));
        let t = ellipse_arc_closest_param(&e, p).unwrap();
        assert!(on_ellipse_arc(&e, t), "case {case}");
        let d = e.at_param(t).dist(p);
        let sampled = sampled_distance(&e, p);
        assert!(d <= sampled + 1e-9, "case {case}: exact {d} > sampled {sampled}");
    }
}

/// Ratios above 1 and negative ratios give the nearest point too.
#[test]
fn ratios_above_one_and_negative_ratios_give_the_nearest_point() {
    let p = Vec2::new(0.3, 9.0);
    for ratio in [2.0, -0.5] {
        let e = Ellipse::full(Vec2::ZERO, Vec2::new(4.0, 0.0), ratio);
        let t = ellipse_closest_param(&e, p).unwrap();
        assert!(e.at_param(t).dist(p) <= sampled_distance(&e, p) + 1e-9, "ratio {ratio}");
    }
}

/// From the centre the nearest points are the minor-axis ends, also for axes whose squares overflow.
#[test]
fn from_the_centre_the_nearest_point_is_a_minor_axis_end_whatever_the_size() {
    for a in [4.0, 1e155] {
        let e = Ellipse::full(Vec2::ZERO, Vec2::new(a, 0.0), 0.5);
        let got = e.closest(Vec2::ZERO).unwrap();
        assert!(got.x.abs() <= 1e-9 * a && (got.y.abs() - 0.5 * a).abs() <= 1e-9 * a, "a = {a:e}: {got:?}");
    }
}

/// A point so far away that the bracket bounds would overflow when added still projects towards it.
#[test]
fn a_very_far_point_projects_in_its_own_direction() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    let p = Vec2::new(1e307, 1e308);
    let got = e.closest(p).unwrap();
    assert!((got.len() - 1.0).abs() < 1e-9 && got.cross(p).abs() <= 1e-9 * p.len(), "{got:?}");
}

/// A very short arc stays an arc: its nearest point to a point across the circle is an end, and
/// no point of the rest of the circle counts as on it.
#[test]
fn a_very_short_arc_stays_an_arc() {
    let mut e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    e.end = 5e-10;
    assert!(e.closest(Vec2::new(-2.0, 0.0)).unwrap().x > 0.99);
    assert!(!on_ellipse_arc(&e, 3.0));
}

/// An almost full arc keeps its gap.
#[test]
fn an_almost_full_arc_keeps_its_gap() {
    let mut e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    e.end = TAU - 5e-10;
    assert!(!e.is_full());
    assert!(!on_ellipse_arc(&e, TAU - 2.5e-10));
    assert!(on_ellipse_arc(&e, 1.0));
}

/// An arc with a non-finite end has no points and no nearest point; its supporting ellipse still does.
#[test]
fn an_arc_with_a_non_finite_end_has_no_points() {
    for bad in [f64::NAN, f64::INFINITY] {
        let mut e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
        e.start = bad;
        assert!(e.closest(Vec2::new(2.0, 0.0)).is_none());
        assert!(!on_ellipse_arc(&e, 0.0));
        assert!(ellipse_closest_param(&e, Vec2::new(2.0, 0.0)).is_some());
    }
}

/// An ellipse so flat that its squared axis ratio overflows gives no closest point, rather than
/// a wrong one (the major-axis vertex).
#[test]
fn an_overflowing_axis_ratio_gives_no_closest_point() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(1e150, 0.0), 1e-156);
    assert!(ellipse_closest_param(&e, Vec2::new(1e149, 1.0)).is_none());
}

/// An arc of 1e-14 radians is still an arc, not a full turn.
#[test]
fn an_arc_of_1e_14_radians_is_still_an_arc() {
    let mut e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    e.end = 1e-14;
    assert!(!e.is_full());
    assert!(e.closest(Vec2::new(-2.0, 0.0)).unwrap().x > 0.99);
    // Ends a whole turn apart up to rounding are still a full turn.
    e.start = 0.1;
    e.end = 0.1 + TAU;
    assert!(e.is_full());
}

/// A non-finite parameter is never on an arc, even a full ellipse.
#[test]
fn a_non_finite_parameter_is_never_on_the_arc() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    assert!(!on_ellipse_arc(&e, f64::NAN) && !on_ellipse_arc(&e, f64::INFINITY));
}

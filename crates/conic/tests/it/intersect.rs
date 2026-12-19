//! Line–, circle– and ellipse–ellipse intersections.

use crate::{Rng, assert_points, budget, close, points};
use craft_conic::{Conic, Ellipse, Vec2, circle_ellipse, ellipse_arcs, ellipse_ellipse, line_ellipse};
use std::f64::consts::{PI, TAU};

/// Secant, vertical, tangent and missing lines meet a known ellipse where the closed form says,
/// with the line parameter and ellipse parameter both landing on the point, also far from the origin.
#[test]
fn a_line_meets_an_ellipse_at_its_closed_form_points() {
    for off in [Vec2::ZERO, Vec2::new(3.0e6, -7.0e6)] {
        let tol = 1e-9 * (1.0 + off.len());
        let e = Ellipse::full(off + Vec2::new(3.0, 4.0), Vec2::new(5.0, 0.0), 0.4);
        let (a, b) = (off + Vec2::new(-10.0, 4.0), off + Vec2::new(10.0, 4.0));
        let hits = line_ellipse(a, b, &e);
        assert_points(points(hits.clone()), &[off + Vec2::new(-2.0, 4.0), off + Vec2::new(8.0, 4.0)], tol);
        for (p, t, te) in hits {
            assert!(close(a + (b - a) * t, p, tol));
            assert!(close(e.at_param(te), p, tol));
        }
        // Vertical line through the centre: (3, 4 ± 2).
        let hits = line_ellipse(off + Vec2::new(3.0, -100.0), off + Vec2::new(3.0, 100.0), &e);
        assert_points(points(hits), &[off + Vec2::new(3.0, 2.0), off + Vec2::new(3.0, 6.0)], tol);
        // Tangent at the top: one point. Just above it: none.
        let hits = line_ellipse(off + Vec2::new(-10.0, 6.0), off + Vec2::new(10.0, 6.0), &e);
        assert_points(points(hits), &[off + Vec2::new(3.0, 6.0)], 1e-6 * (1.0 + off.len()));
        assert!(line_ellipse(off + Vec2::new(-10.0, 6.1), off + Vec2::new(10.0, 6.1), &e).is_empty());
    }
}

/// `x²/4 + y² = 1` and `x² + y²/4 = 1` meet at `(±2/√5, ±2/√5)`, also rotated and at 1e6–1e7,
/// with both returned parameters landing on each point.
#[test]
fn crossed_ellipses_meet_in_their_four_closed_form_points() {
    let k = 2.0 / 5f64.sqrt();
    for (off, rot) in [(Vec2::ZERO, 0.0_f64), (Vec2::new(1.0e7, 2.0e6), 0.7), (Vec2::new(-4.0e6, 9.0e6), 2.3)] {
        let tol = 1e-9 * (1.0 + off.len());
        let dir = Vec2::new(rot.cos(), rot.sin());
        let e1 = Ellipse::full(off, dir * 2.0, 0.5);
        let e2 = Ellipse::full(off, dir.perp() * 2.0, 0.5);
        let want: Vec<Vec2> = [(k, k), (k, -k), (-k, k), (-k, -k)].iter().map(|&(x, y)| off + Vec2::new(x, y).rotate(rot)).collect();
        let hits = ellipse_ellipse(&e1, &e2);
        assert_points(points(hits.clone()), &want, tol);
        for (p, t1, t2) in hits {
            assert!(close(e1.at_param(t1), p, tol));
            assert!(close(e2.at_param(t2), p, tol));
        }
    }
}

/// A circle of radius √2 cuts `x²/4 + y² = 1` at `x² = 4/3`, `y² = 2/3`, far from the origin.
#[test]
fn a_circle_cuts_an_ellipse_in_its_four_closed_form_points() {
    let e = Ellipse::full(Vec2::new(5.0e6, 5.0e6), Vec2::new(2.0, 0.0), 0.5);
    let (x, y) = ((4.0f64 / 3.0).sqrt(), (2.0f64 / 3.0).sqrt());
    let want: Vec<Vec2> = [(x, y), (x, -y), (-x, y), (-x, -y)].iter().map(|&(a, b)| e.center + Vec2::new(a, b)).collect();
    assert_points(points(circle_ellipse(e.center, 2f64.sqrt(), &e)), &want, 1e-8);
}

/// Tangent curves give one point per touch, disjoint and nested curves none, and coincident
/// ellipses (infinitely many common points) none.
#[test]
fn tangencies_give_one_point_per_touch_and_coincident_curves_none() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(2.0, 0.0), 0.5);
    // Inner double tangency with the unit circle at (0, ±1); outer tangency at (2, 0).
    assert_points(points(circle_ellipse(Vec2::ZERO, 1.0, &e)), &[Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)], 1e-6);
    assert_points(points(circle_ellipse(Vec2::new(3.0, 0.0), 1.0, &e)), &[Vec2::new(2.0, 0.0)], 1e-6);
    assert!(circle_ellipse(Vec2::new(10.0, 0.0), 1.0, &e).is_empty());
    assert!(circle_ellipse(Vec2::ZERO, 0.5, &e).is_empty());
    assert!(ellipse_ellipse(&e, &e).is_empty());
    assert!(ellipse_ellipse(&e, &Ellipse::full(Vec2::ZERO, Vec2::new(-2.0, 0.0), 0.5)).is_empty());
}

/// Only the common points on both elliptical arcs are kept.
#[test]
fn arc_intersections_keep_only_points_on_both_sweeps() {
    let k = 2.0 / 5f64.sqrt();
    let mut e1 = Ellipse::full(Vec2::ZERO, Vec2::new(2.0, 0.0), 0.5);
    e1.end = PI * 0.5; // upper-right quarter only
    let e2 = Ellipse::full(Vec2::ZERO, Vec2::new(0.0, 2.0), 0.5);
    assert_points(points(ellipse_arcs(&e1, &e2)), &[Vec2::new(k, k)], 1e-9);
}

/// Roots of `q2(e1(t))` by sign changes on a fine sampling plus bisection. Cases with a near
/// tangency (a local minimum of |f| close to zero without a sign change) are reported as `None`.
fn brute_roots(e1: &Ellipse, q2: &Conic) -> Option<Vec<Vec2>> {
    let n = 20_000;
    let f = |t: f64| q2.eval(e1.at_param(t));
    let scale = (0..64).map(|i| f(i as f64 * TAU / 64.0).abs()).fold(0.0, f64::max).max(1e-300);
    let mut roots = Vec::new();
    let mut prev = f(0.0);
    let mut prev2 = prev;
    for i in 1..=n {
        let t = TAU * i as f64 / n as f64;
        let v = f(t);
        if prev == 0.0 || prev.signum() != v.signum() {
            let (mut lo, mut hi) = (TAU * (i - 1) as f64 / n as f64, t);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                if f(lo).signum() == f(mid).signum() { lo = mid } else { hi = mid }
            }
            roots.push(e1.at_param(0.5 * (lo + hi)));
        } else if prev.abs() < v.abs() && prev.abs() < prev2.abs() && prev.abs() < 1e-6 * scale {
            return None;
        }
        prev2 = prev;
        prev = v;
    }
    // A root exactly at t = 0 is seen twice (start and end).
    let mut out: Vec<Vec2> = Vec::new();
    for r in roots {
        if out.iter().all(|o| o.dist(r) > 1e-9 * (1.0 + r.len())) {
            out.push(r);
        }
    }
    Some(out)
}

/// Random ellipse pairs (a third at 1e6 offsets, a quarter built to cross) have the same common
/// points as sign-change sampling with bisection, and 0, 2 and 4 points all occur.
#[test]
fn random_ellipse_pairs_have_the_brute_force_common_points() {
    let cases = budget(1500, 160);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut checked = 0;
    let mut histogram = [0usize; 5];
    for case in 0..cases {
        let off = if case % 3 == 0 { Vec2::new(4.0e6, 6.0e6) } else { Vec2::ZERO };
        let size = if case % 5 == 0 { 1000.0 } else { 10.0 };
        let e1 = rng.ellipse(off, size);
        let e2 = if case % 4 == 0 {
            let turn = rng.range(0.4, 2.7);
            let nudge = Vec2::new(rng.range(-0.1, 0.1), rng.range(-0.1, 0.1)) * e1.major.len() * e1.ratio;
            Ellipse::full(e1.center + nudge, e1.major.rotate(turn) * rng.range(0.9, 1.1), e1.ratio * rng.range(0.8, 1.2))
        } else {
            rng.ellipse(off, size)
        };
        // Brute force in a frame near e1 so far-off coordinates don't spoil the reference.
        let local = |e: &Ellipse| Ellipse::full(e.center - off, e.major, e.ratio);
        let q2 = Conic::from_ellipse(&local(&e2)).unwrap().normalized();
        let Some(want) = brute_roots(&local(&e1), &q2) else { continue };
        let want: Vec<Vec2> = want.into_iter().map(|p| p + off).collect();
        let got = points(ellipse_ellipse(&e1, &e2));
        let tol = 1e-7 * size;
        assert_eq!(got.len(), want.len(), "case {case}: {e1:?} {e2:?}\n got {got:?}\n want {want:?}");
        for w in &want {
            assert!(got.iter().any(|g| g.dist(*w) <= tol), "case {case}: missing {w:?} in {got:?}");
        }
        checked += 1;
        if let Some(h) = histogram.get_mut(got.len()) {
            *h += 1;
        }
    }
    assert!(checked * 10 > cases * 8, "too many ambiguous cases: {checked} of {cases}");
    assert!(histogram[0] * 15 > cases && histogram[2] * 15 > cases && histogram[4] * 30 > cases, "{histogram:?}");
}

/// Random line hits lie on the ellipse, on the line at their parameter, and at their ellipse parameter.
#[test]
fn random_line_hits_lie_on_both_curves_at_their_parameters() {
    let mut rng = Rng(0xD1B54A32D192ED03);
    for case in 0..budget(2000, 250) {
        let off = if case % 2 == 0 { Vec2::new(-3.0e6, 8.0e6) } else { Vec2::ZERO };
        let e = rng.ellipse(off, 50.0);
        let q = Conic::from_ellipse(&Ellipse::full(e.center - off, e.major, e.ratio)).unwrap().normalized();
        let a = off + Vec2::new(rng.range(-80.0, 80.0), rng.range(-80.0, 80.0));
        let b = off + Vec2::new(rng.range(-80.0, 80.0), rng.range(-80.0, 80.0));
        for (p, t, te) in line_ellipse(a, b, &e) {
            assert!(q.eval(p - off).abs() < 1e-9, "case {case}");
            assert!((a + (b - a) * t).dist(p) < 1e-6, "case {case}");
            assert!(e.at_param(te).dist(p) < 1e-9 * (1.0 + off.len()), "case {case}");
        }
    }
}

/// A line given by two very close points is still the whole infinite line: it meets a circle of
/// radius 2 at (±2, 0), with parameters measured along the short defining segment.
#[test]
fn a_line_through_two_close_points_still_meets_the_curve() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(2.0, 0.0), 1.0);
    let (a, b) = (Vec2::ZERO, Vec2::new(1e-9, 0.0));
    let hits = line_ellipse(a, b, &e);
    assert_points(points(hits.clone()), &[Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0)], 1e-9);
    for (p, t, _) in hits {
        assert!(close(a + (b - a) * t, p, 1e-9), "{p:?} at t = {t}");
    }
}

/// Lines 2e-13 above and below the top of the unit circle are disjoint and secant, not tangent;
/// the line through the top is tangent. Each point is where the line is at its parameter.
#[test]
fn lines_just_off_a_tangent_are_disjoint_or_secant() {
    let e = Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0);
    let line = |y: f64| line_ellipse(Vec2::new(-3.0, y), Vec2::new(3.0, y), &e);
    assert!(line(1.0 + 2e-13).is_empty());
    let secant = line(1.0 - 2e-13);
    assert_eq!(secant.len(), 2, "{secant:?}");
    assert!(secant[0].0.dist(secant[1].0) > 1e-7, "{secant:?}");
    assert_eq!(line(1.0).len(), 1);
    for (p, t, _) in secant {
        assert!(close(Vec2::new(-3.0, 1.0 - 2e-13) + Vec2::new(6.0, 0.0) * t, p, 1e-15), "{p:?} at t = {t}");
    }
}

/// Two unit circles 2e-13 apart are distinct and meet twice, near (1e-13, ±1).
#[test]
fn nearly_coincident_circles_still_meet() {
    let hits = circle_ellipse(Vec2::new(2e-13, 0.0), 1.0, &Ellipse::full(Vec2::ZERO, Vec2::new(1.0, 0.0), 1.0));
    assert_points(points(hits), &[Vec2::new(1e-13, 1.0), Vec2::new(1e-13, -1.0)], 1e-9);
}

/// Ellipses whose axes square past f64 (about 1e155) still meet lines and each other.
#[test]
fn huge_ellipses_still_meet_lines_and_each_other() {
    let k = 2.0 / 5f64.sqrt();
    let s = 1e155;
    let e1 = Ellipse::full(Vec2::ZERO, Vec2::new(2.0 * s, 0.0), 0.5);
    let e2 = Ellipse::full(Vec2::ZERO, Vec2::new(0.0, 2.0 * s), 0.5);
    let want: Vec<Vec2> = [(k, k), (k, -k), (-k, k), (-k, -k)].iter().map(|&(x, y)| Vec2::new(x, y) * s).collect();
    assert_points(points(ellipse_ellipse(&e1, &e2)), &want, 1e-9 * s);
    let hits = line_ellipse(Vec2::new(-s, 0.0), Vec2::new(s, 0.0), &e1);
    assert_points(points(hits), &[Vec2::new(-2.0 * s, 0.0), Vec2::new(2.0 * s, 0.0)], 1e-9 * s);
}

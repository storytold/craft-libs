//! Hostile input: no panic, and only finite results.

use craft_conic::{Conic, Ellipse, Vec2, circle_ellipse, ellipse_arc_closest_param, ellipse_ellipse, line_ellipse};

/// NaN, infinities, zeros, subnormals and extreme values in every position never panic and give
/// only finite points and parameters.
#[test]
fn hostile_numbers_never_panic_and_give_only_finite_results() {
    let bad = [f64::NAN, f64::INFINITY, -f64::INFINITY, 0.0, -0.0, 1e308, -1e308, 1e-310, f64::MIN_POSITIVE];
    let ok = Ellipse::full(Vec2::ZERO, Vec2::new(2.0, 0.0), 0.5);
    for &x in &bad {
        for &y in &bad {
            let e = Ellipse::full(Vec2::new(x, 1.0), Vec2::new(y, x), y);
            let (a, b) = (Vec2::new(x, y), Vec2::new(y, x));
            let hits = ellipse_ellipse(&e, &ok)
                .into_iter()
                .chain(ellipse_ellipse(&ok, &e))
                .chain(line_ellipse(a, b, &ok))
                .chain(line_ellipse(a, b, &e))
                .chain(circle_ellipse(a, y, &ok));
            for (p, t1, t2) in hits {
                assert!(p.is_finite() && t1.is_finite() && t2.is_finite(), "{x:e} {y:e}");
            }
            for el in [&e, &ok] {
                if let Some(q) = el.closest(a) {
                    assert!(q.is_finite());
                }
                if let Some(t) = ellipse_arc_closest_param(el, a) {
                    assert!(t.is_finite());
                }
            }
            let _ = Conic::new(x, y, x, y, x, y).to_ellipse();
        }
    }
}

//! The Golden Spiral's arcs read as smooth curves (photocraft#17674): no chord of the drawn path strays half a screen
//! pixel from the curve, at any frame size, while the arcs keep their end points and the eye.

use craft_behavior::geometry::CropGuide;
use kurbo::Point;

/// The spiral of `orientation` on a `w` x `h` frame, in screen points.
fn spiral(orientation: u8, w: f64, h: f64) -> Vec<Point> {
    let mut lines = CropGuide::GoldenSpiral.guides(orientation, w, h, 48.0, 96);
    assert_eq!(lines.len(), 1, "one polyline");
    lines.remove(0).into_iter().map(|p| Point::new(p.x * w, p.y * h)).collect()
}

/// How far the path strays from a smooth curve through its points: at each point, the longer neighbouring chord
/// times the turn between the two chords, over 8 (a circular arc's sagitta for that chord and bend).
fn worst_sag(pts: &[Point]) -> f64 {
    pts.windows(3)
        .map(|t| {
            let (a, b) = (t[1] - t[0], t[2] - t[1]);
            let turn = a.cross(b).atan2(a.dot(b)).abs();
            a.hypot().max(b.hypot()) * turn / 8.0
        })
        .fold(0.0, f64::max)
}

#[test]
fn the_arcs_stay_within_half_a_pixel_of_a_smooth_curve() {
    for (w, h) in [(600.0, 400.0), (1200.0, 800.0), (400.0, 600.0), (3000.0, 120.0)] {
        for o in 0..CropGuide::GoldenSpiral.orientations() {
            let sag = worst_sag(&spiral(o, w, h));
            assert!(sag < 0.5, "{w} x {h}, orientation {o}: a chord strays {sag:.2} px from the curve");
        }
    }
}

#[test]
fn the_end_points_and_the_eye_stay_put() {
    let pts = spiral(0, 600.0, 400.0);
    assert!(pts[0].distance(Point::new(0.0, 400.0)) < 1e-6, "starts at {:?}", pts[0]);
    // The first arc ends where the path first reaches the top edge again.
    let reach = pts[1..].iter().find(|p| p.y.abs() < 1e-9).copied();
    let reach = reach.unwrap_or_else(|| panic!("the first arc never reaches the top edge"));
    assert!(reach.distance(Point::new(370.8, 0.0)) < 0.1, "the first arc ends at {reach:?}");
    // The path stops after its last arc, a couple of pixels short of the spiral's eye.
    let eye = pts[pts.len() - 1];
    assert!(eye.distance(Point::new(434.7, 289.3)) < 3.0, "winds in to {eye:?}");
}

#[test]
fn a_frame_far_past_the_screen_keeps_a_bounded_path() {
    for side in [1e6, 1e12, f64::MAX / 4.0] {
        let lines = CropGuide::GoldenSpiral.guides(0, side, side, 48.0, 96);
        let pts = &lines[0];
        assert!(pts.len() < 20_000, "{side}: {} points", pts.len());
        assert!(pts.iter().all(|p| p.x.is_finite() && p.y.is_finite() && (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y)));
    }
}

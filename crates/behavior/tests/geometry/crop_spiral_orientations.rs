//! The Golden Spiral's eight orientations (photocraft#17672): Shift+O steps through them in the reference
//! application's order, each starting in its own corner, first reaching its own edge and winding in to its own eye.

use craft_behavior::geometry::CropGuide;
use kurbo::Point;

/// A point in the frame's unit square.
type Xy = (f64, f64);

const INV_PHI: f64 = 0.618_033_988_749_894_9;

/// The spiral of `orientation` on a 600 x 400 frame, in the frame's unit square.
fn spiral(orientation: u8) -> Vec<Point> {
    let mut lines = CropGuide::GoldenSpiral.guides(orientation, 600.0, 400.0, 50.0, 96);
    assert_eq!(lines.len(), 1, "orientation {orientation}: one polyline");
    lines.remove(0)
}

fn on_edge(v: f64) -> bool {
    v.abs() < 1e-9 || (v - 1.0).abs() < 1e-9
}

#[test]
fn shift_o_steps_through_eight_orientations_and_wraps() {
    assert_eq!(CropGuide::GoldenSpiral.orientations(), 8);
    let mut o = 0;
    let mut seen = vec![o];
    for _ in 0..8 {
        o = CropGuide::GoldenSpiral.next_orientation(o);
        seen.push(o);
    }
    assert_eq!(seen, [0, 1, 2, 3, 4, 5, 6, 7, 0]);
    // Each orientation is its own picture.
    for a in 0..8 {
        for b in a + 1..8 {
            let (pa, pb) = (spiral(a), spiral(b));
            let differs = pa.len() != pb.len() || pa.iter().zip(&pb).any(|(p, q)| p.distance(*q) > 1e-6);
            assert!(differs, "orientations {a} and {b} draw the same spiral");
        }
    }
    // The Triangle keeps its two.
    assert_eq!(CropGuide::Triangle.orientations(), 2);
}

#[test]
fn each_orientation_starts_reaches_and_winds_in_as_measured() {
    // (start corner, the point where the first arc reaches the far edge, the eye), in the frame's unit square.
    let (g, s) = (INV_PHI, 1.0 - INV_PHI);
    let table: [(Xy, Xy, Xy); 8] = [
        ((0.0, 1.0), (g, 0.0), (0.72, 0.72)),
        ((0.0, 0.0), (1.0, g), (0.28, 0.72)),
        ((1.0, 0.0), (0.0, g), (0.72, 0.72)),
        ((1.0, 1.0), (0.0, s), (0.72, 0.28)),
        ((0.0, 1.0), (1.0, s), (0.28, 0.28)),
        ((0.0, 0.0), (g, 1.0), (0.72, 0.28)),
        ((1.0, 0.0), (s, 1.0), (0.28, 0.28)),
        ((1.0, 1.0), (s, 0.0), (0.28, 0.72)),
    ];
    for (o, (start, reach, eye)) in table.into_iter().enumerate() {
        let pts = spiral(o as u8);
        let first = pts[0];
        assert!(first.distance(Point::new(start.0, start.1)) < 1e-9, "orientation {o} starts at {first:?}, not {start:?}");
        // The first later point on the outline is where the first arc meets the far edge.
        let touch = pts[1..].iter().find(|p| on_edge(p.x) || on_edge(p.y)).copied();
        let touch = touch.unwrap_or_else(|| panic!("orientation {o}: the spiral never reaches the outline"));
        assert!(touch.distance(Point::new(reach.0, reach.1)) < 1e-6, "orientation {o} first reaches {touch:?}, not {reach:?}");
        // The spiral winds in to its eye: its last point.
        let end = pts[pts.len() - 1];
        assert!((end.x - eye.0).abs() < 0.01 && (end.y - eye.1).abs() < 0.01, "orientation {o} winds in to {end:?}, not {eye:?}");
    }
}

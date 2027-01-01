//! A Fixed Ratio marquee stays inside the canvas at its ratio, wherever the press and the pointer are
//! (photocraft#27082).

use craft_behavior::geometry::{Constraint, MarqueeGesture};
use craft_keymap::Mods;
use emath::pos2;
use kurbo::{Point, Rect};

const CANVAS: Rect = Rect::new(0.0, 0.0, 800.0, 600.0);
const SQUARE: Constraint = Constraint::Ratio(1.0, 1.0);

fn press(from: (f64, f64), mods: Mods) -> MarqueeGesture {
    let mut gesture = MarqueeGesture::press(pos2(0.0, 0.0), from.into(), Mods::NONE);
    gesture.follow(None, mods);
    gesture
}

fn dragged(constraint: Constraint, from: (f64, f64), to: (f64, f64), mods: Mods) -> Rect {
    press(from, mods).size_to_inside(to.into(), false, constraint, CANVAS).rect()
}

// The reference's boxes for the same drags on an 800 x 600 canvas.
#[test]
fn the_box_fits_between_the_canvas_points_closest_to_the_press_and_the_pointer() {
    for (constraint, from, to, mods, want) in [
        (SQUARE, (700.0, 100.0), (900.0, 300.0), Mods::NONE, (700.0, 100.0, 800.0, 200.0)),
        (SQUARE, (700.0, 500.0), (900.0, 650.0), Mods::NONE, (700.0, 500.0, 800.0, 600.0)),
        (SQUARE, (-60.0, 100.0), (200.0, 320.0), Mods::NONE, (0.0, 100.0, 200.0, 300.0)),
        (SQUARE, (-60.0, -40.0), (200.0, 320.0), Mods::NONE, (0.0, 0.0, 200.0, 200.0)),
        (Constraint::Ratio(2.0, 1.0), (700.0, 100.0), (900.0, 400.0), Mods::NONE, (700.0, 100.0, 800.0, 150.0)),
        // From the centre the closest edge ends the growth on every side.
        (SQUARE, (700.0, 300.0), (850.0, 450.0), Mods::ALT, (600.0, 200.0, 800.0, 400.0)),
        (Constraint::Ratio(2.0, 1.0), (700.0, 560.0), (900.0, 700.0), Mods::ALT, (620.0, 520.0, 780.0, 600.0)),
    ] {
        let rect = dragged(constraint, from, to, mods);
        assert_eq!(rect, Rect::new(want.0, want.1, want.2, want.3), "{constraint:?} {from:?} to {to:?}");
    }
    assert_eq!(dragged(SQUARE, (-30.0, 300.0), (100.0, 430.0), Mods::ALT).area(), 0.0, "no room around a centre outside");
}

#[test]
fn space_moves_the_press_point_so_the_box_has_its_size_again_after_the_edge() {
    let mut gesture = press((600.0, 100.0), Mods::NONE);
    let mut to = |at: (f64, f64), space| gesture.size_to_inside(Point::from(at), space, SQUARE, CANVAS).rect();
    assert_eq!(to((700.0, 300.0), false), Rect::new(600.0, 100.0, 700.0, 200.0));
    assert_eq!(to((850.0, 300.0), true), Rect::new(750.0, 100.0, 800.0, 150.0), "smaller at the edge, still the ratio");
    assert_eq!(to((700.0, 300.0), true), Rect::new(600.0, 100.0, 700.0, 200.0));
}

#[test]
fn a_fixed_size_and_a_normal_drag_run_past_the_edge_as_before() {
    for constraint in [Constraint::Free, Constraint::Size(64.0, 32.0)] {
        let plain = press((700.0, 100.0), Mods::NONE).size_to(Point::new(900.0, 300.0), false, constraint).rect();
        assert_eq!(dragged(constraint, (700.0, 100.0), (900.0, 300.0), Mods::NONE), plain, "{constraint:?}");
    }
}

//! A Fixed Ratio marquee is the largest box of the ratio that fits inside the drag, anchored at the
//! press (photocraft#18142); the crop frame drawn with a ratio still covers its drag.

use craft_behavior::geometry::crop::drawn;
use craft_behavior::geometry::{Constraint, MarqueeGesture};
use craft_keymap::Mods;
use emath::pos2;
use kurbo::{Point, Rect};

/// The marquee dragged from `from` by `by` with `mods` pressed after the press.
fn dragged(constraint: Constraint, from: (f64, f64), by: (f64, f64), mods: Mods) -> (Point, Point) {
    let start = Point::new(from.0, from.1);
    let mut gesture = MarqueeGesture::press(pos2(0.0, 0.0), start, Mods::NONE);
    gesture.follow(None, mods);
    let rect = gesture.size_to(Point::new(from.0 + by.0, from.1 + by.1), false, constraint);
    (rect.a, rect.b)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// `r` keeps the ratio, lies inside `bounds` and touches it on both sides of one axis: the largest
/// box of the ratio inside.
fn fits(r: Rect, bounds: Rect, ratio: (f64, f64)) -> bool {
    let inside = r.x0 >= bounds.x0 - 1e-9 && r.y0 >= bounds.y0 - 1e-9 && r.x1 <= bounds.x1 + 1e-9 && r.y1 <= bounds.y1 + 1e-9;
    let largest = near(r.width(), bounds.width()) || near(r.height(), bounds.height());
    inside && largest && near(r.width() * ratio.1, r.height() * ratio.0) && r.area() > 0.0
}

#[test]
fn a_fixed_ratio_drag_selects_the_largest_box_inside_it_in_every_direction() {
    let ratios = [(2.0, 1.0), (1.0, 1.0), (1.5, 1.0), (1.0, 3.0)];
    let drags = [(200.0, 300.0), (400.0, 50.0), (-200.0, -100.0), (-30.0, 250.0), (120.0, -7.0)];
    for ratio in ratios {
        for by in drags {
            let from = (400.0, 300.0);
            let (a, b) = dragged(Constraint::Ratio(ratio.0, ratio.1), from, by, Mods::NONE);
            let drag = Rect::from_points(Point::new(from.0, from.1), Point::new(from.0 + by.0, from.1 + by.1));
            assert_eq!(a, Point::new(from.0, from.1), "{ratio:?} by {by:?}: anchored at the press");
            assert!(fits(Rect::from_points(a, b), drag, ratio), "{ratio:?} by {by:?}: {a:?}-{b:?} in {drag:?}");
        }
    }
    // The measured case: 2 : 1 by +200,+300 is bound by the width, by +400,+50 by the height.
    let (a, b) = dragged(Constraint::Ratio(2.0, 1.0), (100.0, 100.0), (200.0, 300.0), Mods::NONE);
    assert!(near(b.x - a.x, 200.0) && b.y - a.y < 300.0, "{a:?}-{b:?}");
    let (a, b) = dragged(Constraint::Ratio(2.0, 1.0), (100.0, 100.0), (400.0, 50.0), Mods::NONE);
    assert!(near(b.y - a.y, 50.0) && b.x - a.x < 400.0, "{a:?}-{b:?}");
}

#[test]
fn a_fixed_ratio_drag_with_alt_fits_the_box_mirrored_about_the_press() {
    let from = (400.0, 300.0);
    for by in [(100.0, 50.0), (100.0, 200.0), (-60.0, 10.0)] {
        let (a, b) = dragged(Constraint::Ratio(2.0, 1.0), from, by, Mods::ALT);
        let drag = Rect::new(from.0 - by.0.abs(), from.1 - by.1.abs(), from.0 + by.0.abs(), from.1 + by.1.abs());
        let r = Rect::from_points(a, b);
        assert!(near(r.center().x, from.0) && near(r.center().y, from.1), "by {by:?}: centred on the press, {r:?}");
        assert!(fits(r, drag, (2.0, 1.0)), "by {by:?}: {r:?} in {drag:?}");
    }
}

#[test]
fn shift_normal_and_fixed_size_drags_are_unchanged() {
    // Normal follows the drag, Shift squares it on the shorter side (photocraft#16790).
    let (a, b) = dragged(Constraint::Free, (100.0, 100.0), (200.0, 80.0), Mods::NONE);
    assert_eq!((a, b), (Point::new(100.0, 100.0), Point::new(300.0, 180.0)));
    let (a, b) = dragged(Constraint::Free, (100.0, 100.0), (200.0, 80.0), Mods::SHIFT);
    assert!(near(b.x - a.x, 80.0) && near(b.y - a.y, 80.0), "{a:?}-{b:?}");
    // Shift does not square a Fixed Ratio that is not 1 : 1.
    let (a, b) = dragged(Constraint::Ratio(2.0, 1.0), (100.0, 100.0), (200.0, 300.0), Mods::SHIFT);
    assert!(near((b.x - a.x) / (b.y - a.y), 2.0), "{a:?}-{b:?}");
    // Fixed Size sits at the pointer whatever the drag.
    let (a, b) = dragged(Constraint::Size(64.0, 32.0), (100.0, 100.0), (200.0, 300.0), Mods::NONE);
    assert_eq!((a, b), (Point::new(300.0, 400.0), Point::new(364.0, 432.0)));
}

#[test]
fn a_crop_frame_drawn_with_a_ratio_still_covers_the_drag() {
    let anchor = Point::new(100.0, 100.0);
    for by in [(200.0, 300.0), (400.0, 50.0), (-200.0, -100.0)] {
        let cur = Point::new(anchor.x + by.0, anchor.y + by.1);
        let frame = drawn(anchor, cur, Some(2.0), Mods::NONE);
        let drag = Rect::from_points(anchor, cur);
        assert!(frame.union(drag) == frame && near(frame.width(), 2.0 * frame.height()), "by {by:?}: {frame:?} covers {drag:?}");
        assert!(near(frame.width(), drag.width()) || near(frame.height(), drag.height()), "by {by:?}: the smallest cover, {frame:?}");
    }
}

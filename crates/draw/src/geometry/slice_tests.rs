//! Tests of slice rectangles.

use craft_ui::testing::trial;
use kurbo::{Rect, Vec2};

use super::slice::{resized_rect, resized_rect_keep_ratio};

fn ratio(r: Rect) -> f64 {
    r.width() / r.height()
}

// The reference application (PhotoCraft #26574): Shift + the bottom-right handle of a 150 x 100 slice
// dragged by (+60, +10) gives (100, 100, 265, 210), still 3 : 2, inside the 210 x 110 the drag spans.
#[trial]
fn shift_on_a_corner_keeps_the_ratio_with_the_opposite_corner_fixed() {
    let a = Rect::new(100.0, 100.0, 250.0, 200.0);
    assert_eq!(resized_rect_keep_ratio(a, [1, 1], Vec2::new(60.0, 10.0)), Rect::new(100.0, 100.0, 265.0, 210.0));
    // Every corner: the opposite corner stays, the ratio holds and the slice stays within what the plain drag spans.
    for (handle, by) in
        [([-1, -1], Vec2::new(-40.0, -10.0)), ([1, -1], Vec2::new(30.0, -60.0)), ([-1, 1], Vec2::new(-90.0, 20.0)), ([1, 1], Vec2::new(-30.0, -40.0))]
    {
        let kept = resized_rect_keep_ratio(a, handle, by);
        let free = resized_rect(a, handle, by);
        let opposite = |r: Rect| (if handle[0] > 0 { r.x0 } else { r.x1 }, if handle[1] > 0 { r.y0 } else { r.y1 });
        assert_eq!(opposite(kept), opposite(a), "{handle:?} by {by:?}: the opposite corner stays: {kept:?}");
        assert!((ratio(kept) - ratio(a)).abs() < 0.02, "{handle:?} by {by:?}: {kept:?} keeps 3 : 2");
        assert!(kept.width() <= free.width() && kept.height() <= free.height(), "{handle:?} by {by:?}: {kept:?} within {free:?}");
        assert_eq!(kept, kept.round(), "{handle:?} by {by:?}: whole pixels: {kept:?}");
    }
}

// Edge handles, and a corner dragged onto or past the opposite corner, resize as without Shift (a flip stays a flip).
#[trial]
fn shift_keeps_the_plain_resize_on_edges_and_past_the_opposite_corner() {
    let a = Rect::new(100.0, 100.0, 250.0, 200.0);
    for (handle, by) in [
        ([0, 1], Vec2::new(25.0, 30.0)),
        ([-1, 0], Vec2::new(-20.0, 5.0)),
        ([1, 1], Vec2::new(-200.0, 20.0)),
        ([1, 1], Vec2::new(-150.0, -100.0)),
        ([-1, -1], Vec2::new(30.0, 140.0)),
    ] {
        assert_eq!(resized_rect_keep_ratio(a, handle, by), resized_rect(a, handle, by), "{handle:?} by {by:?}");
    }
}

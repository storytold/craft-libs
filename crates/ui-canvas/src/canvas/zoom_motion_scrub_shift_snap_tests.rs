//! Shift at the release of a Scrubby Zoom drag snaps to the nearest zoom rung (photocraft#17968). A child of the view
//! tools' tests, for their rig.

use super::{FRAME, Rig, options, pinned};
use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, ZoomScheme};
use craft_ui::canvas::ZoomTool;
use craft_ui::testing::trial;
use egui::Modifiers;

/// A view of the rig's document at 100 %.
fn hundred(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(600.0, 450.0), 1.0)
}

/// A Scrubby Zoom drag of `dx` points from 100 %, released with `shift` held: the zoom factor, and whether the press
/// point stayed under the pointer.
fn scrub(dx: f32, shift: bool) -> (f64, bool) {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, true))), hundred);
    let (before, at, device) = (rig.view(), rig.centre(), rig.device());
    let to = at + egui::vec2(dx, 0.0);
    rig.press(at);
    rig.drag_to(at, to, 10, FRAME);
    if shift {
        rig.fixture.hold(Modifiers::SHIFT);
    }
    rig.release(to, FRAME);
    (rig.device() / device, pinned(&before, &rig.view(), at))
}

#[trial]
fn shift_at_the_release_puts_a_scrub_on_the_nearest_rung_about_the_press_point() {
    let rungs = ZoomScheme::PHOTOSHOP.rungs;
    // The reference application's cases: about 169 % becomes 200 %, 325 % becomes 300 %, 60 % becomes 66.67 %.
    for (dx, rung) in [(50.0, 2.0), (100.0, 3.0), (-50.0, 2.0 / 3.0)] {
        let (plain, _) = scrub(dx, false);
        assert!(rungs.iter().all(|r| (r / plain - 1.0).abs() > 1e-3), "without Shift a {dx} point scrub stays off the rungs: {plain}");
        let (snapped, pinned) = scrub(dx, true);
        assert!((snapped / rung - 1.0).abs() < 1e-9, "with Shift a {dx} point scrub ends on {rung}: {snapped}");
        assert!(pinned, "the snap keeps the press point under the pointer");
        let off = |z: f64| (z / plain).ln().abs();
        assert!(rungs.iter().all(|r| off(*r) >= off(snapped)), "{snapped} is the rung nearest {plain}");
    }
}

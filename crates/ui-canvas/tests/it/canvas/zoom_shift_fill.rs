//! The Zoom tool rectangle with Shift held at the release fills the view with the rectangle instead of fitting it.

use craft_behavior::CanvasView;
use craft_ui::canvas::ZoomTool;
use craft_ui::testing::trial;
use egui::{Modifiers, Pos2, Vec2};

use super::tools::{FRAME, Rig, options, plain};

/// A rectangle wider than tall relative to the view, about the view's centre.
const HALF: Vec2 = Vec2::new(150.0, 50.0);

fn tool(out: bool, scrubby: bool) -> ZoomTool {
    let mut tool = ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, scrubby)));
    tool.out = out;
    tool
}

/// Drags the rectangle from the centre `-HALF` to `+HALF` with `at_press` held at the press and `at_release` held from
/// halfway through the drag to the release. Returns the view before and after, and the rectangle's corners.
fn drag(out: bool, at_press: Modifiers, at_release: Modifiers) -> (CanvasView, CanvasView, Pos2, Pos2) {
    let mut rig = Rig::new(tool(out, false), plain);
    let (before, centre) = (rig.view(), rig.centre());
    let (a, b) = (centre - HALF, centre + HALF);
    rig.fixture.hold(at_press);
    rig.press(a);
    rig.drag_to(a, centre, 3, FRAME);
    rig.fixture.hold(at_release);
    rig.drag_to(centre, b, 3, FRAME);
    rig.release(b, FRAME);
    (before, rig.view(), a, b)
}

/// The rectangle drawn on `before` as `after` shows it, as (width, height) over the view's (width, height).
fn shown(before: &CanvasView, after: &CanvasView, a: Pos2, b: Pos2) -> Vec2 {
    let (a, b) = (after.to_screen(before.to_doc(a)), after.to_screen(before.to_doc(b)));
    (b - a).abs() / after.rect.size()
}

#[trial]
fn shift_at_the_release_fills_the_view_and_a_plain_release_fits_it() {
    let (before, fit, a, b) = drag(false, Modifiers::NONE, Modifiers::NONE);
    let (_, fill, _, _) = drag(false, Modifiers::NONE, Modifiers::SHIFT);
    let (fitted, filled) = (shown(&before, &fit, a, b), shown(&before, &fill, a, b));
    assert!(fitted.max_elem() <= 1.0 + 1e-3 && fitted.max_elem() > 0.99, "a plain release fits the rectangle in the view: {fitted:?}");
    assert!(filled.min_elem() >= 1.0 - 1e-3 && filled.min_elem() < 1.01, "Shift fills the view with the rectangle: {filled:?}");
    assert!(filled.max_elem() > 1.5, "the rest of the rectangle is cut off: {filled:?}");
    assert!(fill.zoom > fit.zoom, "filling zooms in further than fitting");
    for after in [fit, fill] {
        let middle = after.to_screen(before.to_doc(a + (b - a) / 2.0));
        assert!((middle - after.rect.center()).length() < 0.5, "the rectangle's centre is the view's centre");
    }
}

#[trial]
fn shift_counts_only_when_held_at_the_release() {
    let (_, fit, _, _) = drag(false, Modifiers::NONE, Modifiers::NONE);
    let (_, held, _, _) = drag(false, Modifiers::SHIFT, Modifiers::SHIFT);
    let (_, late, _, _) = drag(false, Modifiers::NONE, Modifiers::SHIFT);
    let (_, early, _, _) = drag(false, Modifiers::SHIFT, Modifiers::NONE);
    assert!(held.zoom > fit.zoom, "Shift held throughout fills");
    assert_eq!(late, held, "Shift pressed during the drag and held through the release fills the same");
    assert_eq!(early, fit, "Shift let go before the release fits");
}

#[trial]
fn shift_leaves_zooming_out_and_scrubbing_alone() {
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    // Alt+drag, Shift+Alt+drag in zoom-in mode and any drag in zoom-out mode step one rung out.
    let (before, alt, _, _) = drag(false, Modifiers::NONE, Modifiers::ALT);
    let (_, both, _, _) = drag(false, Modifiers::NONE, shift_alt);
    let (_, out, _, _) = drag(true, Modifiers::NONE, Modifiers::NONE);
    let (_, out_shift, _, _) = drag(true, Modifiers::NONE, Modifiers::SHIFT);
    assert!(alt.zoom < before.zoom, "Alt steps out");
    assert_eq!(both, alt, "Shift+Alt steps out like Alt");
    assert_eq!(out_shift, out, "Shift changes nothing in zoom-out mode");
    // A scrub ends where the pointer left it, Shift or not.
    let scrub = |held: Modifiers| {
        let mut rig = Rig::new(tool(false, true), plain);
        let at = rig.centre();
        rig.fixture.hold(held);
        rig.press(at);
        rig.drag_to(at, at + Vec2::new(100.0, 0.0), 5, FRAME);
        rig.release(at + Vec2::new(100.0, 0.0), FRAME);
        rig.device()
    };
    assert_eq!(scrub(Modifiers::SHIFT), scrub(Modifiers::NONE), "Shift changes no scrub");
}

#[trial]
fn a_shift_rectangle_that_runs_onto_the_pasteboard_keeps_the_fit() {
    // At a quarter zoom the 1200 x 900 document shows as 300 x 225 points about the view's centre, with pasteboard
    // around it.
    let small = |room: egui::Rect| CanvasView::new(room, craft_behavior::kurbo::Point::new(600.0, 450.0), 0.25);
    let zoom = |held: Modifiers, (a, b): (Vec2, Vec2)| {
        let mut rig = Rig::new(tool(false, false), small);
        let centre = rig.centre();
        let (a, b) = (centre + a, centre + b);
        rig.fixture.hold(held);
        rig.press(a);
        rig.drag_to(a, b, 6, FRAME);
        rig.release(b, FRAME);
        rig.view()
    };
    let inside = (Vec2::new(-100.0, -20.0), Vec2::new(100.0, 20.0));
    let across = (Vec2::new(-100.0, -20.0), Vec2::new(200.0, 20.0));
    assert!(zoom(Modifiers::SHIFT, inside).zoom > zoom(Modifiers::NONE, inside).zoom, "a rectangle on the document fills");
    assert_eq!(zoom(Modifiers::SHIFT, across), zoom(Modifiers::NONE, across), "a rectangle onto the pasteboard fits, Shift or not");
}

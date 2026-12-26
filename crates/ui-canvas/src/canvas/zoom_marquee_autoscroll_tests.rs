//! photocraft#28540: a zoom rectangle whose corner is held past the canvas edge scrolls the view and grows. A child of
//! the view tools' tests, for their rig, which scrolls its view by the step the host reports, as an app does.

use super::{FRAME, Rig, options, plain};
use craft_behavior::CanvasView;
use craft_ui::canvas::ZoomTool;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{pointer, trial};
use egui::{Key, Modifiers, Pos2, vec2};

/// A drag from the canvas centre to past its right edge, held there for a while: the rig, the press, the point the
/// pointer rests at, and the view the press found.
fn held_past_the_edge(scrubby: bool) -> (Rig, Pos2, Pos2, CanvasView) {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, scrubby))), plain);
    let (press, before) = (rig.centre(), rig.view());
    let out = egui::pos2(before.rect.right() + 20.0, press.y + 60.0);
    rig.press(press);
    rig.drag_to(press, out, 4, FRAME);
    for _ in 0..20 {
        rig.tick(FRAME, Vec::new());
    }
    (rig, press, out, before)
}

#[trial]
fn a_zoom_rectangle_held_past_the_edge_scrolls_and_the_release_frames_all_of_it() {
    let (mut rig, press, out, before) = held_past_the_edge(false);
    let scrolled = rig.view();
    assert!(scrolled.center.x > before.center.x, "the view scrolls toward the pointer: {scrolled:?}");
    assert_eq!(scrolled.zoom, before.zoom, "without zooming");
    // The rectangle from the image point pressed to the image point under the pointer.
    let (from, to) = (before.to_doc(press), scrolled.to_doc(out));
    rig.release(out, FRAME);
    let after = rig.view();
    assert!((after.center - from.midpoint(to)).hypot() < 0.5, "the release centres the rectangle {from:?} to {to:?}: {after:?}");
    let (left, right) = (after.to_screen(from).x, after.to_screen(to).x);
    assert!((left - after.rect.left()).abs() < 1.0 && (right - after.rect.right()).abs() < 1.0, "from edge to edge: {left} to {right}");
}

#[trial]
fn space_moves_a_scrolling_zoom_rectangle_without_growing_it() {
    let (mut rig, _, _, _) = held_past_the_edge(false);
    rig.tick(FRAME, vec![key_press(Key::Space, Modifiers::NONE)]);
    let (view, size) = (rig.view(), rig.readout());
    for _ in 0..10 {
        rig.tick(FRAME, Vec::new());
    }
    assert!(rig.view().center.x > view.center.x, "the view still scrolls");
    assert!(size.is_some() && rig.readout() == size, "the rectangle keeps its size: {size:?} then {:?}", rig.readout());
}

#[trial]
fn a_scrub_held_past_the_edge_does_not_scroll() {
    let (mut rig, press, out, before) = held_past_the_edge(true);
    let view = rig.view();
    assert!((view.to_screen(before.to_doc(press)) - press).length() < 0.5, "the scrub zooms about the press point only: {view:?}");
    rig.tick(FRAME, vec![pointer::moved(out + vec2(0.0, 1.0))]);
    assert_eq!(rig.view(), view, "and a level pointer moves nothing");
}

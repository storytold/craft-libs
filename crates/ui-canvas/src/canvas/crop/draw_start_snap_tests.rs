//! Real pointer input for snapping the press and moving corners of a new crop.

use craft_behavior::geometry::{CropBox, SnapKind, SnapOptions, SnapTargets};
use craft_behavior::kurbo::Point;
use craft_behavior::kurbo::Rect;
use craft_behavior::{Axis, CanvasView};
use craft_host::target::Os;
use craft_ui::canvas::{CropOutside, Snap};
use craft_ui::testing::trial;
use craft_ui::testing::windows::set_os;
use egui::{Modifiers, Vec2};
use std::sync::Arc;

use super::{RECT, Rig, Setup, near};

fn targets(on: bool) -> Snap {
    let mut options = SnapOptions::default();
    options.on = on;
    let mut targets = SnapTargets::new().with_document(&options, Rect::new(35.0, 30.0, 365.0, 270.0), [], None);
    targets.add_rect(Rect::new(145.0, 106.0, 255.0, 216.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    Snap::new(Arc::new(targets), options)
}

#[trial]
fn a_new_crop_snaps_both_corners_and_reports_their_guides() {
    // Inside the untouched frame near the layer left edge and horizontal centre.
    let mut inside = Setup::untouched();
    inside.snap = Some(targets(true));
    let mut rig = Rig::new(CropBox::upright(RECT), inside);
    let (from, to) = (rig.at(147.0, 163.0), rig.at(253.0, 213.0));
    rig.press(from);
    rig.move_to(to);
    let expected = CropBox::upright(Rect::new(145.0, 161.0, 255.0, 216.0));
    assert!(near(&rig.crop(), &expected), "both corners snap: {:?}", rig.rect());
    let seen = rig.seen.borrow();
    for (along, position, kind) in [
        (Axis::Y, 145.0, SnapKind::LayerEdge),
        (Axis::X, 161.0, SnapKind::LayerCenter),
        (Axis::Y, 255.0, SnapKind::LayerEdge),
        (Axis::X, 216.0, SnapKind::LayerEdge),
    ] {
        assert!(seen.snapped.iter().any(|line| (line.along, line.position, line.kind) == (along, position, kind)));
    }
    drop(seen);
    rig.release(to);
    assert!(near(&rig.crop(), &expected));
    assert_eq!(rig.events().last(), Some(&"commit"));

    // Outside the existing frame near the document left edge and horizontal centre.
    let mut outside = Setup::new();
    outside.outside = CropOutside::NewFrame;
    outside.snap = Some(targets(true));
    let mut rig = Rig::new(CropBox::upright(RECT), outside);
    let (from, to) = (rig.at(37.0, 149.0), rig.at(277.25, 237.5));
    rig.drag(from, to, Modifiers::NONE);
    assert!(near(&rig.crop(), &CropBox::upright(Rect::new(35.0, 150.0, 277.25, 237.5))), "{:?}", rig.rect());
}

#[trial]
fn a_new_crop_uses_snap_at_button_down_for_its_start_and_live_modifiers_for_its_end() {
    // A macOS press with Control alone is a secondary click, so a press suspends snapping there with Option as well.
    for (os, at_press, in_drag) in [
        (Os::Linux, Modifiers::CTRL | Modifiers::COMMAND, Modifiers::CTRL | Modifiers::COMMAND),
        (Os::Mac, Modifiers::CTRL | Modifiers::ALT, Modifiers::CTRL),
    ] {
        for (on, press, drag, expected) in [
            (false, Modifiers::NONE, Modifiers::NONE, Rect::new(147.0, 163.0, 253.0, 213.0)),
            (true, at_press, Modifiers::NONE, Rect::new(147.0, 163.0, 255.0, 216.0)),
            (true, Modifiers::NONE, in_drag, Rect::new(145.0, 161.0, 253.0, 213.0)),
        ] {
            let mut setup = Setup::untouched();
            setup.snap = Some(targets(on));
            let mut rig = Rig::new(CropBox::upright(RECT), setup);
            set_os(&rig.frames.ctx, os);
            let (from, to) = (rig.at(147.0, 163.0), rig.at(253.0, 213.0));
            rig.frames.hold(press);
            rig.press(from);
            rig.frames.hold(drag);
            rig.move_to(to);
            rig.release(to);
            assert!(near(&rig.crop(), &CropBox::upright(expected)), "{os:?}, press {press:?}, drag {drag:?}: {:?}", rig.rect());
            assert_eq!(rig.events().last(), Some(&"commit"));
        }
    }
}

#[trial]
fn a_crop_with_both_corners_on_the_same_horizontal_guide_cancels() {
    let mut setup = Setup::new();
    setup.outside = CropOutside::NewFrame;
    setup.snap = Some(targets(true));
    let original = CropBox::upright(RECT);
    let mut rig = Rig::new(original, setup);
    let (from, to) = (rig.at(37.0, 149.0), rig.at(147.0, 152.0));
    rig.press(from);
    rig.move_to(to);
    assert!(rig.seen.borrow().snapped.iter().any(|line| line.along == Axis::X && line.position == 150.0));
    rig.release(to);
    assert!(near(&rig.crop(), &original));
    assert_eq!(rig.events().last(), Some(&"cancel"));
}

/// At a zoom where a frame of a few document units has no extent on screen, a draw that ends there cancels: the overlay
/// shows nothing for it, so the release does not commit the last frame it showed.
#[trial]
fn a_drawn_frame_with_no_extent_on_screen_cancels_on_release() {
    let mut setup = Setup::new();
    setup.outside = CropOutside::NewFrame;
    setup.view = CanvasView::new(egui::Rect::ZERO, Point::new(200.0, 150.0), 1e-4);
    let original = CropBox::upright(RECT);
    let mut rig = Rig::new(original, setup);
    let from = rig.at(200.0, 150.0) + Vec2::new(100.0, 100.0);
    let (away, back) = (from + Vec2::new(40.0, 40.0), from + Vec2::new(5e-4, 5e-4));
    rig.press(from);
    rig.move_to(away);
    rig.move_to(back);
    rig.release(back);
    assert!(near(&rig.crop(), &original), "{:?}", rig.rect());
    assert_eq!(rig.events().last(), Some(&"cancel"));
}

#[trial]
fn a_crop_whose_end_snaps_back_onto_its_snapped_start_cancels() {
    let mut setup = Setup::untouched();
    setup.snap = Some(targets(true));
    let original = CropBox::upright(RECT);
    let mut rig = Rig::new(original, setup);
    let (from, away, back) = (rig.at(147.0, 163.0), rig.at(253.0, 213.0), rig.at(146.0, 162.0));
    rig.press(from);
    rig.move_to(away);
    // The frame with no size shows as nothing, as the release cancels it, not as the last sized frame (#5482).
    let look = rig.move_look(back);
    assert!(look.outline.is_none() && look.dashes == 0 && look.shield == 0, "a frame shows: {:?}", look.outline);
    let tree = rig.frames.tree();
    let sizes: Vec<_> =
        tree.update().nodes.iter().filter_map(|(_, node)| node.value()).filter(|value| value.contains('×')).map(str::to_owned).collect();
    assert!(!sizes.is_empty() && sizes.iter().all(|size| !size.contains("110")), "the last sized frame is announced: {sizes:?}");
    rig.release(back);
    assert!(near(&rig.crop(), &original), "{:?}", rig.rect());
    assert_eq!(rig.events().last(), Some(&"cancel"));
}

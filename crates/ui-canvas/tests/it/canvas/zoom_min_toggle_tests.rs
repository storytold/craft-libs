//! Zoom Tool clicks at the document floor, including a minimum between two ladder rungs.

use super::{CanvasView, Modifiers, Point, Rig, Size, ViewCommands, ViewTarget, ZoomTool, options, pinned, trial};
use craft_behavior::{ZoomFloor, ZoomScheme};

#[trial]
fn an_opted_in_zoom_out_click_alternates_at_the_floor_about_the_pointer() {
    // Photoshop's least zoom is never below its lowest rung (0.1 %), so a document of 3000 x 2001 or 3000 x 3000 floors at
    // that rung and the click back goes to the rung above it. A scheme whose floor reaches lower than Photoshop's can floor
    // between two rungs (3000 x 2001: just under the 0.1 % rung, inside the ladder's rung tolerance) or below the
    // lowest one, where the way back has no rung to step to.
    let photoshop = ZoomScheme::PHOTOSHOP;
    let mut shorter_side = ZoomScheme::PHOTOSHOP;
    shorter_side.floor = ZoomFloor::shorter_side_within(2.0, 0.0001, 0.5);
    for (scheme, document, rung) in [
        (photoshop, Size::new(3000.0, 2000.0), 0.002),
        (photoshop, Size::new(2000.0, 1500.0), 0.002),
        (photoshop, Size::new(10.0, 10.0), 0.25),
        (photoshop, Size::new(4.0, 4.0), 2.0 / 3.0),
        (photoshop, Size::new(3000.0, 2001.0), 0.002),
        (photoshop, Size::new(3000.0, 3000.0), 0.002),
        (shorter_side, Size::new(3000.0, 2001.0), 0.001),
        (shorter_side, Size::new(3000.0, 3000.0), 0.001),
    ] {
        let minimum = scheme.min(document);
        // Model an app that stores the device zoom in f32 at a non-default interface scale.
        let ppp = 2.0;
        let start = move |room| {
            let center = Point::new(document.width / 2.0, document.height / 2.0);
            let zoom = CanvasView::points_per_unit(f64::from(minimum as f32), ppp);
            CanvasView::new(room, center, zoom)
        };
        for (alt, scrubby) in [(false, false), (false, true), (true, false), (true, true)] {
            let nav = options(|o| {
                o.overscroll = true;
                o.animated_zoom = false;
                o.scrubby_zoom = scrubby;
                o.zoom_out_click_toggles_minimum = true;
            });
            let mut tool = ZoomTool::new(nav);
            tool.out = !alt;
            let mut rig = Rig::scoped_document(tool, ppp, nav, document, scheme, start);
            assert!((rig.ppp() - ppp).abs() < f32::EPSILON, "the viewport uses the requested scale");
            assert!((rig.device() / minimum - 1.0).abs() <= f64::from(f32::EPSILON), "{document:?}: starts at the document minimum");
            if alt {
                rig.fixture.hold(Modifiers::ALT);
            }
            let at = rig.centre() + egui::vec2(64.0, -37.0);
            for wanted in [rung, minimum, rung, minimum] {
                let before = rig.view();
                rig.click(at);
                assert!((rig.device() - wanted).abs() < 1e-7, "{document:?}: {} vs {wanted}", rig.device());
                assert!(pinned(&before, &rig.view(), at), "{document:?}: pasteboard anchor moved");
            }
        }
    }
}

#[trial]
fn a_default_zoom_out_click_and_the_view_command_stay_at_the_floor() {
    let scheme = ZoomScheme::PHOTOSHOP;
    let document = Size::new(10.0, 10.0);
    let minimum = scheme.min(document);
    let nav = options(|o| o.animated_zoom = false);
    let start = move |room| CanvasView::new(room, Point::new(5.0, 5.0), minimum);
    let mut tool = ZoomTool::new(nav);
    tool.out = true;
    let mut rig = Rig::scaled_document(tool, 1.0, nav, document, scheme, start);
    let at = rig.centre();
    rig.click(at);
    assert_eq!(rig.device(), minimum);

    let mut view = rig.view();
    ViewCommands::ZoomOut.apply(&mut view, &ViewTarget::from(document), None, 1.0, &scheme);
    assert_eq!(view, rig.view());
}

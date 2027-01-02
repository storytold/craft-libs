//! The Zoom tool's press held still (photocraft#17790): from about half a second it zooms slowly and speeds up, as
//! measured in the reference application, about the pressed point; Animated Zoom off, a hold is one click step.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_ui::canvas::{Canvas, CanvasTool, HoldZoom, NavigationOptions, ToolHost, ZoomTool, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Large enough to fill the canvas at a quarter of its size, so the canvas keeps the view where the hold puts it.
const DOCUMENT: Size = Size::new(8000.0, 6000.0);
/// The test frames' step: the fixture's clock moves on a sixtieth of a second a frame.
const FRAME: f64 = 1.0 / 60.0;
/// How far a held zoom may be from the measured one, as a factor either way.
const TOLERANCE: f64 = 0.15;

/// A Zoom tool on a canvas showing the document at 100 %.
struct HoldRig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
}

impl HoldRig {
    fn new(animated: bool) -> Self {
        let mut options = NavigationOptions::default();
        options.animated_zoom = animated;
        let mut tool: Box<dyn CanvasTool> = Box::new(ZoomTool::new(options));
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let shown_view = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let ppp = f64::from(ui.ctx().pixels_per_point());
            let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(4000.0, 3000.0), 1.0 / ppp));
            let mut reply = None;
            let shown = Canvas::new("Document").navigation(options).view(current).document(DOCUMENT).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(ToolHost::new().run(ui, &pass, &mut *tool));
                }
            });
            let reply = reply.unwrap_or_default();
            shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
        });
        fixture.settle();
        Self { fixture, view }
    }

    fn view(&self) -> CanvasView {
        self.view.get().expect("the canvas ran")
    }

    /// Presses at a point off the centre, holds still for `seconds` and releases. Returns the zoom after the release
    /// as a factor of the zoom before the press, and the farthest the pressed image point strayed from under the
    /// pointer while held, in image pixels.
    fn hold(&mut self, seconds: f64, mods: Modifiers) -> (f64, f64) {
        let view = self.view();
        let at = view.rect.center() + Vec2::new(83.0, -47.0);
        let pressed = view.to_doc(at);
        let before = view.zoom;
        self.fixture.hold(mods).frame(vec![pointer::moved(at)]).frame_held(vec![pointer::press(at)]);
        let mut strayed: f64 = 0.0;
        for _ in 0..(seconds / FRAME).round() as usize {
            self.fixture.frame(Vec::new());
            strayed = strayed.max(self.view().to_doc(at).distance(pressed));
        }
        self.fixture.frame_held(vec![pointer::release(at)]).idle(60);
        (self.view().zoom / before, strayed)
    }
}

fn near(got: f64, want: f64) -> bool {
    got >= want * (1.0 - TOLERANCE) && got <= want * (1.0 + TOLERANCE)
}

#[trial]
fn a_held_press_follows_the_measured_curve() {
    for (seconds, want) in [(0.6, 1.060), (1.0, 1.309), (1.5, 2.107), (2.0, 3.862), (3.0, 7.892)] {
        let mut rig = HoldRig::new(true);
        let (factor, strayed) = rig.hold(seconds, Modifiers::NONE);
        assert!(near(factor, want), "held {seconds} s: x{factor:.3}, measured x{want}");
        assert!(strayed < 0.5, "held {seconds} s: the pressed point strayed {strayed} image px");
    }
}

#[trial]
fn a_held_press_with_alt_zooms_out_along_the_curve() {
    let mut rig = HoldRig::new(true);
    let (factor, strayed) = rig.hold(2.0, Modifiers::ALT);
    assert!(near(factor, 0.265), "held 2 s with Alt: x{factor:.3}, measured x0.265");
    assert!(strayed < 0.5, "the pressed point strayed {strayed} image px");
}

#[trial]
fn a_press_released_before_the_delay_is_one_click_step() {
    let mut rig = HoldRig::new(true);
    let (factor, _) = rig.hold(HoldZoom::DELAY - 0.1, Modifiers::NONE);
    assert!((factor - 2.0).abs() < 1e-6, "a short press steps to 200 %, got x{factor}");
}

/// A hold released after the delay but before the zoom shows is no click, so it zooms already, a little.
#[trial]
fn a_hold_released_soon_after_the_delay_zooms_a_little() {
    let mut rig = HoldRig::new(true);
    let (factor, _) = rig.hold(HoldZoom::DELAY + 0.1, Modifiers::NONE);
    assert!(factor > 1.0 && factor < 1.06, "released at 0.4 s: x{factor}");
}

#[trial]
fn without_animated_zoom_a_long_hold_is_one_click_step() {
    let mut rig = HoldRig::new(false);
    let (factor, _) = rig.hold(3.0, Modifiers::NONE);
    assert!((factor - 2.0).abs() < 1e-6, "Animated Zoom off: a 3 s hold steps to 200 %, got x{factor}");
}

/// The same hold gives the same zoom at any frame rate: the curve runs on wall time, not on passes.
#[trial]
fn the_curve_does_not_depend_on_the_frame_rate() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let at = Pos2::new(311.0, 207.0);
    let held = |fps: f64| {
        let mut view = CanvasView::new(rect, Point::new(4000.0, 3000.0), 1.0);
        let mut hold = HoldZoom::press(at, view.to_doc(at), 10.0);
        let frames = (2.5 * fps).round() as usize;
        for frame in 1..=frames {
            hold.advance(&mut view, 10.0 + frame as f64 / fps, false, DOCUMENT, 1.0, &ZoomScheme::PHOTOSHOP);
        }
        view.zoom
    };
    let (slow, fast) = (held(24.0), held(144.0));
    assert!((slow / fast - 1.0).abs() < 1e-9, "24 fps x{slow}, 144 fps x{fast}");
}

/// A stalled pass zooms only a capped step, but the curve keeps wall time: the frame after the stall zooms as much as
/// the same frame of a hold that never stalled.
#[trial]
fn a_stalled_pass_leaves_the_curve_on_wall_time() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let at = Pos2::new(311.0, 207.0);
    let frame = 1.0 / 60.0;
    // The zoom gained in the frame from 0.8 s to 0.8 s + one frame after passes at `times`, and the zoom before it.
    let last_frame = |times: &[f64]| {
        let mut view = CanvasView::new(rect, Point::new(4000.0, 3000.0), 1.0);
        let mut hold = HoldZoom::press(at, view.to_doc(at), 0.0);
        for &time in times {
            hold.advance(&mut view, time, false, DOCUMENT, 1.0, &ZoomScheme::PHOTOSHOP);
        }
        let before = view.zoom;
        hold.advance(&mut view, 0.8 + frame, false, DOCUMENT, 1.0, &ZoomScheme::PHOTOSHOP);
        (view.zoom / before, before)
    };
    let smooth: Vec<f64> = (18..=48).map(|n| n as f64 * frame).collect();
    let (after_stall, stalled_total) = last_frame(&[0.3, 0.8]);
    let (unstalled, smooth_total) = last_frame(&smooth);
    assert!(after_stall > 1.0, "the frame after the stall zooms: x{after_stall}");
    assert!((after_stall / unstalled - 1.0).abs() < 1e-9, "after the stall x{after_stall}, without x{unstalled}");
    assert!(stalled_total < smooth_total, "the stall zoomed only a capped step: {stalled_total} against {smooth_total}");
}

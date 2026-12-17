//! A zoom step (a Zoom tool click, Zoom In, Zoom Out, 100%) eases in: it speeds up, stays linear in scale and stops at
//! its zoom after about 185 ms (photocraft#18683). Fit on Screen keeps the canvas's other ease, and reduced motion or
//! Animated Zoom off still jump.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, MotionMode};
use craft_ui::canvas::{Canvas, CanvasSpace, NavigationOptions, ToolHost, ViewCommands, ViewRequest, ZoomTool, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The fixture's frame time.
const FRAME: f64 = 1.0 / 60.0;

/// The selected Zoom tool behind a host on a large document, keeping the space the canvas showed in its last pass; the
/// canvas takes the view requests queued for the next frame.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    space: Rc<Cell<Option<CanvasSpace>>>,
    queued: Rc<RefCell<Vec<ViewRequest>>>,
}

impl Rig {
    /// A 4000 px square document at `zoom` about its centre, under `motion`, with Animated Zoom `animated`.
    fn new(zoom: f64, motion: MotionMode, animated: bool) -> Self {
        let document = Size::new(4000.0, 4000.0);
        let mut options = NavigationOptions::default();
        options.animated_zoom = animated;
        options.zoom_clicked_point_to_center = false;
        let middle = Point::new(document.width / 2.0, document.height / 2.0);
        let mut tool = ZoomTool::new(options);
        let (view, space) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(None::<CanvasSpace>)));
        let queued = Rc::new(RefCell::new(Vec::new()));
        let (kept_view, kept_space, asked) = (Rc::clone(&view), Rc::clone(&space), Rc::clone(&queued));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = kept_view.get().unwrap_or_else(|| CanvasView::new(room, middle, zoom));
            let mut reply = None;
            let requests = std::mem::take(&mut *asked.borrow_mut());
            let canvas = Canvas::new("Document").document(document).navigation(options).view(current);
            let shown = canvas.queued(&requests).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(ToolHost::new().run(ui, &pass, &mut tool));
                }
            });
            kept_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            kept_space.set(shown.output.space);
        });
        fixture.motion(motion);
        fixture.settle();
        Self { fixture, view, space, queued }
    }

    fn space(&self) -> CanvasSpace {
        self.space.get().expect("a canvas given a view publishes its space")
    }

    /// A Zoom tool click off the middle: the clicked point and the document point under it.
    fn click(&mut self) -> (Pos2, Point) {
        let before = self.view.get().expect("the canvas ran");
        let at = before.rect.center() + Vec2::new(-90.0, 60.0);
        let doc = before.to_doc(at);
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
        (at, doc)
    }

    /// The view command `command` asked of the canvas, as its key or menu row asks it.
    fn command(&mut self, command: ViewCommands) {
        self.queued.borrow_mut().push(ViewRequest::Command(command));
    }

    /// The frames of the ease the last input started, from the frame it begins in to the first frame that shows the
    /// target, each with its time since the ease began.
    fn ease(&mut self) -> Vec<(f64, CanvasSpace)> {
        let mut frames = Vec::new();
        for _ in 0..240 {
            self.fixture.frame(vec![]);
            let space = self.space();
            if space.easing() || !frames.is_empty() {
                frames.push((frames.len() as f64 * FRAME, space));
            }
            if !frames.is_empty() && !space.easing() {
                return frames;
            }
        }
        panic!("the zoom eases and ends: {:?}", self.space());
    }
}

/// How far each frame of `ease` has gone along its change of scale, 0 at the start, 1 at the target.
fn fractions(ease: &[(f64, CanvasSpace)]) -> Vec<(f64, f64)> {
    let (from, to) = (ease[0].1.view.zoom, ease[ease.len() - 1].1.target().zoom);
    ease.iter().map(|(t, space)| (*t, (space.view.zoom - from) / (to - from))).collect()
}

/// `ease` is a zoom step: it speeds up from rest, has covered at most 15% of its scale change at a quarter of its time
/// and at most 70% at three quarters, and stops at the target 170-200 ms after it began.
fn steps(ease: &[(f64, CanvasSpace)]) {
    let fractions = fractions(ease);
    // The step ends after its last frame on the way and by the first frame at the target.
    let (eased, landed) = (fractions[fractions.len() - 2].0, fractions[fractions.len() - 1].0);
    assert!(landed >= 0.170 && eased < 0.200, "the step lands 170-200 ms after it began, here by {landed} s: {fractions:?}");
    for (t, p) in &fractions {
        if *t <= eased * 0.25 {
            assert!(*p <= 0.15, "at a quarter of its time the step has covered at most 15%: {fractions:?}");
        }
        if *t <= eased * 0.75 {
            assert!(*p <= 0.70, "at three quarters of its time the step has covered at most 70%: {fractions:?}");
        }
    }
    let moves: Vec<f64> = fractions.windows(2).map(|pair| pair[1].1 - pair[0].1).collect();
    // The last frame jumps from wherever the ease was to the target: only the frames on the way speed up.
    let on_the_way = &moves[..moves.len() - 1];
    assert!(on_the_way.windows(2).all(|pair| pair[1] >= pair[0] - 1e-9), "each frame of the step moves further than the last: {fractions:?}");
    let target = ease[ease.len() - 1].1;
    assert!(!target.easing() && target.view.zoom == target.target().zoom, "the step stops at its target: {target:?}");
}

#[trial]
fn a_zoom_click_speeds_up_and_stops_at_its_target_with_the_clicked_point_under_the_pointer() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    let (at, doc) = rig.click();
    let ease = rig.ease();
    steps(&ease);
    assert!(ease[ease.len() - 1].1.view.zoom > ease[0].1.view.zoom, "the click zooms in");
    let ppp = rig.fixture.ctx().pixels_per_point();
    for (_, space) in &ease {
        assert!(space.view.to_screen(doc).distance(at) * ppp <= 1.0, "the clicked point stays under the pointer: {space:?}");
    }
}

#[trial]
fn zoom_in_zoom_out_and_100_percent_step_the_same_way_about_the_view_centre() {
    for (zoom, command) in [(1.0, ViewCommands::ZoomIn), (1.0, ViewCommands::ZoomOut), (0.25, ViewCommands::ActualPixels)] {
        let mut rig = Rig::new(zoom, MotionMode::Full, true);
        let centre = rig.space().view.center;
        rig.command(command);
        let ease = rig.ease();
        steps(&ease);
        assert_ne!(ease[0].1.view.zoom, ease[ease.len() - 1].1.view.zoom, "{command:?} changes the zoom");
        for (_, space) in &ease {
            assert!((space.view.center - centre).hypot() < 1e-6, "{command:?} keeps the view centre: {space:?}");
        }
    }
}

#[trial]
fn fit_on_screen_keeps_the_ease_that_starts_fast() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    rig.command(ViewCommands::FitOnScreen);
    let fractions = fractions(&rig.ease());
    let landed = fractions.last().map_or(0.0, |(t, _)| *t);
    let early = fractions.iter().filter(|(t, _)| *t > 0.0 && *t <= landed * 0.25).map(|(_, p)| *p).fold(0.0, f64::max);
    assert!(early > 0.5, "Fit on Screen covers most of its change in its first quarter, as before: {fractions:?}");
}

#[trial]
fn reduced_motion_and_animated_zoom_off_still_jump_to_the_step() {
    for (motion, animated) in [(MotionMode::Reduced, true), (MotionMode::Full, false)] {
        let mut rig = Rig::new(1.0, motion, animated);
        let before = rig.space().view.zoom;
        rig.click();
        rig.fixture.frame(vec![]);
        let space = rig.space();
        assert!(!space.easing() && space.view.zoom > before, "{motion:?}, Animated Zoom {animated}: the click jumps: {space:?}");
        rig.command(ViewCommands::ZoomIn);
        rig.fixture.frame(vec![]);
        let after = rig.space();
        assert!(!after.easing() && after.view.zoom > space.view.zoom, "{motion:?}, Animated Zoom {animated}: Zoom In jumps: {after:?}");
    }
}

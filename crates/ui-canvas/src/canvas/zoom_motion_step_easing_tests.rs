//! A zoom step (a Zoom tool click, Zoom In, Zoom Out, 100%) eases in: it speeds up, stays linear in scale and stops at
//! its zoom after about 185 ms (photocraft#18683). Fit on Screen keeps the canvas's other ease, and reduced motion or
//! Animated Zoom off still jump. A click during a step's ease, of the selected Zoom tool or of the one Cmd+Space lends,
//! steps on from the zoom the ease heads for.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, MotionMode};
use craft_ui::canvas::{
    Canvas, CanvasSpace, CanvasTool, HandTool, HoldZoom, Momentary, MomentaryCommands, NavigationOptions, ToolHost, ViewCommands, ViewRequest,
    ZoomTool, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::commands::FirePhase;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The fixture's frame time.
const FRAME: f64 = 1.0 / 60.0;

/// The Zoom tool behind a host on a large document, selected or lent by Cmd+Space over the selected Hand, keeping the
/// space the canvas showed in its last pass; the canvas takes the view requests queued for the next frame.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    space: Rc<Cell<Option<CanvasSpace>>>,
    queued: Rc<RefCell<Vec<ViewRequest>>>,
    /// Cmd+Space lends the Zoom tool over the selected Hand instead of the Zoom tool being selected.
    lent: bool,
}

impl Rig {
    /// A 4000 px square document at `zoom` about its centre, under `motion`, with Animated Zoom `animated`.
    fn new(zoom: f64, motion: MotionMode, animated: bool) -> Self {
        Self::with(zoom, motion, animated, false, false, false)
    }

    /// [`new`](Self::new), with the Hand selected and Cmd+Space held when `lent`, so the momentary set lends the Zoom
    /// tool, Zoom Clicked Point to Center `centre`, and zoom-out clicks toggling the minimum `minimum_toggle`.
    fn with(zoom: f64, motion: MotionMode, animated: bool, lent: bool, centre: bool, minimum_toggle: bool) -> Self {
        let document = Size::new(4000.0, 4000.0);
        let mut options = NavigationOptions::default();
        options.animated_zoom = animated;
        options.zoom_clicked_point_to_center = centre;
        options.zoom_out_click_toggles_minimum = minimum_toggle;
        let middle = Point::new(document.width / 2.0, document.height / 2.0);
        let mut tool: Box<dyn CanvasTool> = if lent { Box::new(HandTool::new(options)) } else { Box::new(ZoomTool::new(options)) };
        let mut momentary = Momentary::new(options);
        if lent {
            momentary.fired(MomentaryCommands::Hand, FirePhase::Press);
        }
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
                    reply = Some(ToolHost::new().momentary(&mut momentary).run(ui, &pass, &mut *tool));
                }
            });
            kept_view.set(Some(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current)));
            kept_space.set(shown.output.space);
        });
        fixture.motion(motion);
        if lent {
            fixture.hold(Modifiers::COMMAND);
        }
        fixture.settle();
        Self { fixture, view, space, queued, lent }
    }

    fn space(&self) -> CanvasSpace {
        self.space.get().expect("a canvas given a view publishes its space")
    }

    /// One frame with the rig's keys held.
    fn frame(&mut self, events: Vec<egui::Event>) {
        if self.lent {
            self.fixture.frame_held(events);
        } else {
            self.fixture.frame(events);
        }
    }

    /// A Zoom tool click off the middle: the clicked point and the document point under it.
    fn click(&mut self) -> (Pos2, Point) {
        let before = self.view.get().expect("the canvas ran");
        let at = before.rect.center() + Vec2::new(-90.0, 60.0);
        let doc = before.to_doc(at);
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)]);
        (at, doc)
    }

    /// A click at `at` while a zoom eases, with no move first: the document point shown under it in the frame of the
    /// release, which the click steps about.
    fn click_at(&mut self, at: Pos2) -> Point {
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)]);
        self.space().view.to_doc(at)
    }

    /// An Alt+click at `at` of the selected Zoom tool while a zoom eases, with no move first.
    fn alt_click_at(&mut self, at: Pos2) {
        self.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::press(at)]);
        self.fixture.frame_held(vec![pointer::release(at)]);
        self.fixture.hold(Modifiers::NONE);
    }

    /// Frames until no zoom eases: the space then shown.
    fn settle_ease(&mut self) -> CanvasSpace {
        for _ in 0..240 {
            self.frame(vec![]);
            if !self.space().easing() {
                return self.space();
            }
        }
        panic!("the zoom eases and ends: {:?}", self.space());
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
            self.frame(vec![]);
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
fn a_click_during_a_step_steps_on_from_its_target_for_the_selected_and_the_lent_zoom_tool() {
    for lent in [false, true] {
        let mut rig = Rig::with(1.0, MotionMode::Full, true, lent, false, false);
        let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
        let scheme = rig.space().zoom_scheme();
        let start = rig.space().view.zoom * f64::from(ppp);
        let two_steps = scheme.step(scheme.step(start, 1, size), 1, size);
        let (at, _) = rig.click();
        rig.frame(vec![]);
        rig.frame(vec![]);
        let midway = rig.space();
        assert!(midway.easing() && midway.view.zoom < midway.target().zoom, "lent {lent}: the first step still eases: {midway:?}");
        let doc = rig.click_at(at);
        let mut frames = 0;
        while rig.space().easing() {
            let space = rig.space();
            assert!(space.view.zoom <= space.target().zoom, "lent {lent}: the second step does not pass its zoom: {space:?}");
            assert!(space.view.to_screen(doc).distance(at) * ppp <= 1.0, "lent {lent}: the point clicked stays under the pointer: {space:?}");
            rig.frame(vec![]);
            frames += 1;
            assert!(frames < 240, "lent {lent}: the ease ends");
        }
        let landed = rig.space();
        assert!((landed.view.zoom * f64::from(ppp) / two_steps - 1.0).abs() < 1e-9, "lent {lent}: two clicks step twice, to {two_steps}: {landed:?}");
        assert!(landed.view.to_screen(doc).distance(at) * ppp <= 1.0, "lent {lent}: the point clicked ends under the pointer: {landed:?}");
    }
}

#[trial]
fn a_command_step_started_after_a_press_supplies_the_target_for_the_clicks_release() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = rig.space().zoom_scheme();
    let start = rig.space().view.zoom * f64::from(ppp);
    let two_steps = scheme.step(scheme.step(start, 1, size), 1, size);
    let at = rig.space().view.rect.center() + Vec2::new(-90.0, 60.0);
    rig.frame(vec![pointer::moved(at)]);
    rig.frame(vec![pointer::press(at)]);
    assert!(!rig.space().easing(), "the press finds no ease: {:?}", rig.space());
    rig.command(ViewCommands::ZoomIn);
    rig.frame(vec![]);
    assert!(rig.space().easing(), "the command starts an ease before the release: {:?}", rig.space());
    rig.frame(vec![pointer::release(at)]);
    let landed = rig.settle_ease();
    assert!(
        (landed.view.zoom * f64::from(ppp) / two_steps - 1.0).abs() < 1e-9,
        "the release steps past the command's target, to {two_steps}: {landed:?}"
    );
}

#[trial]
fn a_command_ease_that_starts_and_ends_during_a_press_still_counts_as_a_step() {
    for lent in [false, true] {
        for command in [ViewCommands::ZoomIn, ViewCommands::ZoomOut] {
            let mut rig = Rig::with(1.0, MotionMode::Full, true, lent, false, false);
            let ppp = f64::from(rig.fixture.ctx().pixels_per_point());
            let size = Size::new(4000.0, 4000.0);
            let at = rig.space().view.rect.center() + Vec2::new(-90.0, 60.0);
            rig.frame(vec![pointer::moved(at)]);
            rig.frame(vec![pointer::press(at)]);
            assert!(!rig.space().easing(), "the press starts idle");
            rig.command(command);
            rig.frame(vec![]);
            assert!(rig.space().easing(), "the command starts an ease");
            let target = rig.space().target().zoom * ppp;
            let next = rig.space().zoom_scheme().step(target, 1, size);
            let mut frames = 0;
            while rig.space().easing() {
                rig.frame(vec![]);
                frames += 1;
                assert!(f64::from(frames + 2) * FRAME < HoldZoom::DELAY, "the ease ends before hold zoom starts");
            }
            rig.frame(vec![pointer::release(at)]);
            let doc = rig.space().view.to_doc(at);
            let landed = rig.settle_ease();
            assert!((landed.view.zoom * ppp / next - 1.0).abs() < 1e-9, "lent {lent}: the click steps from the completed command: {landed:?}");
            assert!(landed.view.to_screen(doc).distance(at) <= 1.0, "the release keeps its shown point anchored");
        }
    }
}

#[trial]
fn an_idle_press_keeps_its_start_view_even_after_an_earlier_press_observed_easing() {
    for lent in [false, true] {
        for prior in [false, true] {
            let mut rig = Rig::with(1.0, MotionMode::Full, true, lent, false, false);
            if prior {
                rig.click();
                rig.frame(vec![]);
                rig.click();
                rig.settle_ease();
            }
            let ppp = f64::from(rig.fixture.ctx().pixels_per_point());
            let at = rig.space().view.rect.center();
            rig.frame(vec![pointer::moved(at)]);
            rig.frame(vec![pointer::press(at)]);
            assert!(!rig.space().easing(), "this press starts idle");
            let next = rig.space().zoom_scheme().step(rig.space().view.zoom * ppp, 1, Size::new(4000.0, 4000.0));
            // A placement jumps, so it must not make this click step from a new ease target.
            rig.queued.borrow_mut().push(ViewRequest::Place(ViewCommands::ZoomIn));
            rig.frame(vec![]);
            assert!(!rig.space().easing(), "placement does not ease");
            rig.frame(vec![pointer::release(at)]);
            let landed = rig.settle_ease();
            assert!((landed.view.zoom * ppp / next - 1.0).abs() < 1e-9, "lent {lent}, prior {prior}: idle click uses its press view: {landed:?}");
        }
    }
}

#[trial]
fn a_second_click_elsewhere_during_a_step_keeps_the_point_shown_under_it_under_the_pointer() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = rig.space().zoom_scheme();
    let start = rig.space().view.zoom * f64::from(ppp);
    let two_steps = scheme.step(scheme.step(start, 1, size), 1, size);
    let (at, _) = rig.click();
    rig.frame(vec![]);
    rig.frame(vec![]);
    assert!(rig.space().easing(), "the first step eases: {:?}", rig.space());
    let at2 = at + Vec2::new(180.0, -120.0);
    let doc = rig.click_at(at2);
    let mut frames = 0;
    while rig.space().easing() {
        let space = rig.space();
        assert!(space.view.to_screen(doc).distance(at2) * ppp <= 1.0, "the second point stays under the pointer: {space:?}");
        rig.frame(vec![]);
        frames += 1;
        assert!(frames < 240, "the ease ends");
    }
    let landed = rig.space();
    assert!((landed.view.zoom * f64::from(ppp) / two_steps - 1.0).abs() < 1e-9, "two clicks step twice, to {two_steps}: {landed:?}");
    assert!(landed.view.to_screen(doc).distance(at2) * ppp <= 1.0, "the second point ends under the pointer: {landed:?}");
}

#[trial]
fn a_press_during_a_step_whose_ease_ends_before_the_release_steps_from_that_target() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = rig.space().zoom_scheme();
    let two_steps = scheme.step(scheme.step(1.0 * f64::from(ppp), 1, size), 1, size);
    let (at, _) = rig.click();
    rig.frame(vec![]);
    rig.frame(vec![]);
    assert!(rig.space().easing(), "the first step eases: {:?}", rig.space());
    rig.frame(vec![pointer::press(at)]);
    // The button stays down until the ease has ended, and comes up before a held press starts zooming.
    let mut frames = 0;
    while rig.space().easing() {
        rig.frame(vec![]);
        frames += 1;
        assert!(f64::from(frames + 1) * FRAME < HoldZoom::DELAY, "the first step ends before a held press starts zooming");
    }
    rig.frame(vec![pointer::release(at)]);
    let landed = rig.settle_ease();
    assert!((landed.view.zoom * f64::from(ppp) / two_steps - 1.0).abs() < 1e-9, "the press counts as a second step, to {two_steps}: {landed:?}");
}

#[trial]
fn an_alt_click_during_a_zoom_in_step_steps_out_from_its_target() {
    let mut rig = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = rig.space().zoom_scheme();
    let (at, _) = rig.click();
    rig.frame(vec![]);
    rig.frame(vec![]);
    let target = rig.space().target().zoom * f64::from(ppp);
    assert!(rig.space().easing(), "the step eases: {:?}", rig.space());
    let doc = rig.space().view.to_doc(at);
    rig.alt_click_at(at);
    let landed = rig.settle_ease();
    let back = scheme.step(target, -1, size);
    assert!((landed.view.zoom * f64::from(ppp) / back - 1.0).abs() < 1e-9, "the Alt+click steps out from {target} to {back}: {landed:?}");
    assert!(landed.view.to_screen(doc).distance(at) * ppp <= 1.0, "the point clicked stays under the pointer: {landed:?}");
}

#[trial]
fn with_clicked_point_to_center_a_click_during_a_step_centres_the_point_shown_under_it() {
    let mut rig = Rig::with(1.0, MotionMode::Full, true, false, true, false);
    let (ppp, size) = (rig.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = rig.space().zoom_scheme();
    let two_steps = scheme.step(scheme.step(1.0 * f64::from(ppp), 1, size), 1, size);
    let (at, _) = rig.click();
    rig.frame(vec![]);
    rig.frame(vec![]);
    assert!(rig.space().easing(), "the first step eases: {:?}", rig.space());
    let doc = rig.click_at(at);
    let landed = rig.settle_ease();
    assert!((landed.view.zoom * f64::from(ppp) / two_steps - 1.0).abs() < 1e-9, "two clicks step twice, to {two_steps}: {landed:?}");
    let centre = landed.view.rect.center();
    assert!(landed.view.to_screen(doc).distance(centre) * ppp <= 1.0, "the point shown under the second click ends at the centre: {landed:?}");
}

#[trial]
fn a_click_at_the_zoom_limit_during_a_step_lets_the_step_land_there() {
    let probe = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (probe.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = probe.space().zoom_scheme();
    let most = scheme.max_device();
    let below = scheme.step(most, -1, size);
    assert!(below < most, "the ladder has a rung below its greatest zoom");
    let mut rig = Rig::new(below / f64::from(ppp), MotionMode::Full, true);
    let (at, _) = rig.click();
    rig.frame(vec![]);
    rig.frame(vec![]);
    assert!(rig.space().easing(), "the step to the greatest zoom eases: {:?}", rig.space());
    rig.click_at(at);
    let landed = rig.settle_ease();
    assert!((landed.view.zoom * f64::from(ppp) / most - 1.0).abs() < 1e-9, "the step still lands at the greatest zoom {most}: {landed:?}");
}

#[trial]
fn an_alt_click_during_a_step_to_the_minimum_lets_the_step_land_there() {
    let probe = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (probe.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = probe.space().zoom_scheme();
    let minimum = scheme.min(size);
    let above = scheme.step(minimum, 1, size);
    assert!(above > minimum, "the ladder has a rung above its minimum zoom");
    let mut rig = Rig::new(above / f64::from(ppp), MotionMode::Full, true);
    let at = rig.space().view.rect.center() + Vec2::new(-90.0, 60.0);
    rig.alt_click_at(at);
    rig.fixture.hold(Modifiers::ALT).frame_held(vec![]);
    rig.fixture.frame_held(vec![]);
    let midway = rig.space();
    assert!(midway.easing() && midway.view.zoom > midway.target().zoom, "the step to the minimum still eases: {midway:?}");
    rig.alt_click_at(at);
    rig.fixture.hold(Modifiers::ALT);
    let landed = rig.settle_ease();
    assert!((landed.view.zoom * f64::from(ppp) / minimum - 1.0).abs() < 1e-9, "the step still lands at the minimum {minimum}: {landed:?}");
}

#[trial]
fn a_no_op_alt_click_keeps_only_the_original_steps_alt_release_tracking() {
    for replace in [false, true] {
        let probe = Rig::new(1.0, MotionMode::Full, true);
        let ppp = f64::from(probe.fixture.ctx().pixels_per_point());
        let size = Size::new(4000.0, 4000.0);
        let scheme = probe.space().zoom_scheme();
        let minimum = scheme.min(size);
        let above = scheme.step(minimum, 1, size);
        let mut rig = Rig::new(above / ppp, MotionMode::Full, true);
        let at = rig.space().view.rect.center();
        rig.alt_click_at(at);
        rig.fixture.hold(Modifiers::ALT).frame_held(vec![]);
        rig.fixture.frame_held(vec![pointer::press(at)]);
        let original = rig.space().ease_token();
        assert!(original.is_some(), "the Alt step has an ease token");
        if replace {
            // Replace the tracked step after the press with a command ease to the same minimum.
            rig.queued.borrow_mut().extend([ViewRequest::Command(ViewCommands::ZoomIn), ViewRequest::Command(ViewCommands::ZoomOut)]);
            rig.fixture.frame_held(vec![]);
        }
        rig.fixture.frame_held(vec![pointer::release(at)]);
        rig.fixture.frame_held(vec![]);
        let before = rig.space();
        assert_eq!(before.ease_token() != original, replace, "only a command replaces the step's token");
        assert!(before.easing() && before.view.zoom > before.target().zoom, "the minimum ease still runs: {before:?}");
        rig.fixture.hold(Modifiers::NONE).frame(vec![]);
        rig.fixture.frame(vec![]);
        let after = rig.space();
        assert_eq!(after.easing(), replace, "Alt release ends only the original step: {after:?}");
        assert_eq!(after.target(), before.target(), "the no-op keeps the ease's target");
    }
}

#[trial]
fn with_the_minimum_toggle_an_alt_click_during_a_step_to_the_minimum_steps_back_up() {
    let probe = Rig::new(1.0, MotionMode::Full, true);
    let (ppp, size) = (probe.fixture.ctx().pixels_per_point(), Size::new(4000.0, 4000.0));
    let scheme = probe.space().zoom_scheme();
    let minimum = scheme.min(size);
    let above = scheme.step(minimum, 1, size);
    assert!(above > minimum, "the ladder has a rung above its minimum zoom");
    let mut rig = Rig::with(above / f64::from(ppp), MotionMode::Full, true, false, false, true);
    let at = rig.space().view.rect.center() + Vec2::new(-90.0, 60.0);
    rig.alt_click_at(at);
    rig.fixture.hold(Modifiers::ALT).frame_held(vec![]);
    rig.fixture.frame_held(vec![]);
    let midway = rig.space();
    assert!(midway.easing() && midway.view.zoom > midway.target().zoom, "the step to the minimum still eases: {midway:?}");
    rig.alt_click_at(at);
    rig.fixture.hold(Modifiers::ALT);
    let landed = rig.settle_ease();
    assert!((landed.view.zoom * f64::from(ppp) / above - 1.0).abs() < 1e-9, "the toggle steps back above the minimum, to {above}: {landed:?}");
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

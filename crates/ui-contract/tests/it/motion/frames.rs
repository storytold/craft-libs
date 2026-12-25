//! The frames an event loop draws for a component's animations and timers: an animation stops asking in the pass that
//! settles it, a hover popup's dwell wakes the UI once for the whole rest, and with motion off a hover draws no
//! animation frames.

use craft_behavior::{MotionMode, Sense};
use craft_ui::contract::{Animate as _, Common, Component, Cx, Overlays as _, PaintUi, Role, Show as _, Styled as _, Trigger, spec};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Response};
use std::cell::Cell;

/// The shortest gap between two frames: a 60 Hz display.
const FRAME: f64 = 1.0 / 60.0;

/// A button with a popup that opens when the pointer rests on it, reporting its hover value and the popup's state. It
/// fades a value in while the popup is open, as a hosted popup's layer fades in.
#[derive(Component)]
struct HoverCard<'a> {
    #[common]
    common: Common,
    hover: &'a Cell<f32>,
    open: &'a Cell<bool>,
}

impl Component for HoverCard<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HoverCardStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.popup("card").trigger(Trigger::Hover, cx);
        let open = cx.popup("card").is_open(cx);
        self.open.set(open);
        let _ = cx.anim_bool("card", open, spec::OPEN_FADE);
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.hover.set(cx.state().t.hover);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Runs the frames an event loop draws in the next `seconds` with no input: the next frame when the last one asked
/// for it, a frame at the wake it asked for, none when it asked for nothing. Returns the hover value each one painted.
fn follow(frames: &mut Frames, seconds: f64, show: &mut dyn FnMut(&mut egui::Ui), hover: &Cell<f32>) -> Vec<f32> {
    let mut left = seconds;
    let mut painted = Vec::new();
    while let Some(wait) = frames.repaint_delay() {
        let step = wait.as_secs_f64().max(FRAME);
        if step > left {
            break;
        }
        left -= step;
        frames.advance(step);
        frames.frame(Vec::new(), &mut *show);
        painted.push(hover.get());
    }
    painted
}

/// The hover fade draws frames while its value moves; the pass that brings it to its end value asks for no frame
/// after it, so no frame repeats the one before it.
#[trial]
fn an_animation_stops_asking_for_frames_in_the_pass_that_settles_it() {
    let (hover, open) = (Cell::new(0.0), Cell::new(false));
    let mut frames = Frames::new();
    frames.still_clock();
    let mut show = |ui: &mut egui::Ui| {
        HoverCard { common: Common::new(), hover: &hover, open: &open }.show(ui);
    };
    frames.idle(3, &mut show);
    let rest = hover.get();
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], &mut show);
    // Shorter than the popup's dwell: only the fade runs.
    let painted = follow(&mut frames, 0.3, &mut show, &hover);
    let end = *painted.last().expect("the hover fade draws frames");
    assert!(end > rest, "the hover rose from {rest}: {painted:?}");
    assert!(painted.iter().any(|value| *value > rest && *value < end), "it eased through values between: {painted:?}");
    assert!(painted.windows(2).all(|pair| pair[0] != pair[1]), "every frame drawn showed a new value: {painted:?}");
    assert!(!frames.next_frame_asked(), "the settled fade asks for no further frame");
}

/// A pointer resting on a hover popup's opener wakes the UI once, at the dwell's end, to open it; once the popup's
/// fade-in has settled under the still resting pointer, nothing asks for another frame.
#[trial]
fn a_resting_pointer_opens_a_hover_popup_with_one_wake_and_then_draws_nothing() {
    let (hover, open) = (Cell::new(0.0), Cell::new(false));
    let mut frames = Frames::new();
    frames.still_clock();
    let mut show = |ui: &mut egui::Ui| {
        HoverCard { common: Common::new(), hover: &hover, open: &open }.show(ui);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], &mut show);
    follow(&mut frames, 0.3, &mut show, &hover);
    assert!(!open.get(), "the popup waits for the dwell");
    assert!(
        frames.repaint_delay().is_some_and(|wait| wait.as_secs_f64() > FRAME),
        "the waiting dwell asks for one wake at its end, not for frames: {:?}",
        frames.repaint_delay()
    );
    // Long enough for the dwell and the fade-in, shorter than a second dwell after them.
    follow(&mut frames, 0.7, &mut show, &hover);
    assert!(open.get(), "the popup opened after the dwell");
    assert_eq!(frames.repaint_delay(), None, "with the popup open under the resting pointer nothing asks for a pass");
}

/// With motion off, the hover value is at its end in the frame that reads the hover, and no animation frame follows.
#[trial]
fn with_motion_off_a_hover_draws_no_animation_frames() {
    let (hover, open) = (Cell::new(0.0), Cell::new(false));
    let mut frames = Frames::new();
    frames.still_clock();
    frames.root(RootEnv::default().motion(MotionMode::Off));
    let mut show = |ui: &mut egui::Ui| {
        HoverCard { common: Common::new(), hover: &hover, open: &open }.show(ui);
    };
    frames.idle(3, &mut show);
    let rest = hover.get();
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], &mut show);
    frames.frame(Vec::new(), &mut show);
    let end = hover.get();
    assert!(end > rest, "the hover reads in the frame after the move");
    let painted = follow(&mut frames, 0.3, &mut show, &hover);
    assert!(painted.iter().all(|value| *value == end), "no frame eased the value: {painted:?}");
    assert!(!frames.next_frame_asked(), "nothing animates, so no frame is asked for");
}

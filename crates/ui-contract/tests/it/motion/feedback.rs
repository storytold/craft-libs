//! Opt-in control feedback changes paint timing while input and keyboard focus stay live.

use craft_behavior::{MotionMode, PartKey, Sense};
use craft_ui::contract::{Common, Component, Cx, PaintUi, PartsCx, Props as _, Role, Show as _, Styled as _};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::motion::{ControlMotion, Transition};
use craft_ui::style::{Flags, State, StateSet, Stateful, StyleCx};
use craft_ui::testing::focus::{is_focused, named_id};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Event, Pos2, Response};
use std::cell::Cell;

const OVER: Pos2 = Pos2::new(10.0, 10.0);
const AWAY: Pos2 = Pos2::new(100.0, 100.0);

// Separate the dwell windows and make exits much slower than entrances.
static PROFILE: ControlMotion =
    ControlMotion::new(Transition::new(200, [20, 0, 80, 100]), Transition::new(800, [42, 0, 58, 100])).with_delays(100, 350);

fn setup(mode: MotionMode) -> Frames {
    let mut frames = Frames::new();
    let mut root = RootEnv::default().motion(mode);
    root.control_motion = Some(&PROFILE);
    frames.root(root);
    frames.still_clock();
    frames
}

#[derive(Component)]
#[component(unregistered)]
struct Feedback<'a, const MENU: bool> {
    #[common]
    common: Common,
    seen: &'a Cell<StateSet>,
    flags: Flags,
}

impl<const MENU: bool> Component for Feedback<'_, MENU> {
    const ROLE: Role = if MENU { Role::MENU_ITEM } else { Role::BUTTON };
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FeedbackStyleKey<MENU>) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn flags(&self) -> Flags {
        self.flags
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.seen.set(*cx.state());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Give pointer changes a second pass without advancing the animation clock.
fn sample<const MENU: bool>(frames: &mut Frames, elapsed: f64, events: Vec<Event>) -> StateSet {
    let seen = Cell::new(StateSet::default());
    let mut show = |ui: &mut egui::Ui| {
        Feedback::<MENU> { common: Common::new(), flags: Flags::empty(), seen: &seen }.id(named_id("feedback")).show(ui);
    };
    frames.advance(elapsed);
    frames.frame(events, &mut show);
    frames.frame(Vec::new(), show);
    seen.get()
}

#[trial]
fn control_dwell_cancels_brief_hover_and_press() {
    let mut frames = setup(MotionMode::Full);
    let button = sample::<false>;
    let rest = button(&mut frames, 0.0, vec![]).t;
    assert_eq!(button(&mut frames, 0.0, vec![moved(OVER)]).state, State::Hover);
    assert_eq!(button(&mut frames, 0.05, vec![]).t.hover, rest.hover);
    assert!(frames.repaint_delay().is_some() && !frames.next_frame_asked(), "dwell schedules a wake without spinning");
    button(&mut frames, 0.0, vec![moved(AWAY)]);
    assert_eq!(button(&mut frames, 0.5, vec![]).t.hover, rest.hover, "no late flash after leaving");
    assert_eq!(frames.repaint_delay(), None, "a cancelled hover needs no more wakes");

    button(&mut frames, 0.0, vec![moved(OVER)]);
    button(&mut frames, 0.0, vec![press(OVER)]);
    let down = button(&mut frames, 0.2, vec![]);
    assert_eq!(down.state, State::Pressed);
    assert_eq!(down.t.press, rest.press, "a short click is live but has no pressed face");
    button(&mut frames, 0.0, vec![release(OVER)]);
    assert_eq!(button(&mut frames, 0.5, vec![]).t.press, rest.press);
    button(&mut frames, 0.0, vec![press(OVER)]);
    assert!(button(&mut frames, 0.45, vec![]).t.press > rest.press, "a long press does show feedback");
}

#[trial]
fn control_hover_reverses_from_the_painted_value_without_another_dwell() {
    let mut frames = setup(MotionMode::Full);
    let mut hover = |elapsed, events| sample::<false>(&mut frames, elapsed, events).t.hover;
    let rest = hover(0.0, vec![]);
    hover(0.0, vec![moved(OVER)]);
    let entering = hover(0.2, vec![]);
    assert_eq!(hover(0.0, vec![moved(AWAY)]), entering);
    let leaving = hover(0.25, vec![]);
    assert!(rest < leaving && leaving < entering, "exit outlasts the full entry duration");
    assert_eq!(hover(0.0, vec![moved(OVER)]), leaving);
    let returning = hover(0.05, vec![]);
    let end = hover(0.3, vec![]);
    assert!(leaving < returning && returning < end, "returning before the exit finishes skips dwell");
    assert!(entering < end);
    assert_eq!(frames.repaint_delay(), None, "settled feedback stops requesting frames");
}

#[trial]
fn control_focus_is_live_before_the_outline_finishes_fading_in() {
    let mut frames = setup(MotionMode::Full);
    let edge = Stateful::new(0.0_f32).when(Flags::FOCUSED, 1.0);
    let rest = sample::<false>(&mut frames, 0.0, vec![]).resolve(&edge);
    request(&frames.ctx, FocusTarget::Id(named_id("feedback")));
    let focused = sample::<false>(&mut frames, 0.0, vec![]);
    assert!(focused.flags.contains(Flags::FOCUSED));
    assert_eq!(focused.resolve(&edge), rest);
    let midway = sample::<false>(&mut frames, 0.1, vec![]).resolve(&edge);
    let end = sample::<false>(&mut frames, 0.3, vec![]).resolve(&edge);
    assert!(rest < midway && midway < end);
}

#[trial]
fn menu_rows_and_reduced_or_off_motion_skip_control_feedback_delays() {
    fn immediate<const MENU: bool>(mode: MotionMode) {
        let mut frames = setup(mode);
        let mut hover = |elapsed, events| sample::<MENU>(&mut frames, elapsed, events).t.hover;
        let rest = hover(0.0, vec![]);
        let lit = hover(0.0, vec![moved(OVER)]);
        assert!(lit > rest);
        assert_eq!(lit, hover(0.5, vec![]));
        assert_eq!(rest, hover(0.0, vec![moved(AWAY)]));
    }

    immediate::<true>(MotionMode::Full);
    immediate::<false>(MotionMode::Reduced);
    immediate::<false>(MotionMode::Off);
}

/// A segmented row paints button faces from the flags of its own parts.
#[derive(Component)]
#[component(unregistered)]
struct Choices<'a> {
    #[common]
    common: Common,
    declared_focus: bool,
    checked: usize,
    seen: &'a [Cell<StateSet>; 2],
}

const CHOICE: PartKey = PartKey::new("choice");

#[derive(Clone, Debug, PartialEq, craft_ui::style::ComponentStyle)]
struct ChoiceLook {
    #[style(metrics)]
    metrics: craft_behavior::Metrics,
    #[style(focus)]
    focus: craft_ui::style::FocusLook,
}

impl Component for Choices<'_> {
    const ROLE: Role = Role::RADIO_GROUP;
    type Style = ChoiceLook;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: ChoicesStyleKey) -> ChoiceLook {
        ChoiceLook { metrics: craft_behavior::Metrics::new().min_size(egui::vec2(80.0, 20.0)), focus: cx.focus_look() }
    }

    fn flags(&self) -> Flags {
        if self.declared_focus { Flags::FOCUSED } else { Flags::empty() }
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        let half = rect.width() * 0.5;
        for index in 0..2 {
            let left = rect.left() + (index as f32) * half;
            let cell = egui::Rect::from_x_y_ranges(left..=left + half, rect.y_range());
            let part = cx.part(CHOICE.at(index as u64), cell).sense(Sense::CLICK).focusable();
            if index == self.checked {
                part.flags(Flags::CHECKED);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        for (index, seen) in self.seen.iter().enumerate() {
            ui.face(CHOICE.at(index as u64), Feedback::<false> { common: Common::new(), flags: Flags::empty(), seen });
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn button_faces_keep_independent_paint_values_for_the_lifetime_of_the_group() {
    let mut frames = setup(MotionMode::Full);
    let seen: [Cell<StateSet>; 2] = Default::default();
    let picked = Cell::new(0);
    let mut show = |ui: &mut egui::Ui| {
        Choices { common: Common::new(), declared_focus: false, checked: picked.get(), seen: &seen }.show(ui);
    };
    frames.idle(2, &mut show);
    let on = seen[0].get().t.on;
    let off = seen[1].get().t.on;
    picked.set(1);
    frames.idle(1, &mut show);
    assert!(seen[1].get().flags.contains(Flags::CHECKED));
    frames.advance(0.1);
    frames.idle(1, &mut show);
    for face in &seen {
        let value = face.get().t.on;
        assert!(off < value && value < on, "the two faces fade in opposite directions");
    }

    // Once the group has been evicted, drawing it anew must not resume old feedback.
    frames.advance(1.0);
    frames.idle(6, |_| {});
    picked.set(0);
    frames.idle(1, show);
    assert_eq!(seen[0].get().t.on, on);
    assert_eq!(seen[1].get().t.on, off);
}

#[trial]
fn button_face_keeps_its_keyboard_look_while_focus_fades_out() {
    let mut frames = setup(MotionMode::Full);
    let seen: [Cell<StateSet>; 2] = Default::default();
    let id = named_id("focus choices");
    let mut show = |ui: &mut egui::Ui| {
        Choices { common: Common::new(), declared_focus: false, checked: 0, seen: &seen }.id(id).show(ui);
    };
    let edge = Stateful::new(0.0_f32).when(Flags::FOCUSED | Flags::FOCUS_VISIBLE, 1.0);
    let value = || seen[0].get().resolve(&edge);
    frames.idle(2, &mut show);
    let rest = value();
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    request(&frames.ctx, FocusTarget::Part(id, CHOICE.at(0)));
    frames.idle(2, &mut show);
    frames.advance(0.3);
    frames.idle(1, &mut show);
    let focused = value();
    assert!(focused > rest);
    request(&frames.ctx, FocusTarget::Part(id, CHOICE.at(1)));
    frames.idle(2, &mut show);
    assert!(!seen[0].get().flags.contains(Flags::FOCUSED));
    frames.advance(0.3);
    frames.idle(1, &mut show);
    assert!(rest < value() && value() < focused);
    frames.advance(0.6);
    frames.idle(1, show);
    assert_eq!(value(), rest);
}

#[trial]
fn restoring_a_profile_keeps_the_selection_painted_without_it() {
    let mut frames = setup(MotionMode::Full);
    let seen: [Cell<StateSet>; 2] = Default::default();
    let picked = Cell::new(0);
    let mut show = |ui: &mut egui::Ui| {
        Choices { common: Common::new(), declared_focus: false, checked: picked.get(), seen: &seen }.show(ui);
    };
    let values = || seen.each_ref().map(|face| face.get().t.on);
    frames.idle(2, &mut show);
    let initial = values();
    frames.root(RootEnv::default());
    picked.set(1);
    frames.idle(1, &mut show);
    let immediate = values();
    assert_ne!(initial, immediate);
    let mut root = RootEnv::default();
    root.control_motion = Some(&PROFILE);
    frames.root(root);
    frames.idle(1, show);
    assert_eq!(values(), immediate);
}

#[trial]
fn declared_focus_keeps_its_style_without_taking_keyboard_focus() {
    let mut frames = Frames::new();
    let seen = Cell::new(StateSet::default());
    frames.idle(2, |ui| {
        Feedback::<false> { common: Common::new(), seen: &seen, flags: Flags::FOCUSED }.id(named_id("feedback")).show(ui);
    });
    let edge = Stateful::new(0.0_f32).when(Flags::FOCUSED, 1.0);
    assert!(seen.get().resolve(&edge) > StateSet::default().resolve(&edge));
    assert!(!seen.get().flags.contains(Flags::FOCUS_VISIBLE));
    assert!(!is_focused(&frames.ctx, named_id("feedback")));
}

#[trial]
fn declared_focus_keeps_the_fading_ring_on_the_previous_part() {
    let mut frames = setup(MotionMode::Full);
    let seen = Default::default();
    let other = Cell::new(StateSet::default());
    let id = named_id("choices");
    let next = named_id("next");
    let mut show = |ui: &mut egui::Ui| {
        Choices { common: Common::new(), declared_focus: true, checked: 0, seen: &seen }.id(id).show(ui);
        Feedback::<false> { common: Common::new(), seen: &other, flags: Flags::empty() }.id(next).show(ui);
    };
    let ring = |shapes: Vec<egui::Shape>| {
        shapes.into_iter().find_map(|shape| match shape {
            egui::Shape::Rect(r) if r.stroke.width >= 2.0 => Some(r.rect),
            _ => None,
        })
    };
    frames.idle(2, &mut show);
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    request(&frames.ctx, FocusTarget::Part(id, CHOICE.at(1)));
    frames.idle(2, &mut show);
    frames.advance(0.3);
    let focused = ring(frames.frame_shapes(&mut show)).expect("keyboard ring on the second choice");
    request(&frames.ctx, FocusTarget::Id(next));
    frames.idle(2, &mut show);
    assert!(is_focused(&frames.ctx, next));
    frames.advance(0.3);
    assert_eq!(ring(frames.frame_shapes(&mut show)), Some(focused));
    frames.advance(0.6);
    assert_eq!(ring(frames.frame_shapes(show)), None);
}

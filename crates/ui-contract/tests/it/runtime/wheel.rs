//! The wheel service: the begin hook splits the pass's wheel input among last pass's takers.

use craft_behavior::nav::WheelCarry;
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{GESTURE_GAP, Sense, SidewaysWheel, Wheel, WheelNotch, WheelPhase, WheelRoom, WheelSource, WheelTaker, WheelUnit};
use craft_host::target::Os;
use craft_keymap::Mods;
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Edit as _, EditResponse, Input, Mount, Overlay, Pointer as _, Props as _, Role,
    Show as _, ShowContainer as _, Sizing, reset_scroll,
};
use craft_ui::runtime::env::{RootEnv, WheelSpeed};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{Stop, register_stop, widget};
use craft_ui::testing::pointer;
use craft_ui::testing::sensing::{ProbeRoot, show};
use craft_ui::testing::wheel::{register, take, take_share};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Response, TouchPhase, Ui, Vec2, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Skeleton: `frames_state::slider_takes_the_wheel_after_a_press_until_the_pointer_leaves`, second half: a press
/// arms a value control for the wheel until the pointer leaves it.
#[trial]
fn a_press_arms_a_gated_taker_until_the_pointer_leaves() {
    let panel = ProbeRoot::id("armed_panel");
    let slider = ProbeRoot::id("armed_slider");
    let panel_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let slider_rect = Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0));
    let probe = ProbeRoot::new("armed_slider", slider_rect, Sense::CLICK | Sense::DRAG);
    let read = std::cell::Cell::new((None, None));
    let mut show_frame = |ui: &mut egui::Ui| {
        show(ui, std::slice::from_ref(&probe));
        register(ui.ctx(), WheelTaker::new(panel, panel_rect).vertical(true));
        register(ui.ctx(), WheelTaker::new(slider, slider_rect).vertical(true).gated(true));
        read.set((take(ui.ctx(), panel), take(ui.ctx(), slider)));
    };
    let scroll = Some(Vec2::new(0.0, -30.0));
    let on_slider = Pos2::new(70.0, 60.0);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(on_slider)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (scroll, None), "before a press the panel takes the wheel");
    frames.frame(vec![pointer::press(on_slider)], &mut show_frame);
    frames.frame(vec![pointer::release(on_slider)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (None, scroll), "after a press the slider takes it");
    frames.frame(vec![pointer::moved(Pos2::new(300.0, 300.0))], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (scroll, None), "once the pointer leaves, the panel takes it again");
}

/// A component holding the primary press takes the whole wheel wherever the pointer is, and a wheel that arrives in
/// the same pass before the release is still the press's. A wheel that arrives in the pass after the release goes by
/// position: to the panel under the pointer.
#[trial]
fn a_wheel_after_the_release_in_the_same_pass_goes_by_position() {
    let canvas = ProbeRoot::id("released_canvas");
    let panel = Id::unique("released_panel");
    let canvas_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 200.0));
    let panel_rect = Rect::from_min_size(Pos2::new(200.0, 0.0), Vec2::new(200.0, 200.0));
    let (on_canvas, on_panel) = (canvas_rect.center(), panel_rect.center());
    let taken = |passes: Vec<Vec<Event>>| {
        let probe = ProbeRoot::new("released_canvas", canvas_rect, Sense::CLICK | Sense::DRAG);
        let read = Cell::new((None, None));
        let mut show_frame = |ui: &mut Ui| {
            show(ui, std::slice::from_ref(&probe));
            register(ui.ctx(), WheelTaker::new(canvas, canvas_rect).vertical(true));
            register(ui.ctx(), WheelTaker::new(panel, panel_rect).vertical(true));
            read.set((take(ui.ctx(), canvas), take(ui.ctx(), panel)));
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        frames.frame(vec![pointer::moved(on_canvas)], &mut show_frame);
        frames.frame(vec![pointer::press(on_canvas)], &mut show_frame);
        for events in passes {
            frames.frame(events, &mut show_frame);
        }
        read.get()
    };
    let scroll = Some(Vec2::new(0.0, -30.0));
    let held = taken(vec![vec![pointer::moved(on_panel), pointer::wheel(-30.0)]]);
    assert_eq!(held, (scroll, None), "CONTROL: the held press takes the wheel over the panel");
    let before = taken(vec![vec![pointer::moved(on_panel), pointer::wheel(-30.0), pointer::release(on_panel)]]);
    assert_eq!(before, (scroll, None), "a wheel before the release in the pass is the press's");
    let after = taken(vec![vec![pointer::moved(on_panel), pointer::release(on_panel), pointer::wheel(-30.0)]]);
    assert_eq!(after, (None, scroll), "a wheel after the release in the pass goes to the panel under the pointer");
}

/// A held press keeps the wheel wherever the pointer goes, until its release: a turn that comes after the release in
/// the same pass goes by position, as one in a later pass does.
#[trial]
fn a_held_press_keeps_the_wheel_only_until_its_release_in_the_pass() {
    let held = ProbeRoot::id("held_press");
    let region = Id::unique("held_press_region");
    let held_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
    let region_rect = Rect::from_min_size(Pos2::new(250.0, 0.0), Vec2::new(150.0, 400.0));
    let probe = ProbeRoot::new("held_press", held_rect, Sense::CLICK | Sense::DRAG);
    let read = Cell::new((None, None));
    let mut show_frame = |ui: &mut Ui| {
        show(ui, std::slice::from_ref(&probe));
        register(ui.ctx(), WheelTaker::new(held, held_rect).vertical(true));
        register(ui.ctx(), WheelTaker::new(region, region_rect).vertical(true).scrolls(true));
        read.set((take(ui.ctx(), held), take(ui.ctx(), region)));
    };
    let (on_held, beside) = (held_rect.center(), region_rect.center());
    let scroll = Some(Vec2::new(0.0, -30.0));
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let mut turn = |last: Vec<Event>| {
        frames.advance(GESTURE_GAP);
        frames.frame(vec![pointer::moved(on_held)], &mut show_frame);
        frames.frame(vec![pointer::press(on_held)], &mut show_frame);
        frames.frame(vec![pointer::moved(beside)], &mut show_frame);
        frames.frame(last, &mut show_frame);
        read.get()
    };
    let before = turn(vec![pointer::wheel(-30.0), pointer::release(beside)]);
    assert_eq!(before, (scroll, None), "a turn before the release is the held press's, away from it");
    let after = turn(vec![pointer::release(beside), pointer::wheel(-30.0)]);
    assert_eq!(after, (None, scroll), "a turn after the release goes to what the pointer is over");
}

/// The shares a taker read, in order.
type Shares = Rc<RefCell<Vec<Wheel>>>;

/// A component that can hold a press, with a panel beside it, and the wheel shares each of the two takes.
struct HeldPress {
    fixture: Fixture,
    held: Shares,
    panel: Shares,
    /// Whether the component claims each share it reads.
    claims: Rc<Cell<bool>>,
    /// Whether the component marks the gesture of each share it reads as gone on under a modal.
    marks: Rc<Cell<bool>>,
    /// Whether the component resets its scroll in the next pass, before it reads its share.
    resets: Rc<Cell<bool>>,
    /// Whether the panel is a value control too.
    value_panel: Rc<Cell<bool>>,
}

impl HeldPress {
    /// A point on the component that holds the press.
    const ON: Pos2 = Pos2::new(100.0, 100.0);
    /// A point on the panel beside it.
    const BESIDE: Pos2 = Pos2::new(300.0, 100.0);

    /// The two takers, the pressed one a `value` control or not.
    fn new(value: bool) -> Self {
        let size = Vec2::splat(200.0);
        let (held_rect, panel_rect) = (Rect::from_center_size(Self::ON, size), Rect::from_center_size(Self::BESIDE, size));
        let (held_id, panel_id) = (ProbeRoot::id("split_turn_held"), Id::unique("split_turn_panel"));
        let probe = ProbeRoot::new("split_turn_held", held_rect, Sense::CLICK | Sense::DRAG);
        let (held, panel) = (Shares::default(), Shares::default());
        let (seen_held, seen_panel) = (Rc::clone(&held), Rc::clone(&panel));
        let (claims, marks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (claiming, marking) = (Rc::clone(&claims), Rc::clone(&marks));
        let resets = Rc::new(Cell::new(false));
        let resetting = Rc::clone(&resets);
        let value_panel = Rc::new(Cell::new(false));
        let panel_steps = Rc::clone(&value_panel);
        let mut fixture = Fixture::new(move |ui| {
            show(ui, std::slice::from_ref(&probe));
            register(ui.ctx(), WheelTaker::new(held_id, held_rect).vertical(true).zoom(true).value(value));
            register(ui.ctx(), WheelTaker::new(panel_id, panel_rect).vertical(true).zoom(true).value(panel_steps.get()));
            if resetting.take() {
                let token = || craft_ui::runtime::wheel::claim_token(ui.ctx(), held_id);
                assert!(token().is_some(), "CONTROL: the component has a share to claim");
                reset_scroll(ui.ctx(), held_id);
                assert_eq!(token(), None, "a reset share cannot be claimed");
            }
            let share = take_share(ui.ctx(), held_id);
            if share.is_some() && claiming.get() {
                let token = craft_ui::runtime::wheel::claim_token(ui.ctx(), held_id).expect("the component's share can be claimed");
                assert!(craft_ui::runtime::wheel::claim(ui.ctx(), held_id, token, Vec2::ZERO), "the component claims its share");
            }
            if share.is_some() && marking.get() {
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), held_id);
            }
            seen_held.borrow_mut().extend(share);
            seen_panel.borrow_mut().extend(take_share(ui.ctx(), panel_id));
        });
        fixture.os(Os::Windows);
        fixture.settle();
        HeldPress { fixture, held, panel, claims, marks, resets, value_panel }
    }

    /// Presses the component in a gesture of its own and drags the pointer to `at`.
    fn press_and_move(&mut self, at: Pos2) {
        self.fixture.advance(1.0);
        for event in [pointer::moved(Self::ON), pointer::press(Self::ON), pointer::moved(at)] {
            self.turn(vec![event]);
        }
    }

    /// One frame of `events`: the shares the component and the panel took in it.
    fn turn(&mut self, events: Vec<Event>) -> (Vec<Wheel>, Vec<Wheel>) {
        self.fixture.frame(events);
        (self.held.take(), self.panel.take())
    }
}

/// The vertical scroll of each share.
fn scrolls(shares: &[Wheel]) -> Vec<f32> {
    shares.iter().map(|share| share.scroll.y).collect()
}

/// A slow frame can merge wheel ticks from both sides of a release into one pass: the press takes those before it, and
/// what the pointer is over those after it. Where both are the same component, it takes one share of all of them.
#[trial]
fn ticks_on_both_sides_of_a_release_in_one_pass_go_to_the_press_and_to_the_pointer() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::BESIDE);
    let (held, panel) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-30.0], vec![-10.0]), "each side of the release goes its own way");
    assert_eq!(panel[0].gathered.y, -10.0, "the panel's gesture begins after the release: {panel:?}");

    press.press_and_move(HeldPress::ON);
    let (held, panel) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::ON), pointer::wheel(-10.0)]);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-40.0], vec![]), "over the pressed component the pass is one share");
    assert_eq!(held[0].gathered.y, -40.0, "one gesture gathers both sides: {held:?}");
}

/// A wheel notch and a touchpad's points on the two sides of a release make one share, in which a value control counts
/// the notches of both, at any wheel speed.
#[trial]
fn a_value_control_counts_the_notches_of_lines_and_points_around_a_release() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::ON);
    let (one, _) = press.turn(vec![pointer::wheel_lines(-1.0)]);
    let notch = one[0].scroll.y;
    assert!(notch < 0.0, "CONTROL: one notch scrolls: {one:?}");
    // The notches a value control steps by: their number in the direction of the scroll.
    let counted = |share: Wheel| {
        let share = WheelCarry::default().carry(share, Vec2::splat(-notch));
        if share.scroll.y == 0.0 { 0.0 } else { share.lines.y.abs() * share.scroll.y.signum() }
    };
    for speed in [1.0, 3.0] {
        press.fixture.root(RootEnv::default().wheel_speed(WheelSpeed::new(speed, 1.0)));
        for (before, after) in [(pointer::wheel_lines(-1.0), pointer::wheel(notch)), (pointer::wheel(notch), pointer::wheel_lines(-1.0))] {
            press.press_and_move(HeldPress::ON);
            let (held, _) = press.turn(vec![before, pointer::release(HeldPress::ON), after]);
            assert_eq!(held.len(), 1, "one share of both sides at speed {speed}: {held:?}");
            assert_eq!(counted(held[0]), -2.0, "both notches count at speed {speed}: {held:?}");
        }
        // One notch down by lines and some up by points: the speed, which scales only the lines, changes no count.
        for (up, count) in [(1.0, 0.0), (2.0, 1.0)] {
            press.press_and_move(HeldPress::ON);
            let (held, _) = press.turn(vec![pointer::wheel_lines(-1.0), pointer::release(HeldPress::ON), pointer::wheel(-notch * up)]);
            assert_eq!(counted(held[0]), count, "{up} notches up and one down at speed {speed}: {held:?}");
        }
    }
}

/// Pinch steps, rotation and the wheel under the zoom modifier divide at the release as the scroll does.
#[trial]
fn zoom_and_rotation_on_both_sides_of_a_release_divide_there() {
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let ctrl_lines = |dy: f32| wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, dy), TouchPhase::Move, ctrl);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let mut press = HeldPress::new(false);
    let mut both = |before: Event, after: Event| {
        press.press_and_move(HeldPress::BESIDE);
        let (held, panel) = press.turn(vec![before, pointer::release(HeldPress::BESIDE), after]);
        assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
        (held[0], panel[0])
    };
    let (held, panel) = both(Event::Zoom(1.5), Event::Zoom(2.0));
    assert!(near(held.zoom, 1.5) && near(panel.zoom, 2.0), "native pinch steps: {held:?} and {panel:?}");
    // The last of each pair cancels over the pass.
    for after in [-0.5, -0.25] {
        let (held, panel) = both(Event::Rotate(0.25), Event::Rotate(after));
        assert!(near(held.rotation, 0.25) && near(panel.rotation, after), "rotation steps: {held:?} and {panel:?}");
    }
    for after in [-2.0, -1.0] {
        let (held, panel) = both(ctrl_lines(1.0), ctrl_lines(after));
        assert!(near(held.zoom_lines.y, 1.0) && near(panel.zoom_lines.y, after), "Ctrl+wheel notches: {held:?} and {panel:?}");
        assert!(held.zoom > 1.0 && panel.zoom < 1.0, "Ctrl+wheel notches zoom each side its own way: {held:?} and {panel:?}");
    }
    // Windows touchpad drivers send a pinch as fractional Ctrl+wheel lines, which the input layer folds into pinch steps.
    let (held, panel) = both(ctrl_lines(0.25), ctrl_lines(-0.5));
    assert!(near(held.zoom_lines.y, 0.25) && near(panel.zoom_lines.y, -0.5), "folded pinch steps: {held:?} and {panel:?}");
    assert!(held.zoom > 1.0 && panel.zoom < 1.0, "folded pinch steps zoom each side its own way: {held:?} and {panel:?}");
}

/// A turn that began on a held press leaves it at the release: the next tick goes to what the pointer is over, well
/// within the gap that ends a gesture. Over the pressed component the turn goes on.
#[trial]
fn a_wheel_turn_leaves_the_released_press_without_waiting_for_the_gap() {
    let mut press = HeldPress::new(false);
    for same_pass in [false, true] {
        press.press_and_move(HeldPress::BESIDE);
        let (held, _) = press.turn(vec![pointer::wheel(-30.0)]);
        assert_eq!(scrolls(&held), [-30.0], "CONTROL: the held press takes the wheel over the panel");
        let release = pointer::release(HeldPress::BESIDE);
        let after = if same_pass {
            press.turn(vec![release, pointer::wheel(-10.0)])
        } else {
            press.turn(vec![release]);
            press.turn(vec![pointer::wheel(-10.0)])
        };
        assert_eq!((scrolls(&after.0), scrolls(&after.1)), (vec![], vec![-10.0]), "same pass {same_pass}: the panel under the pointer scrolls");
    }

    press.press_and_move(HeldPress::ON);
    press.turn(vec![pointer::wheel(-30.0)]);
    press.turn(vec![pointer::release(HeldPress::ON)]);
    let (held, _) = press.turn(vec![pointer::wheel(-10.0)]);
    assert!(held.len() == 1 && held[0].gathered.y == -40.0, "over the pressed component the same gesture goes on: {held:?}");
}

/// The fingers lifting after the release end the swipe of the component that held the press, whose glide starts from
/// that end.
#[trial]
fn the_end_of_a_swipe_after_the_release_still_reaches_the_press_owner() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::BESIDE);
    press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    press.turn(vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    press.turn(vec![pointer::release(HeldPress::BESIDE)]);
    let (held, panel) = press.turn(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)]);
    assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "the swipe's owner hears its end");
    assert!(panel.is_empty(), "the panel takes no part of the swipe: {panel:?}");
}

/// A value control reads no motion in an `End` share. When one pass both steps it and hands the wheel on, the step
/// comes in that pass and the end in the next.
#[trial]
fn a_value_control_hears_the_end_of_its_turn_after_its_last_step() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::BESIDE);
    let (held, panel) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-30.0], vec![-10.0]), "each side of the release goes its own way");
    assert_ne!(held[0].phase, WheelPhase::End, "the control's step is no end: {held:?}");
    let (held, panel) = press.turn(Vec::new());
    assert_eq!(held.iter().map(|share| (share.scroll.y, share.phase)).collect::<Vec<_>>(), [(0.0, WheelPhase::End)], "then the turn ends");
    assert!(panel.is_empty(), "the end is the control's alone: {panel:?}");
}

/// A key tapped after the release counts as held for the gesture that begins there, and not for the press's, whether
/// the press's gesture began in the pass or before it. One tapped before the release counts for the press's alone.
#[trial]
fn a_modifier_counts_for_the_side_of_the_release_it_was_held_on() {
    let modifiers = |held: Modifiers| Event::ModifiersChanged(held);
    let mut press = HeldPress::new(false);
    for began_before in [false, true] {
        for tapped_after in [false, true] {
            press.press_and_move(HeldPress::BESIDE);
            if began_before {
                press.turn(vec![pointer::wheel(-5.0)]);
            }
            let tap = [modifiers(Modifiers::SHIFT), modifiers(Modifiers::NONE)];
            let (before, after) = if tapped_after { (vec![], tap.to_vec()) } else { (tap.to_vec(), vec![]) };
            let mut events = vec![pointer::wheel(-30.0)];
            events.extend(before);
            events.extend([pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
            events.extend(after);
            let (held, panel) = press.turn(events);
            assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
            assert_eq!(
                (held[0].held.shift, panel[0].held.shift),
                (!tapped_after, tapped_after),
                "the gesture began before the pass {began_before}, Shift was tapped after the release {tapped_after}"
            );
        }
    }
}

/// A touchpad driver's pinch step: a fractional Ctrl+wheel line, which the input layer folds into a pinch.
fn driver_pinch(dy: f32) -> Event {
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, dy), TouchPhase::Move, ctrl)
}

/// A folded Ctrl+wheel step keeps its lines and modifiers on its own side of a release, also after a native pinch step
/// that the press before held back into the same frame.
#[trial]
fn a_folded_pinch_after_a_release_keeps_its_lines_behind_a_held_back_native_one() {
    let mut press = HeldPress::new(false);
    press.fixture.advance(1.0);
    press.turn(vec![pointer::moved(HeldPress::ON)]);
    // One press per pass: what follows it in its frame waits for the next one.
    let (held, _) = press.turn(vec![pointer::press(HeldPress::ON), Event::Zoom(1.5)]);
    assert!(held.is_empty(), "CONTROL: the native step waits: {held:?}");
    let (held, panel) = press.turn(vec![pointer::moved(HeldPress::BESIDE), pointer::release(HeldPress::BESIDE), driver_pinch(0.5)]);
    assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
    assert_eq!((held[0].zoom, held[0].zoom_lines.y, held[0].held.cmd), (1.5, 0.0, false), "the press takes the native step: {held:?}");
    assert_eq!((panel[0].zoom_lines.y, panel[0].mods.cmd, panel[0].held.cmd), (0.5, true, true), "the panel takes the folded one: {panel:?}");
}

/// A folded Ctrl+wheel step that waits behind a press keeps its lines and modifiers in the frame that delivers it, and
/// counts once: not in the press's own frame, and not for a step folded beside it.
#[trial]
fn a_folded_pinch_held_back_behind_a_press_reads_as_the_wheel_turn_it_was() {
    let mut press = HeldPress::new(false);
    let mut pressed_with = |before: Vec<Event>| {
        press.fixture.advance(1.0);
        press.turn(vec![pointer::moved(HeldPress::ON)]);
        let (first, _) = press.turn([before, vec![pointer::press(HeldPress::ON), driver_pinch(0.5)]].concat());
        let after = vec![pointer::moved(HeldPress::BESIDE), pointer::release(HeldPress::BESIDE), driver_pinch(0.25)];
        let (held, panel) = press.turn(after);
        assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
        (first, held[0], panel[0])
    };
    for before in [vec![], vec![driver_pinch(0.125)]] {
        let lines: Vec<f32> = before.iter().map(|_| 0.125).collect();
        let (first, held, panel) = pressed_with(before);
        assert_eq!(first.iter().map(|share| share.zoom_lines.y).collect::<Vec<_>>(), lines, "the step after the press waits: {first:?}");
        assert!(held.zoom > 1.0, "CONTROL: the press takes the step that waited: {held:?}");
        assert_eq!((held.zoom_lines.y, held.mods.cmd, held.held.cmd), (0.5, true, true), "it is still a wheel turn: {held:?}");
        assert_eq!((panel.zoom_lines.y, panel.mods.cmd), (0.25, true), "the panel takes the step after the release alone: {panel:?}");
    }
}

/// A pinch or a rotation reads the modifiers held as it came: one pressed after it in the same pass does not count for
/// it, and one let go after it still does. Both count as held during the gesture.
#[trial]
fn a_pinch_reads_no_modifier_that_changes_after_it_in_the_pass() {
    let changed = |held: Modifiers| Event::ModifiersChanged(held);
    for step in [Event::Zoom(1.5), Event::Rotate(0.25)] {
        let mut press = HeldPress::new(false);
        press.turn(vec![pointer::moved(HeldPress::ON)]);
        for (before, after) in [(Modifiers::NONE, Modifiers::SHIFT), (Modifiers::SHIFT, Modifiers::NONE)] {
            press.fixture.advance(1.0);
            press.turn(vec![changed(before)]);
            let (held, _) = press.turn(vec![step.clone(), changed(after)]);
            assert_eq!(held.len(), 1, "CONTROL: {step:?} reaches the component: {held:?}");
            assert_eq!(held[0].mods.shift, before.shift, "{step:?} reads the modifiers before it: {held:?}");
            assert!(held[0].held.shift, "Shift was down during the gesture: {held:?}");
        }
    }
}

/// A pinch or a rotation after a release reads the modifiers held as it came too: one pressed after it in the same pass
/// counts as held during the gesture, not for the step.
#[trial]
fn a_pinch_after_a_release_reads_no_modifier_pressed_after_it() {
    for step in [Event::Zoom(1.5), Event::Rotate(0.25)] {
        let mut press = HeldPress::new(false);
        press.press_and_move(HeldPress::BESIDE);
        let (held, panel) = press.turn(vec![pointer::release(HeldPress::BESIDE), step.clone(), Event::ModifiersChanged(Modifiers::SHIFT)]);
        assert_eq!((held.len(), panel.len()), (0, 1), "the panel takes {step:?} alone: {held:?} and {panel:?}");
        assert_eq!((panel[0].mods.shift, panel[0].held.shift), (false, true), "{step:?} came before Shift went down: {panel:?}");
    }
}

/// An Alt key pressed after the release is not held for a folded Ctrl+wheel step before it.
#[trial]
fn a_folded_pinch_before_a_release_reads_no_alt_pressed_after_it() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::BESIDE);
    let alt = Event::Key { key: Key::AltLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let (held, panel) = press.turn(vec![driver_pinch(0.5), pointer::release(HeldPress::BESIDE), alt, driver_pinch(0.5)]);
    assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
    assert_eq!((held[0].mods.alt, panel[0].mods.alt), (false, true), "Alt is down after the release: {held:?} and {panel:?}");
}

/// The end a value control hears when the pointer leaves it in a running gesture carries what the gesture gathered, and
/// the view that goes on gathers only its own motion.
#[trial]
fn the_end_of_a_gesture_the_pointer_left_carries_its_total() {
    let mut turns = HeldPress::new(true);
    let (step, _) = turns.turn(vec![pointer::moved(HeldPress::ON), pointer::wheel(-30.0)]);
    let (next, _) = turns.turn(vec![pointer::wheel(-10.0)]);
    assert_eq!((step[0].gathered.y, next[0].gathered.y), (-30.0, -40.0), "CONTROL: the control gathers its gesture: {next:?}");
    let (end, panel) = turns.turn(vec![pointer::moved(HeldPress::BESIDE), pointer::wheel(-5.0)]);
    assert_eq!((end[0].phase, end[0].scroll.y, end[0].gathered.y), (WheelPhase::End, 0.0, -40.0), "{end:?}");
    assert_eq!((panel[0].scroll.y, panel[0].gathered.y), (-5.0, -5.0), "the view beside gathers its own motion: {panel:?}");
}

/// A wheel that leaves a released value control begins a gesture of its own: it gathers only its own motion and holds
/// only its own modifiers, and the control's end holds none pressed after the release.
#[trial]
fn the_wheel_after_a_value_controls_release_begins_its_own_gesture() {
    let modifiers = |held: Modifiers| Event::ModifiersChanged(held);
    for one_pass in [false, true] {
        let mut press = HeldPress::new(true);
        press.press_and_move(HeldPress::BESIDE);
        let first = vec![pointer::wheel(-30.0), modifiers(Modifiers::SHIFT), modifiers(Modifiers::NONE)];
        let after = [pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0), modifiers(Modifiers::ALT), modifiers(Modifiers::NONE)];
        press.marks.set(true);
        let mut panel = Vec::new();
        let mut held = Vec::new();
        let frames = if one_pass { vec![[first, after.to_vec()].concat()] } else { vec![first, after.to_vec()] };
        for events in frames.into_iter().chain([Vec::new()]) {
            let (on, beside) = press.turn(events);
            held.extend(on);
            panel.extend(beside);
        }
        press.marks.set(false);
        assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-30.0, 0.0], vec![-10.0]), "one pass {one_pass}: a step, its end, and the panel's share");
        assert_eq!((held[1].phase, held[1].held.shift, held[1].held.alt), (WheelPhase::End, true, false), "one pass {one_pass}: {held:?}");
        assert_eq!(held[1].gathered.y, -30.0, "one pass {one_pass}: the end carries the control's total: {held:?}");
        assert_eq!((panel[0].gathered.y, panel[0].held.shift, panel[0].held.alt), (-10.0, false, true), "one pass {one_pass}: {panel:?}");
        let (_, panel) = press.turn(vec![pointer::wheel(-1.0)]);
        assert_eq!((panel[0].gathered.y, panel[0].modal), (-11.0, false), "one pass {one_pass}: the control's mark stays with it: {panel:?}");
    }
}

/// A value control that takes a step before its release and the device's end after it reads the step first: an end
/// steps nothing.
#[trial]
fn a_value_control_steps_before_the_devices_end_that_follows_its_release() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::ON);
    let end = swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad);
    let (held, _) = press.turn(vec![swipe(-30.0, TouchPhase::Move, MouseWheelSource::Trackpad), pointer::release(HeldPress::ON), end.clone()]);
    assert_eq!(scrolls(&held), [-30.0], "the step comes first");
    assert_ne!(held[0].phase, WheelPhase::End, "the step is no end: {held:?}");
    let (held, _) = press.turn(Vec::new());
    assert_eq!(held.iter().map(|share| (share.scroll.y, share.phase)).collect::<Vec<_>>(), [(0.0, WheelPhase::End)], "then the device's end");
    press.press_and_move(HeldPress::ON);
    press.turn(vec![swipe(-30.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    let (held, _) = press.turn(vec![pointer::release(HeldPress::ON), end]);
    assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "an end with no step before it comes at once");
}

/// The wheel after a value control's release goes to another value control under the pointer, as a new gesture does.
#[trial]
fn the_wheel_after_a_value_controls_release_reaches_another_value_control() {
    for one_pass in [false, true] {
        let mut press = HeldPress::new(true);
        press.value_panel.set(true);
        press.press_and_move(HeldPress::BESIDE);
        let first = vec![pointer::wheel(-30.0)];
        let after = vec![pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)];
        let frames = if one_pass { vec![[first, after].concat()] } else { vec![first, after] };
        let mut panel = Vec::new();
        let mut held = Vec::new();
        for events in frames.into_iter().chain([Vec::new()]) {
            let (on, beside) = press.turn(events);
            held.extend(on);
            panel.extend(beside);
        }
        assert_eq!(scrolls(&panel), [-10.0], "one pass {one_pass}: the control under the pointer steps");
        assert_eq!(scrolls(&held), [-30.0, 0.0], "one pass {one_pass}: the released one hears its end: {held:?}");
        assert_eq!(held[1].phase, WheelPhase::End, "one pass {one_pass}: {held:?}");
    }
}

/// The motion of a device's end still steps a value control: the end itself comes in the next pass, with the claim made
/// of the motion before it.
#[trial]
fn a_value_control_reads_the_motion_of_a_devices_end_before_the_end() {
    for before in [true, false] {
        let mut press = HeldPress::new(true);
        press.press_and_move(HeldPress::ON);
        press.claims.set(true);
        let mut events = vec![pointer::release(HeldPress::ON), swipe(-5.0, TouchPhase::End, MouseWheelSource::Unknown)];
        if before {
            events.insert(0, swipe(-30.0, TouchPhase::Move, MouseWheelSource::Unknown));
        }
        let (held, _) = press.turn(events);
        press.claims.set(false);
        let motion = if before { -35.0 } else { -5.0 };
        assert_eq!(scrolls(&held), [motion], "a step before the release {before}: all of the motion");
        assert_ne!(held[0].phase, WheelPhase::End, "a step before the release {before}: a step is no end: {held:?}");
        let (held, _) = press.turn(Vec::new());
        assert_eq!((scrolls(&held), held[0].phase), (vec![0.0], WheelPhase::End), "a step before the release {before}: then the end");
        assert!(held[0].claimed && held[0].claimed_gathered.y == motion, "the end carries the claim: {held:?}");
    }
}

/// The end a value control hears in the pass after its last step carries the claim of that step.
#[trial]
fn the_end_after_a_handed_on_wheel_carries_the_claim_of_the_last_step() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::BESIDE);
    press.claims.set(true);
    press.turn(vec![pointer::wheel(-5.0)]);
    let (held, _) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
    press.claims.set(false);
    assert_eq!(scrolls(&held), [-30.0], "CONTROL: the step comes first");
    let (held, panel) = press.turn(vec![pointer::wheel(-1.0)]);
    assert_eq!((held[0].phase, held[0].claimed_gathered.y), (WheelPhase::End, -35.0), "the end carries both claims: {held:?}");
    assert!(!panel[0].claimed, "the panel's gesture carries none: {panel:?}");
}

/// The end of the swipe reaches the component that held the press also when another wheel turn follows it in the pass.
#[trial]
fn the_end_of_a_swipe_after_the_release_is_kept_before_another_turn() {
    for same_pass in [true, false] {
        let mut press = HeldPress::new(false);
        press.press_and_move(HeldPress::BESIDE);
        press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
        let mut events = vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad), pointer::wheel(-7.0)];
        let release = pointer::release(HeldPress::BESIDE);
        if same_pass {
            events.insert(0, release);
        } else {
            press.turn(vec![release]);
        }
        let (held, panel) = press.turn(events);
        assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "release in the pass {same_pass}: the swipe ends");
        assert_eq!(scrolls(&panel), [-7.0], "release in the pass {same_pass}: the next turn is the panel's");
    }
}

/// The turn that follows a swipe's end in one pass reads nothing of that end: a mouse wheel steps a value control that
/// takes no trackpad motion, and a pinch goes on instead of ending.
#[trial]
fn a_turn_after_the_end_of_a_swipe_in_one_pass_reads_nothing_of_it() {
    let end = || swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad);
    let after = |value_panel: bool, next: Event| {
        let mut press = HeldPress::new(false);
        press.value_panel.set(value_panel);
        press.press_and_move(HeldPress::BESIDE);
        press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
        let (held, panel) = press.turn(vec![pointer::release(HeldPress::BESIDE), end(), next]);
        assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "CONTROL: the swipe ends: {held:?}");
        panel
    };
    let panel = after(true, swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel));
    assert_eq!(scrolls(&panel), [-7.0], "the mouse wheel steps the control");
    let panel = after(false, Event::Zoom(1.5));
    assert_eq!(panel.iter().map(|share| share.zoom).collect::<Vec<_>>(), [1.5], "the pinch reaches the panel");
    assert_ne!(panel[0].phase, WheelPhase::End, "the pinch does not end with the swipe: {panel:?}");
}

/// A swipe that moves and ends is a turn apart from the mouse wheel that follows it in the pass: a value control that
/// takes no trackpad motion steps by the mouse wheel alone, with a release in the pass and without one.
#[trial]
fn a_mouse_wheel_after_a_whole_swipe_in_one_pass_is_a_turn_of_its_own() {
    for released in [true, false] {
        let mut press = HeldPress::new(false);
        press.value_panel.set(true);
        press.press_and_move(HeldPress::BESIDE);
        let mut events = vec![
            swipe(-10.0, TouchPhase::Move, MouseWheelSource::Trackpad),
            swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad),
            swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel),
        ];
        let release = pointer::release(HeldPress::BESIDE);
        if released {
            events.insert(0, release);
        } else {
            press.turn(vec![release]);
        }
        let (held, panel) = press.turn(events);
        assert_eq!((scrolls(&held), scrolls(&panel)), (vec![], vec![-7.0]), "release in the pass {released}");
    }
}

/// The end of a swipe closes the gesture of a held press too, before its release and without one: the mouse wheel after
/// it in the pass begins another, which is no swipe.
#[trial]
fn a_mouse_wheel_after_the_end_of_a_swipe_begins_another_gesture_of_the_held_press() {
    for released in [true, false] {
        for value in [true, false] {
            let mut press = HeldPress::new(value);
            press.press_and_move(HeldPress::BESIDE);
            let (held, _) = press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Unknown)]);
            assert_eq!(scrolls(&held), [-10.0], "CONTROL: the held press takes the swipe over the panel");
            let mut events = vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad), swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel)];
            if released {
                events.push(pointer::release(HeldPress::BESIDE));
            }
            let (held, panel) = press.turn(events);
            let read: Vec<_> = held.iter().map(|share| (share.scroll.y, share.gathered.y, share.phase, share.source)).collect();
            assert_eq!(read, [(-7.0, -7.0, WheelPhase::Start, WheelSource::Wheel)], "release in the pass {released}, value {value}");
            assert!(panel.is_empty(), "release in the pass {released}, value {value}: the press keeps it: {panel:?}");
        }
    }
}

/// The end of a swipe reads the modifiers held as it came, when another turn follows it too: an Alt key its own event
/// misses, as on Windows, and no Shift pressed after it.
#[trial]
fn the_end_of_a_swipe_before_another_turn_reads_the_modifiers_held_at_it() {
    let alt = Event::Key { key: Key::AltLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    for released in [true, false] {
        let mut press = HeldPress::new(false);
        press.press_and_move(HeldPress::BESIDE);
        press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
        let mut events = vec![
            alt.clone(),
            swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad),
            Event::ModifiersChanged(Modifiers::SHIFT),
            swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel),
        ];
        let release = pointer::release(HeldPress::BESIDE);
        if released {
            events.insert(0, release);
        } else {
            press.turn(vec![release]);
        }
        let (held, panel) = press.turn(events);
        assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "CONTROL: the swipe ends: {held:?}");
        assert!(held[0].mods.alt, "release in the pass {released}: Alt was down at the end: {held:?}");
        assert!(!held[0].held.shift, "release in the pass {released}: Shift came after the end: {held:?}");
        assert!(panel[0].held.shift, "release in the pass {released}: Shift was held for the mouse wheel: {panel:?}");
    }
}

/// A key pressed after the last end of the pass was not held during the swipe, though no other turn follows. A momentum
/// run that goes on with the swipe in the next pass counts it.
#[trial]
fn a_key_tapped_after_the_end_of_a_swipe_counts_for_its_momentum_run_alone() {
    for released in [true, false] {
        let mut press = HeldPress::new(false);
        press.press_and_move(HeldPress::ON);
        press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
        let tap = [Event::ModifiersChanged(Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)];
        let mut events = vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)];
        events.extend(tap);
        if released {
            events.push(pointer::release(HeldPress::ON));
        }
        let (held, _) = press.turn(events);
        assert_eq!(held.iter().map(|share| share.phase).collect::<Vec<_>>(), [WheelPhase::End], "CONTROL: the swipe ends: {held:?}");
        assert!(!held[0].held.shift, "release in the pass {released}: Shift came after the end: {held:?}");
        let (held, _) = press.turn(vec![swipe(-5.0, TouchPhase::Move, MouseWheelSource::Momentum)]);
        assert_eq!((scrolls(&held), held[0].gathered.y), (vec![-5.0], -15.0), "CONTROL: the run goes on with the swipe: {held:?}");
        assert!(held[0].held.shift, "release in the pass {released}: the run counts the key: {held:?}");
    }
}

/// A touchpad pinch sent as Ctrl+wheel ends its turn as its wheel events say, though it arrives as pinch steps.
#[trial]
fn the_end_of_a_ctrl_wheel_pinch_closes_its_turn() {
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::ON);
    let (held, _) = press.turn(vec![
        wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 0.25), TouchPhase::End, ctrl),
        swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel),
    ]);
    assert!(held.len() == 1 && held[0].zoom > 1.0 && held[0].scroll.y == -7.0, "CONTROL: one share of both: {held:?}");
    assert_eq!(held[0].phase, WheelPhase::Start, "the scroll begins a gesture after the pinch: {held:?}");
}

/// A third turn of a value control in a pass counts its notches too, beside the lines and points of the first two.
#[trial]
fn a_value_control_counts_the_notches_of_three_turns_in_a_pass() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::ON);
    let (one, _) = press.turn(vec![pointer::wheel_lines(-1.0)]);
    let notch = one[0].scroll.y;
    let lines = |count: f32, phase| wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, count), phase, Modifiers::NONE);
    let points = |count: f32, phase| wheel_event(MouseWheelUnit::Point, Vec2::new(0.0, -notch * count), phase, Modifiers::NONE);
    let (end, go) = (TouchPhase::End, TouchPhase::Move);
    for speed in [1.0, 3.0] {
        press.fixture.root(RootEnv::default().wheel_speed(WheelSpeed::new(speed, 1.0)));
        for (name, first, second, third, count) in [
            ("a line and points", lines(-1.0, go), points(-1.0, end), points(-1.0, go), -3.0),
            ("a line back after points", lines(1.0, go), points(1.0, end), lines(-1.0, go), 1.0),
            ("a line back after a line", points(1.0, go), lines(1.0, end), lines(-1.0, go), 1.0),
            ("as many lines back", points(1.0, go), lines(1.0, end), lines(-2.0, go), 0.0),
        ] {
            press.press_and_move(HeldPress::ON);
            let (held, _) = press.turn(vec![first, pointer::release(HeldPress::ON), second, third]);
            assert_eq!(held.len(), 1, "{name}, one share at speed {speed}: {held:?}");
            let counted = WheelCarry::default().carry(held[0], Vec2::splat(-notch));
            assert_eq!(counted.lines.y.abs() * counted.scroll.y.signum(), count, "{name}, the notches at speed {speed}: {held:?}");
        }
    }
}

/// Half a notch that a value control gathered before this pass and half in it make a step, also when another component
/// takes the wheel later in the pass, after the release of the press that held it.
#[trial]
fn a_value_control_completes_a_notch_in_a_pass_whose_next_turn_is_anothers() {
    let panel = Id::unique("part_notch_panel");
    let seen = RefCell::new(Vec::new());
    let at = Cell::new((Pos2::ZERO, Pos2::ZERO));
    let panel_took = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        let control = Stepper { common: Common::new(), took: &seen }.id_salt("part_notch_control").show(ui);
        let panel_rect = control.rect.translate(Vec2::new(0.0, control.rect.height() + 10.0));
        at.set((control.rect.center(), panel_rect.center()));
        register(ui.ctx(), WheelTaker::new(control.id, control.rect).vertical(true).value(true).notch(WheelNotch::Points(NOTCH)));
        register(ui.ctx(), WheelTaker::new(panel, panel_rect).vertical(true));
        panel_took.set(take(ui.ctx(), panel));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let (on, beside) = at.get();
    for event in [pointer::moved(on), pointer::press(on), pointer::moved(beside), pointer::wheel(-NOTCH / 2.0)] {
        frames.frame(vec![event], &mut show_frame);
    }
    seen.borrow_mut().clear();
    frames.frame(vec![pointer::wheel(-NOTCH / 2.0), pointer::release(beside), pointer::wheel(-10.0)], &mut show_frame);
    assert_eq!(panel_took.get(), Some(Vec2::new(0.0, -10.0)), "CONTROL: the panel takes the wheel after the release");
    assert_eq!(seen.borrow().iter().map(|share: &Wheel| share.lines.y).collect::<Vec<_>>(), [-1.0], "two halves make a notch: {seen:?}");
}

/// A point on the lone [`Stepper`] of a window.
const ON_STEPPER: Pos2 = Pos2::new(100.0, 60.0);

/// The notches a held value control steps by over `frames`, after half a notch down in an earlier one, and whether the
/// last share it takes ends its turn. A share's vertical notches count before its horizontal ones, and a notch under
/// Shift is ten.
fn steps_after_half_a_notch(frames: &[&[Event]]) -> (f32, bool) {
    let steps = steps_in_order_after_half_a_notch(frames);
    (steps.iter().map(|(step, _)| step).sum(), steps.last().is_some_and(|(_, phase)| *phase == WheelPhase::End))
}

/// The notches and the phase of each share that `steps_after_half_a_notch` counts, from the half notch on.
fn steps_in_order_after_half_a_notch(frames: &[&[Event]]) -> Vec<(f32, WheelPhase)> {
    let steps = |share: &Wheel| {
        let axis = usize::from(share.scroll.y != 0.0);
        match share.phase {
            WheelPhase::End | WheelPhase::Cancel => 0.0,
            _ if share.scroll[axis] == 0.0 => 0.0,
            _ => share.lines[axis].abs() * share.scroll[axis].signum() * if share.mods.shift { 10.0 } else { 1.0 },
        }
    };
    shares_after_half_a_notch(frames).iter().map(|share| (steps(share), share.phase)).collect()
}

/// The shares that `steps_after_half_a_notch` counts, from the half notch on.
fn shares_after_half_a_notch(frames: &[&[Event]]) -> Vec<Wheel> {
    let seen = RefCell::new(Vec::new());
    let mut show_frame = |ui: &mut Ui| {
        let control = Stepper { common: Common::new(), took: &seen }.id_salt("ending_turn_control").show(ui);
        assert!(control.rect.contains(ON_STEPPER), "CONTROL: the pointer is on the control: {:?}", control.rect);
        let taker = WheelTaker::new(control.id, control.rect).horizontal(true).vertical(true).value(true);
        register(ui.ctx(), taker.notch(WheelNotch::Points(NOTCH)));
    };
    let mut runner = Frames::new();
    runner.idle(2, &mut show_frame);
    let part = swipe(-NOTCH / 2.0, TouchPhase::Move, MouseWheelSource::Unknown);
    for event in [pointer::moved(ON_STEPPER), pointer::press(ON_STEPPER), part] {
        runner.frame(vec![event], &mut show_frame);
    }
    for events in frames {
        runner.frame(events.to_vec(), &mut show_frame);
    }
    // An end that a step of its pass holds back comes in the next one, and the steps of two turns come in a pass each.
    for _ in 0..3 {
        runner.frame(Vec::new(), &mut show_frame);
    }
    seen.take()
}

/// A value control counts each turn's notches on its own, whether the end of one and the start of the next come in one
/// pass or in passes of their own: the turn that ends completes the part notch it left before, and the next turn starts
/// from no part.
#[trial]
fn a_turn_that_ends_in_a_pass_with_the_next_one_completes_its_own_part_notch() {
    let (go, end) = (TouchPhase::Move, TouchPhase::End);
    let turn = |notches: f32, phase| swipe(notches * NOTCH, phase, MouseWheelSource::Unknown);
    let momentum = |notches: f32| swipe(notches * NOTCH, go, MouseWheelSource::Momentum);
    let shifted = |notches: f32| wheel_event(MouseWheelUnit::Point, Vec2::new(0.0, notches * NOTCH), go, Modifiers::SHIFT);
    for (name, passes, count) in [
        ("an end with motion", vec![vec![turn(-0.5, end), turn(-0.25, go)]], -1.0),
        ("a part under Shift after the end", vec![vec![turn(-0.5, end), shifted(-0.25)]], -1.0),
        ("a notch under Shift after parts", vec![vec![turn(-0.25, end), shifted(-1.0)]], -10.0),
        ("motion before the end", vec![vec![turn(-0.5, go), turn(0.0, end), turn(-0.25, go)]], -1.0),
        ("a turn back after the end", vec![vec![turn(-0.5, end), turn(0.25, go)]], -1.0),
        ("a whole notch back after the end", vec![vec![turn(-0.5, end), turn(1.0, go)]], 0.0),
        ("parts of two turns", vec![vec![turn(-0.25, end), turn(-0.75, go)]], 0.0),
        ("the next turn's part in a later pass", vec![vec![turn(-0.5, end), turn(-0.25, go)], vec![turn(-0.75, go)]], -2.0),
        ("momentum after the end", vec![vec![turn(-0.5, end), momentum(-0.75)], vec![momentum(-0.25)]], -2.0),
        ("three turns", vec![vec![turn(-0.5, end), turn(-1.25, end), turn(-0.75, go)], vec![turn(-0.25, go)]], -3.0),
        // The motion of the two turns cancels in their share, and the end after the release still waits for the step.
        ("a turn back that ends too", vec![vec![turn(-0.5, end), turn(0.5, go), pointer::release(ON_STEPPER), turn(0.0, end)]], -1.0),
    ] {
        let apart: Vec<&[Event]> = passes.iter().flat_map(|events| events.chunks(1)).collect();
        let (steps, ends) = steps_after_half_a_notch(&apart);
        assert_eq!(steps, count, "CONTROL: {name}, each event in a pass of its own");
        let together: Vec<&[Event]> = passes.iter().map(Vec::as_slice).collect();
        assert_eq!(steps_after_half_a_notch(&together), (count, ends), "{name}, in one pass");
    }
}

/// A share has one set of modifiers and steps a value control along one axis. The notches of turns that differ in either
/// still all count when one pass has the end of one and the start of the next: the later ones step the control in the
/// passes after, ahead of what those passes bring, and the end comes last.
#[trial]
fn turns_of_one_pass_step_under_their_own_modifiers_and_on_their_own_axes() {
    let (go, end) = (TouchPhase::Move, TouchPhase::End);
    let turn = |x: f32, y: f32, phase, mods| wheel_event(MouseWheelUnit::Point, Vec2::new(x, y) * NOTCH, phase, mods);
    let down = |notches: f32, phase| turn(0.0, -notches, phase, Modifiers::NONE);
    let shifted = |notches: f32, phase| turn(0.0, -notches, phase, Modifiers::SHIFT);
    let left = |notches: f32, phase| turn(-notches, 0.0, phase, Modifiers::NONE);
    for (name, passes, count) in [
        ("a notch under Shift after a plain one", vec![vec![down(0.5, end), shifted(1.0, go)]], -11.0),
        ("a plain notch after one under Shift", vec![vec![shifted(0.5, end), down(1.0, go)]], -11.0),
        ("a notch under Shift that ends too", vec![vec![down(0.5, end), shifted(1.0, end)]], -11.0),
        ("a notch down after one to the left", vec![vec![left(1.0, end), down(1.0, go)]], -2.0),
        ("a notch to the left after one down", vec![vec![down(0.5, end), left(1.0, end)]], -2.0),
        ("three turns", vec![vec![down(0.5, end), shifted(1.0, end), left(1.0, go)]], -12.0),
        ("a plain notch in the next pass", vec![vec![down(0.5, end), shifted(1.0, go)], vec![down(1.0, go)]], -12.0),
        ("parts over two passes", vec![vec![down(0.5, end), shifted(1.5, go)], vec![shifted(0.5, go)]], -21.0),
        ("another turn in the next pass", vec![vec![down(0.5, end), shifted(1.0, end)], vec![down(1.0, end)]], -12.0),
    ] {
        let apart: Vec<&[Event]> = passes.iter().flat_map(|events| events.chunks(1)).collect();
        let (steps, ends) = steps_after_half_a_notch(&apart);
        assert_eq!(steps, count, "CONTROL: {name}, each event in a pass of its own");
        let together: Vec<&[Event]> = passes.iter().map(Vec::as_slice).collect();
        assert_eq!(steps_after_half_a_notch(&together), (count, ends), "{name}, in one pass");
    }
}

/// When the notches of the turns of a pass come in a share each, a share's scroll is that of its own notches: the first
/// one leaves out what the shares after it bring.
#[trial]
fn the_shares_of_two_turns_in_a_pass_scroll_by_their_own_notches() {
    let turn = |x: f32, y: f32, phase, mods| wheel_event(MouseWheelUnit::Point, Vec2::new(x, y) * NOTCH, phase, mods);
    let (go, end) = (TouchPhase::Move, TouchPhase::End);
    let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let down = Vec2::new(0.0, -1.0);
    for (name, pass, expected) in [
        ("under Shift", vec![turn(0.0, -0.5, end, plain), turn(0.0, -1.0, go, shift)], vec![down, down]),
        ("back", vec![turn(0.0, -0.5, end, plain), turn(0.0, 1.0, go, plain)], vec![down, -down]),
        ("to the left", vec![turn(0.0, -0.5, end, plain), turn(-1.0, 0.0, go, plain)], vec![down, Vec2::new(-1.0, 0.0)]),
        ("three turns", vec![turn(0.0, -0.5, end, plain), turn(0.0, -1.0, end, shift), turn(0.0, -1.0, go, plain)], vec![down, down, down]),
    ] {
        let shares = shares_after_half_a_notch(&[pass.as_slice()]);
        let steps: Vec<_> = shares.iter().filter(|share| share.lines != Vec2::ZERO).map(|share| (share.lines, share.scroll)).collect();
        let expected: Vec<_> = expected.into_iter().map(|notches| (notches, notches * NOTCH)).collect();
        assert_eq!(steps, expected, "{name}");
    }
}

/// When the notches of two turns come in a share each, the last notch of the first turn steps the control in the gesture
/// it ends, so it stays in that gesture's undo step, and the next turn's notch begins one of its own. Notches that go the
/// same way under the same modifiers are one share, which begins the later gesture. A notch back does not cancel the one
/// before it, which can be at a limit. A turn that begins with only part of a notch starts with its first whole one.
#[trial]
fn the_notches_of_two_turns_in_a_pass_step_in_order() {
    let (go, end) = (TouchPhase::Move, TouchPhase::End);
    let down = |notches: f32, phase, mods| wheel_event(MouseWheelUnit::Point, Vec2::new(0.0, -notches * NOTCH), phase, mods);
    let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let last = (-1.0, WheelPhase::Move);
    for (name, passes, expected) in [
        ("a notch under Shift", vec![vec![down(0.5, end, plain), down(1.0, go, shift)]], vec![last, (-10.0, WheelPhase::Start)]),
        ("a notch back", vec![vec![down(0.5, end, plain), down(-1.0, go, plain)]], vec![last, (1.0, WheelPhase::Start)]),
        (
            "a notch the same way and one under Shift",
            vec![vec![down(0.5, end, plain), down(1.0, end, plain), down(1.0, go, shift)]],
            vec![(-2.0, WheelPhase::Start), (-10.0, WheelPhase::Start)],
        ),
        (
            "a notch back in the next pass",
            vec![vec![down(0.5, end, plain), down(1.0, go, shift)], vec![down(-1.0, go, shift)]],
            vec![last, (-10.0, WheelPhase::Start), (10.0, WheelPhase::Move)],
        ),
        (
            "part of a notch",
            vec![vec![down(0.5, end, plain), down(0.25, go, plain)], vec![down(0.75, go, plain)], vec![down(1.0, go, plain)]],
            vec![last, (-1.0, WheelPhase::Start), (-1.0, WheelPhase::Move)],
        ),
        (
            "part of a notch, and a third turn that begins as it is whole",
            vec![vec![down(0.5, end, plain), down(0.25, go, plain)], vec![down(0.75, end, plain), down(-1.0, go, plain)]],
            vec![last, (-1.0, WheelPhase::Start), (1.0, WheelPhase::Start)],
        ),
        (
            "a notch under Shift and part of a notch",
            vec![vec![down(0.5, end, plain), down(1.0, end, shift), down(0.25, go, plain)], vec![down(0.75, go, plain)]],
            vec![last, (-10.0, WheelPhase::Start), (-1.0, WheelPhase::Start)],
        ),
    ] {
        let passes: Vec<&[Event]> = passes.iter().map(Vec::as_slice).collect();
        let steps: Vec<_> = steps_in_order_after_half_a_notch(&passes).into_iter().filter(|(step, _)| *step != 0.0).collect();
        assert_eq!(steps, expected, "{name}");
    }
}

/// Two swipes of one view in a pass are one share of it, which gathers the motion of both and is claimed whole, also
/// when the mouse wheel stepped a value control between them.
#[trial]
fn two_swipes_around_a_step_of_another_control_in_one_pass_are_one_share() {
    let (view, control) = (Id::unique("two_swipes_view"), Id::unique("two_swipes_control"));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shares = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        register(ui.ctx(), WheelTaker::new(view, rect).vertical(true));
        register(ui.ctx(), WheelTaker::new(control, rect).vertical(true).value(true));
        let share = take_share(ui.ctx(), view);
        if share.is_some() {
            let token = craft_ui::runtime::wheel::claim_token(ui.ctx(), view).expect("the view's share can be claimed");
            assert!(craft_ui::runtime::wheel::claim(ui.ctx(), view, token, Vec2::ZERO), "the view claims its share");
        }
        shares.borrow_mut().push((share, take_share(ui.ctx(), control)));
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))]);
    let turn = |fixture: &mut Fixture, events: Vec<Event>| -> (Vec<Wheel>, Vec<Wheel>) {
        seen.borrow_mut().clear();
        fixture.frame(events);
        (seen.borrow().iter().filter_map(|share| share.0).collect(), seen.borrow().iter().filter_map(|share| share.1).collect())
    };
    let (swiped, stepped) = turn(
        &mut fixture,
        vec![
            swipe(-10.0, TouchPhase::Move, MouseWheelSource::Trackpad),
            swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad),
            swipe(-7.0, TouchPhase::Move, MouseWheelSource::Wheel),
            swipe(0.0, TouchPhase::End, MouseWheelSource::Wheel),
            swipe(-3.0, TouchPhase::Move, MouseWheelSource::Trackpad),
        ],
    );
    assert_eq!((scrolls(&swiped), scrolls(&stepped)), (vec![-13.0], vec![-7.0]), "CONTROL: each takes its own motion");
    assert_eq!(swiped[0].gathered.y, -13.0, "the view gathers both swipes: {swiped:?}");
    let (swiped, _) = turn(&mut fixture, vec![swipe(-1.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    assert_eq!((scrolls(&swiped), swiped[0].claimed_gathered.y), (vec![-1.0], -13.0), "the claim counts both swipes: {swiped:?}");
}

/// The end that waits for the next pass gathered as much as the step before it, at any wheel speed.
#[trial]
fn the_end_after_a_step_of_lines_and_points_gathered_what_the_step_did() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::ON);
    let (one, _) = press.turn(vec![pointer::wheel_lines(-1.0)]);
    let notch = one[0].scroll.y;
    press.fixture.root(RootEnv::default().wheel_speed(WheelSpeed::new(3.0, 1.0)));
    press.press_and_move(HeldPress::ON);
    let end = swipe(notch, TouchPhase::End, MouseWheelSource::Unknown);
    let (step, _) = press.turn(vec![pointer::wheel_lines(-1.0), pointer::release(HeldPress::ON), end]);
    assert_eq!(step[0].gathered.y, notch * 2.0, "CONTROL: the step is two notches: {step:?}");
    let (end, _) = press.turn(Vec::new());
    assert_eq!((end[0].phase, end[0].gathered.y), (WheelPhase::End, notch * 2.0), "the end: {end:?}");
}

/// Two value controls that each read the motion of a device's end in one pass both hear their end in the next.
#[trial]
fn device_ends_with_motion_on_both_sides_of_a_release_reach_both_value_controls() {
    let mut press = HeldPress::new(true);
    press.value_panel.set(true);
    press.press_and_move(HeldPress::BESIDE);
    let end = |dy: f32| swipe(dy, TouchPhase::End, MouseWheelSource::Unknown);
    let (held, panel) = press.turn(vec![end(-30.0), pointer::release(HeldPress::BESIDE), end(-5.0)]);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-30.0], vec![-5.0]), "CONTROL: each control steps");
    let (held, panel) = press.turn(Vec::new());
    for (name, shares) in [("released", held), ("under the pointer", panel)] {
        assert_eq!(shares.iter().map(|share| (share.scroll.y, share.phase)).collect::<Vec<_>>(), [(0.0, WheelPhase::End)], "the control {name}");
    }
}

/// A pinch with nothing after the release reads the modifiers held at the release, and a key tapped after it still
/// counts for the gesture that goes on.
#[trial]
fn a_lone_pinch_before_the_release_reads_no_modifier_pressed_after_it() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::ON);
    let shift = [Event::ModifiersChanged(Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)];
    let (held, _) = press.turn(vec![Event::Zoom(1.5), pointer::release(HeldPress::ON), shift[0].clone()]);
    assert_eq!((held[0].mods.shift, held[0].held.shift), (false, false), "Shift came after the pinch: {held:?}");
    let (held, _) = press.turn(vec![shift[1].clone(), Event::Zoom(1.5)]);
    assert!(held[0].held.shift, "Shift was held during the gesture that goes on: {held:?}");
}

/// Lines beside points gather, and are claimed, as the motion the value control reads, at any wheel speed.
#[trial]
fn a_value_control_gathers_and_claims_the_notches_it_reads_around_a_release() {
    let mut press = HeldPress::new(true);
    press.press_and_move(HeldPress::ON);
    let (one, _) = press.turn(vec![pointer::wheel_lines(-1.0)]);
    let notch = one[0].scroll.y;
    press.fixture.root(RootEnv::default().wheel_speed(WheelSpeed::new(3.0, 1.0)));
    press.press_and_move(HeldPress::ON);
    press.claims.set(true);
    let (held, _) = press.turn(vec![pointer::wheel_lines(-1.0), pointer::release(HeldPress::ON), pointer::wheel(notch)]);
    press.claims.set(false);
    assert_eq!((held[0].scroll.y, held[0].gathered.y), (notch * 2.0, notch * 2.0), "it gathers what it reads: {held:?}");
    let (held, _) = press.turn(vec![pointer::wheel(notch)]);
    assert_eq!((held[0].gathered.y, held[0].claimed_gathered.y), (notch * 3.0, notch * 2.0), "and claims as much: {held:?}");
}

/// Two pinch factors whose product is no number zoom by nothing, as they do in a pass without a release.
#[trial]
fn pinch_steps_around_a_release_that_overflow_zoom_by_nothing() {
    let mut press = HeldPress::new(false);
    for factor in [1e30, 1e-30] {
        press.press_and_move(HeldPress::ON);
        let (held, _) = press.turn(vec![Event::Zoom(factor), pointer::release(HeldPress::ON), Event::Zoom(factor)]);
        assert_eq!((held[0].zoom, held[0].pinch_zoom), (1.0, false), "factor {factor}: {held:?}");
    }
}

/// A pinch or a rotation carries no modifiers of its own: before the release it reads those held at the release, and
/// after it those held as the pass ends.
#[trial]
fn a_pinch_before_the_release_reads_no_modifier_pressed_after_it() {
    for step in [Event::Zoom(1.5), Event::Rotate(0.25)] {
        let mut press = HeldPress::new(false);
        press.press_and_move(HeldPress::BESIDE);
        let after = vec![Event::ModifiersChanged(Modifiers::SHIFT), step.clone()];
        let (held, panel) = press.turn([vec![step, pointer::release(HeldPress::BESIDE)], after].concat());
        assert_eq!((held.len(), panel.len()), (1, 1), "one share on each side: {held:?} and {panel:?}");
        assert_eq!((held[0].mods.shift, held[0].held.shift), (false, false), "Shift came after the press's part: {held:?}");
        assert_eq!((panel[0].mods.shift, panel[0].held.shift), (true, true), "Shift is down for the panel's part: {panel:?}");
    }
}

/// A modifier the app latches for the user counts for a pinch on both sides of a release.
#[trial]
fn a_latched_modifier_counts_for_a_pinch_before_the_release() {
    let held = ProbeRoot::id("latched_pinch_held");
    let panel = Id::unique("latched_pinch_panel");
    let size = Vec2::splat(200.0);
    let (held_rect, panel_rect) = (Rect::from_center_size(HeldPress::ON, size), Rect::from_center_size(HeldPress::BESIDE, size));
    let probe = ProbeRoot::new("latched_pinch_held", held_rect, Sense::CLICK | Sense::DRAG);
    let read = Cell::new((None, None));
    let mut show_frame = |ui: &mut egui::Ui| {
        show(ui, std::slice::from_ref(&probe));
        register(ui.ctx(), WheelTaker::new(held, held_rect).zoom(true));
        register(ui.ctx(), WheelTaker::new(panel, panel_rect).zoom(true));
        let shift = |id| take_share(ui.ctx(), id).map(|share| share.mods.shift);
        read.set((shift(held), shift(panel)));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.latched(Mods::SHIFT);
    for event in [pointer::moved(HeldPress::ON), pointer::press(HeldPress::ON), pointer::moved(HeldPress::BESIDE)] {
        frames.frame(vec![event], &mut show_frame);
    }
    frames.frame(vec![Event::Zoom(1.5), pointer::release(HeldPress::BESIDE), Event::Zoom(1.5)], &mut show_frame);
    assert_eq!(read.get(), (Some(true), Some(true)), "each side of the release holds the latched Shift");
}

/// A swipe the device ended before the release does not pass its modal mark to the gesture that begins after it.
#[trial]
fn a_modal_mark_of_an_ended_swipe_stays_out_of_the_gesture_after_the_release() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::BESIDE);
    press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    press.marks.set(true);
    let (held, panel) =
        press.turn(vec![swipe(-5.0, TouchPhase::End, MouseWheelSource::Trackpad), pointer::release(HeldPress::BESIDE), pointer::wheel(-7.0)]);
    press.marks.set(false);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-5.0], vec![-7.0]), "each side of the release goes its own way");
    let (_, panel) = press.turn(vec![pointer::wheel(-1.0)]);
    assert_eq!((panel[0].gathered.y, panel[0].modal), (-8.0, false), "the mark stays with the swipe: {panel:?}");
}

/// The component that held the press can claim its part of a pass that also handed the wheel on, and a claim or a modal
/// mark of that part stays out of the gesture that began after the release.
#[trial]
fn the_press_owner_claims_and_marks_only_its_share_of_a_pass_that_hands_the_wheel_on() {
    let mut press = HeldPress::new(false);
    press.claims.set(true);
    press.marks.set(true);
    press.press_and_move(HeldPress::BESIDE);
    let (held, panel) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
    assert_eq!((scrolls(&held), scrolls(&panel)), (vec![-30.0], vec![-10.0]));
    let (_, panel) = press.turn(vec![pointer::wheel(-10.0)]);
    assert!(panel.len() == 1 && !panel[0].claimed, "the claim does not reach the panel's gesture: {panel:?}");
    assert!(!panel[0].modal, "nor does the modal mark: {panel:?}");
}

/// A swipe that ends before the release and the momentum run after it reach the pressed component as one share, and a
/// claim of it counts the motion of both.
#[trial]
fn a_claim_counts_a_swipe_and_its_momentum_on_both_sides_of_a_release() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::ON);
    press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    press.claims.set(true);
    let (held, _) = press.turn(vec![
        swipe(-5.0, TouchPhase::End, MouseWheelSource::Trackpad),
        pointer::release(HeldPress::ON),
        swipe(-7.0, TouchPhase::Move, MouseWheelSource::Momentum),
    ]);
    press.claims.set(false);
    assert_eq!(scrolls(&held), [-12.0], "one share of both sides");
    let (held, _) = press.turn(vec![swipe(-1.0, TouchPhase::Move, MouseWheelSource::Momentum)]);
    assert!(held.len() == 1 && held[0].claimed && held[0].claimed_gathered.y == -12.0, "the run carries the whole claim: {held:?}");
    assert_eq!(held[0].gathered.y, -23.0, "the run goes on with the swipe: {held:?}");
}

/// A wheel turned after the release is a gesture of its own where a swipe ended before it, also on the same component:
/// the component reads one share of both, which the new gesture gathers and a claim counts whole.
#[trial]
fn a_claim_counts_the_whole_share_of_a_pass_that_begins_a_new_gesture() {
    let mut press = HeldPress::new(false);
    press.press_and_move(HeldPress::ON);
    press.turn(vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    press.claims.set(true);
    let (held, _) = press.turn(vec![swipe(-5.0, TouchPhase::End, MouseWheelSource::Trackpad), pointer::release(HeldPress::ON), pointer::wheel(-7.0)]);
    press.claims.set(false);
    assert_eq!((scrolls(&held), held[0].gathered.y), (vec![-12.0], -12.0), "one share, and a new gesture without the swipe's first step: {held:?}");
    let (held, _) = press.turn(vec![pointer::wheel(-1.0)]);
    assert!(held.len() == 1 && held[0].claimed, "the new gesture is claimed: {held:?}");
    assert_eq!((held[0].gathered.y, held[0].claimed_gathered.y), (-13.0, -12.0), "the claim is the share that was read: {held:?}");
}

/// Resetting the pressed component's scroll drops its part of a pass that also handed the wheel on: the share, its
/// claim and the end a value control would hear in the next pass.
#[trial]
fn a_scroll_reset_drops_the_press_owners_part_of_a_split_pass() {
    for value in [false, true] {
        let mut press = HeldPress::new(value);
        press.press_and_move(HeldPress::BESIDE);
        press.resets.set(true);
        let (held, panel) = press.turn(vec![pointer::wheel(-30.0), pointer::release(HeldPress::BESIDE), pointer::wheel(-10.0)]);
        assert!(!press.resets.get(), "the component reset its scroll");
        assert_eq!((scrolls(&held), scrolls(&panel)), (vec![], vec![-10.0]), "value {value}: only the panel's share is left");
        let (held, _) = press.turn(Vec::new());
        assert!(held.is_empty(), "value {value}: nothing of the turn comes later: {held:?}");
    }
}

/// A leaf over a `u8` binding the wheel steps: a bound value control that declares the wheel in its sense.
#[derive(craft_ui::contract::Component)]
struct Stepped<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
}

impl Component for Stepped<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: SteppedStyleKey) -> PlainStyle {
        PlainStyle::min(CONTROL_SIZE)
    }

    /// A leaf's own press and focus, with the vertical wheel: bound, it takes the wheel only while focused or armed.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::WHEEL_Y
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// A leaf over a `u8` binding that only drags edit: it senses no wheel, so the wheel never steps it.
#[derive(craft_ui::contract::Component)]
struct DragOnly<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
}

impl Component for DragOnly<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: DragOnlyStyleKey) -> PlainStyle {
        PlainStyle::min(CONTROL_SIZE)
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// The size of a control in the wheel-steps trial.
const CONTROL_SIZE: Vec2 = Vec2::new(100.0, 20.0);

/// Presses the control `show` draws over a scroll region and turns the wheel over it: what the region and the control
/// each took.
fn wheel_after_press(mut show: impl FnMut(&mut Ui, &mut u8) -> Response) -> (Option<Vec2>, Option<Vec2>) {
    let region = Id::unique("steps_region");
    let mut value = 0u8;
    let control = Cell::new((Id::NULL, Rect::NOTHING));
    let read = Cell::new((None, None));
    let mut show_frame = |ui: &mut Ui| {
        let response = show(ui, &mut value);
        control.set((response.id, response.rect));
        register(ui.ctx(), WheelTaker::new(region, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).scrolls(true));
        read.set((take(ui.ctx(), region), take(ui.ctx(), control.get().0)));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let on = control.get().1.center();
    frames.frame(vec![pointer::moved(on)], &mut show_frame);
    frames.frame(vec![pointer::press(on)], &mut show_frame);
    frames.frame(vec![pointer::release(on)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    read.get()
}

/// A bound component that senses the wheel takes it once a press arms it, to step its value; one that senses
/// no wheel leaves it, pressed and bound as it is, to the scroll region around it.
#[trial]
fn a_bound_component_the_wheel_never_steps_leaves_the_wheel_to_the_region_around_it() {
    let stepped = wheel_after_press(|ui, value| Stepped { common: Common::new(), value: Bind::bound(value) }.id_salt("stepped").show(ui).response);
    assert!(stepped.0.is_none() && stepped.1.is_some(), "premise: a pressed value control takes the wheel from the region: {stepped:?}");
    let drag_only =
        wheel_after_press(|ui, value| DragOnly { common: Common::new(), value: Bind::bound(value) }.id_salt("drag_only").show(ui).response);
    assert!(drag_only.0.is_some() && drag_only.1.is_none(), "the region scrolls under a control the wheel never steps: {drag_only:?}");
}

/// A panel that scrolls over a free value control 20 points high.
struct ScrolledControl {
    frames: Frames,
    panel: Id,
    control: Id,
    /// The control's top, which the panel's scroll moves.
    top: Cell<f32>,
    /// How far each step of the control moves the control itself.
    reflow: f32,
    /// Whether the control shows.
    shown: bool,
    /// Whether the panel's content fits, so that it registers no taker.
    fits: bool,
    /// How much longer than at the start the panel's content is.
    grown: f32,
}

impl ScrolledControl {
    /// The pointer's place over the panel.
    const AT: Pos2 = Pos2::new(50.0, 100.0);

    /// The control with its top at `top` and the pointer resting at [`AT`](Self::AT).
    fn new(top: f32) -> Self {
        let (panel, control) = (Id::unique("scrolled_control_panel"), Id::unique("scrolled_control"));
        let mut this =
            ScrolledControl { frames: Frames::new(), panel, control, top: Cell::new(top), reflow: 0.0, shown: true, fits: false, grown: 0.0 };
        this.turn(vec![pointer::moved(Self::AT)]);
        for _ in 0..2 {
            this.turn(Vec::new());
        }
        this
    }

    /// One frame of `events`: whether the panel scrolled and whether the control stepped.
    fn turn(&mut self, events: Vec<Event>) -> (bool, bool) {
        let (panel, control, top, reflow, shown, fits) = (self.panel, self.control, &self.top, self.reflow, self.shown, self.fits);
        let grown = self.grown;
        let read = Cell::new((false, false));
        self.frames.frame(events, |ui| {
            let scroll = |owner| take_share(ui.ctx(), owner).map_or(0.0, |share| share.scroll.y);
            let (scrolled, stepped) = (scroll(panel), scroll(control));
            top.set(top.get() + scrolled + if stepped == 0.0 { 0.0 } else { reflow });
            let room = WheelRoom::new(Vec2::new(0.0, 1000.0 - top.get()), Vec2::new(0.0, 1000.0 + grown + top.get()));
            let view = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
            if !fits {
                register(ui.ctx(), WheelTaker::new(panel, view).vertical(true).scrolls(true).room(room));
            }
            if shown {
                widget(ui, control);
                register_stop(ui.ctx(), Stop::new(control, KeyUse::of(Input::Pointer)));
                let rect = Rect::from_min_size(Pos2::new(0.0, top.get()), Vec2::new(100.0, 20.0));
                register(ui.ctx(), WheelTaker::new(control, rect).vertical(true).value(true));
            }
            read.set((scrolled != 0.0, stepped != 0.0));
        });
        read.get()
    }

    /// A wheel turn of its own, with `before` in the frame ahead of it.
    fn new_gesture(&mut self, before: Vec<Event>) -> (bool, bool) {
        self.frames.advance(GESTURE_GAP * 2.0);
        self.turn(before);
        self.turn(vec![pointer::wheel(-5.0)])
    }

    fn holds_pointer(&self) -> bool {
        (self.top.get()..self.top.get() + 20.0).contains(&Self::AT.y)
    }
}

/// A panel scroll that brings a free value control under a still pointer does not hand it the next turn: the panel goes
/// on scrolling until the pointer moves or presses.
#[trial]
fn a_free_value_control_scrolled_under_a_still_pointer_waits_for_the_pointer() {
    let on = ScrolledControl::AT;
    for act in [vec![pointer::moved(on + Vec2::new(1.0, 0.0))], vec![pointer::press(on), pointer::release(on)]] {
        let mut scrolled = ScrolledControl::new(125.0);
        assert_eq!(scrolled.turn(vec![pointer::wheel(-30.0)]), (true, false), "the panel scrolls");
        assert!(scrolled.holds_pointer(), "CONTROL: the scroll brought the control under the pointer");
        assert_eq!(scrolled.new_gesture(Vec::new()), (true, false), "the next turn scrolls the panel too");
        assert!(scrolled.holds_pointer(), "CONTROL: the control is still under the pointer");
        assert_eq!(scrolled.new_gesture(vec![pointer::moved(on)]), (true, false), "a move to the same place is none");
        assert!(scrolled.holds_pointer(), "CONTROL: the control is still under the pointer");
        assert_eq!(scrolled.new_gesture(act.clone()), (false, true), "after {act:?} the control steps");
    }
}

#[trial]
fn a_focused_free_value_control_scrolled_under_a_still_pointer_takes_the_next_turn() {
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::focus::egui_focused;

    let mut scrolled = ScrolledControl::new(125.0);
    assert_eq!(scrolled.turn(vec![pointer::wheel(-30.0)]), (true, false), "the panel scrolls");
    assert!(scrolled.holds_pointer(), "the scroll brought the control under the pointer");
    request(&scrolled.frames.ctx, FocusTarget::Id(scrolled.control));
    scrolled.turn(Vec::new());
    assert_eq!(egui_focused(&scrolled.frames.ctx), Some(scrolled.control));
    assert_eq!(scrolled.new_gesture(Vec::new()), (false, true), "the focused control takes the next turn");
}

/// A control that first shows during a panel scroll (a lazily built row), or that the scroll moves while the pointer
/// stays over it, waits for the pointer as well.
#[trial]
fn a_free_value_control_that_a_scroll_shows_or_moves_under_the_pointer_waits() {
    for fits in [false, true] {
        let mut lazy = ScrolledControl::new(120.0);
        lazy.shown = false;
        lazy.turn(Vec::new());
        (lazy.shown, lazy.fits) = (true, fits);
        assert_eq!(lazy.turn(vec![pointer::wheel(-30.0)]), (true, false), "the panel scrolls");
        assert!(lazy.holds_pointer(), "CONTROL: the control shows under the pointer");
        assert_eq!(lazy.new_gesture(Vec::new()), (!fits, false), "a control the scroll showed, the content fits now: {fits}");
    }

    // A key scrolls the panel, so no wheel gesture runs as the control shows; a control that shows in place takes the wheel.
    // The content grows by the control's row in the last case, and nothing scrolls.
    for (moved, grown, takes) in [(-5.0, 0.0, (true, false)), (0.0, 0.0, (false, true)), (0.0, 20.0, (false, true))] {
        let mut keyed = ScrolledControl::new(95.0);
        keyed.shown = false;
        keyed.turn(Vec::new());
        (keyed.shown, keyed.grown) = (true, grown);
        keyed.top.set(95.0 + moved);
        keyed.turn(Vec::new());
        assert_eq!(keyed.new_gesture(Vec::new()), takes, "a control that shows as the panel moves by {moved} and grows by {grown}");
    }
    let mut nudged = ScrolledControl::new(95.0);
    nudged.top.set(90.0);
    nudged.turn(Vec::new());
    assert_eq!(nudged.new_gesture(Vec::new()), (true, false), "a control that a key's scroll moved under the pointer");

    let mut crossed = ScrolledControl::new(150.0);
    assert_eq!(crossed.turn(vec![pointer::wheel(-5.0)]), (true, false), "the panel scrolls");
    crossed.top.set(95.0);
    crossed.turn(vec![pointer::moved(ScrolledControl::AT + Vec2::new(1.0, 0.0))]);
    crossed.turn(vec![pointer::moved(ScrolledControl::AT)]);
    assert_eq!(crossed.turn(vec![pointer::wheel(-5.0)]), (true, false), "the running scroll stays with the panel");
    assert!(crossed.holds_pointer(), "CONTROL: the control is under the pointer");
    assert_eq!(crossed.new_gesture(Vec::new()), (true, false), "a control the scroll moved");
}

/// A value control that first shows under a still pointer during the gesture of another value control, or of a canvas
/// that scrolls nothing around it, can take the next one.
#[trial]
fn a_free_value_control_that_shows_during_an_unrelated_gesture_takes_the_next_turn() {
    for first_is_value in [true, false] {
        shows_during_the_gesture_of(first_is_value);
    }
}

fn shows_during_the_gesture_of(first_is_value: bool) {
    let (first, second) = (Id::unique("first_value_control"), Id::unique("second_value_control"));
    let at = ScrolledControl::AT;
    let shown = Cell::new(false);
    let read = Cell::new((false, false));
    let mut show = |ui: &mut Ui| {
        register(ui.ctx(), WheelTaker::new(first, Rect::from_center_size(at, CONTROL_SIZE)).vertical(true).value(first_is_value));
        if shown.get() {
            register(ui.ctx(), WheelTaker::new(second, Rect::from_center_size(at, CONTROL_SIZE / 2.0)).vertical(true).value(true));
        }
        let moved = |owner| take_share(ui.ctx(), owner).is_some_and(|share| share.scroll.y != 0.0);
        read.set((moved(first), moved(second)));
    };
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(at)], &mut show);
    frames.frame(vec![pointer::wheel(-5.0)], &mut show);
    assert_eq!(read.get(), (true, false), "the first control takes the gesture");
    shown.set(true);
    frames.frame(Vec::new(), &mut show);
    frames.frame(vec![pointer::wheel(-5.0)], &mut show);
    assert_eq!(read.get(), (true, false), "the first control keeps its running gesture");
    frames.advance(GESTURE_GAP * 2.0);
    frames.frame(vec![pointer::wheel(-5.0)], &mut show);
    assert_eq!(read.get(), (false, true), "the control that appeared under the pointer takes the next gesture");
}

/// A free value control the pointer rests on takes every turn, also when its own steps move it a little.
#[trial]
fn a_free_value_control_under_a_resting_pointer_keeps_taking_the_wheel() {
    for reflow in [0.0, 2.0] {
        let mut resting = ScrolledControl::new(90.0);
        resting.reflow = reflow;
        for turn in 0..3 {
            assert_eq!(resting.new_gesture(Vec::new()), (false, true), "reflow {reflow}, turn {turn}");
        }
    }
}

#[trial]
fn pointer_scoped_field_wheel_scrolls_the_panel_outside_the_focused_field() {
    let panel = Id::unique("pointer_scoped_wheel_panel");
    let field = Cell::new(Id::NULL);
    let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 20.0));
    let panel_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let seen = RefCell::new(Seen::default());
    let read = Cell::new((false, false));
    let mut show_frame = |ui: &mut Ui| {
        field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
        register(ui.ctx(), WheelTaker::new(panel, panel_rect).vertical(true).scrolls(true));
        register(ui.ctx(), WheelTaker::new(field.get(), field_rect).vertical(true).value(true).field(true).gated(true));
        let moved = |owner| take_share(ui.ctx(), owner).is_some_and(|share| share.scroll.y != 0.0);
        read.set((moved(panel), moved(field.get())));
    };
    let mut frames = Frames::new();
    frames.root(RootEnv::default().pointer_scoped_field_wheel(true));
    frames.idle(2, &mut show_frame);
    let on_field = field_rect.center();
    frames.frame(vec![pointer::moved(on_field)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (true, false), "an unfocused field leaves the wheel with its panel");

    pointer::click(&mut frames, on_field, &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (false, true), "the wheel steps the focused field under the pointer");

    frames.advance(GESTURE_GAP);
    frames.frame(vec![pointer::moved(Pos2::new(300.0, 300.0))], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (true, false), "the panel scrolls when the pointer is outside the focused field");
}

/// #4078: a dialog that opens with the focus on its first field does not hand that field the wheel over the rest of
/// its body, so scrolling the body does not change the number. A field the user chose keeps the wheel everywhere.
#[trial]
fn a_field_focused_by_its_dialog_opening_takes_the_wheel_only_under_the_pointer() {
    use craft_behavior::Input;
    use craft_ui::runtime::focus::{FocusPolicy, FocusTarget, KeyUse, request};
    use craft_ui::testing::focus::{Stop, egui_focused, named_id, pop_scope, push_scope, register_stop, widget};

    let body = named_id("opening_dialog_body");
    let field = named_id("opening_dialog_field");
    let other = named_id("opening_dialog_other");
    let field_rect = Cell::new(Rect::NOTHING);
    let body_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let read = Cell::new((false, false));
    let mut show_frame = |ui: &mut Ui| {
        push_scope(ui.ctx(), named_id("opening_dialog"), FocusPolicy::DIALOG, None);
        field_rect.set(widget(ui, field));
        register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Pointer)).text());
        widget(ui, other);
        register_stop(ui.ctx(), Stop::new(other, KeyUse::of(Input::Pointer)));
        pop_scope(ui.ctx());
        register(ui.ctx(), WheelTaker::new(body, body_rect).vertical(true).scrolls(true));
        register(ui.ctx(), WheelTaker::new(field, field_rect.get()).vertical(true).value(true).field(true).gated(true));
        let moved = |owner| take_share(ui.ctx(), owner).is_some_and(|share| share.scroll.y != 0.0);
        read.set((moved(body), moved(field)));
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show_frame);
    assert_eq!(egui_focused(&frames.ctx), Some(field), "the dialog opens with the focus on its field");
    let away = Pos2::new(300.0, 300.0);
    assert!(!field_rect.get().contains(away), "the pointer is over the body, away from the field");
    frames.frame(vec![pointer::moved(away)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (true, false), "away from the field the wheel scrolls the body");

    frames.advance(GESTURE_GAP);
    frames.frame(vec![pointer::moved(field_rect.get().center())], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (false, true), "over the field the wheel steps it");

    frames.advance(GESTURE_GAP);
    // The user moves the focus off the field and back, as Tab and Shift+Tab do.
    request(&frames.ctx, FocusTarget::Id(other));
    frames.frame(Vec::new(), &mut show_frame);
    request(&frames.ctx, FocusTarget::Id(field));
    frames.frame(vec![pointer::moved(away)], &mut show_frame);
    assert_eq!(egui_focused(&frames.ctx), Some(field), "the focus is back on the field");
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(read.get(), (false, true), "a field the user moved the focus to keeps the wheel away from it");
}

/// A wheel event of `delta` in `unit` with `modifiers`, in device phase `phase`.
fn wheel_event(unit: MouseWheelUnit, delta: Vec2, phase: TouchPhase, modifiers: Modifiers) -> Event {
    Event::MouseWheel { unit, delta, phase, modifiers, source: MouseWheelSource::Wheel }
}

#[trial]
fn a_fractional_ctrl_wheel_is_a_pinch_and_a_whole_notch_stays_a_scroll() {
    // egui reports the Ctrl key as `ctrl` and `command` off macOS.
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let ctrl_lines = |dy: f32| wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, dy), TouchPhase::Move, ctrl);
    let pinched = |shares: &[Wheel]| shares.len() == 1 && shares[0].zoom > 1.0 && shares[0].scroll == Vec2::ZERO;
    let scrolled = |shares: &[Wheel]| shares.len() == 1 && shares[0].zoom == 1.0 && shares[0].scroll.y > 0.0;
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let shares = Rc::clone(&seen);
        let view = Id::unique("pinch_view");
        let mut fixture = Fixture::new(move |ui| {
            register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).vertical(true).zoom(true));
            shares.borrow_mut().extend(take_share(ui.ctx(), view));
        });
        fixture.os(os);
        // As PhotoCraft sets egui: no wheel modifier is egui's own zoom, so a Ctrl+wheel reaches the view as a scroll.
        fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::NONE);
        fixture.settle();
        fixture.frame(vec![pointer::moved(Pos2::new(200.0, 150.0))]);
        seen.borrow_mut().clear();
        let step = |fixture: &mut Fixture, events: Vec<Event>| -> Vec<Wheel> {
            fixture.frame(events);
            std::mem::take(&mut *seen.borrow_mut())
        };

        // A touchpad driver's pinch step: a fractional Ctrl+wheel line.
        let fractional = step(&mut fixture, vec![ctrl_lines(0.4)]);
        if os == Os::Mac {
            assert!(scrolled(&fractional), "{os:?}: macOS reports its pinch itself, a Ctrl+wheel stays a scroll: {fractional:?}");
        } else {
            assert!(pinched(&fractional), "{os:?}: a fractional Ctrl+wheel is a pinch step: {fractional:?}");
        }
        let rounded = step(&mut fixture, vec![ctrl_lines(1.0)]);
        if os == Os::Mac {
            assert!(scrolled(&rounded), "{os:?}: {rounded:?}");
        } else {
            assert!(pinched(&rounded), "{os:?}: a whole notch right after a pinch step is the pinch's: {rounded:?}");
        }
        fixture.advance(0.5);
        let notch = step(&mut fixture, vec![ctrl_lines(1.0)]);
        assert!(scrolled(&notch), "{os:?}: a whole notch after the pinch paused is a wheel notch: {notch:?}");

        // A native pinch ends the run of folded steps.
        step(&mut fixture, vec![ctrl_lines(0.4)]);
        let native = step(&mut fixture, vec![Event::Zoom(1.1)]);
        assert!(native.len() == 1 && (native[0].zoom - 1.1).abs() < 1e-4, "{os:?}: a native pinch reaches the view as sent: {native:?}");
        let after_native = step(&mut fixture, vec![ctrl_lines(1.0)]);
        assert!(scrolled(&after_native), "{os:?}: a whole notch after a native pinch is a wheel notch: {after_native:?}");

        // A host whose Ctrl+wheel does something else (Zoom with Trackpad Pinch off, or its own Ctrl-scroll zoom rate)
        // turns the fold off: the fractional step stays a wheel event.
        fixture.root(RootEnv::default().ctrl_wheel_pinch(false));
        fixture.advance(0.5);
        let unfolded = step(&mut fixture, vec![ctrl_lines(0.4)]);
        assert!(scrolled(&unfolded), "{os:?}: with `ctrl_wheel_pinch` off a fractional Ctrl+wheel is a wheel event: {unfolded:?}");
    }
}

/// The zoom share carries its motion in points too: a Ctrl+wheel notch at the line speed the scroll share uses, a
/// trackpad's point event as the points it sent, so a taker that sizes by the wheel reads one rate on every target.
#[trial]
fn a_wheel_that_zooms_carries_its_motion_in_points() {
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shares = Rc::clone(&seen);
    let view = Id::unique("zoom_points_view");
    let mut fixture = Fixture::new(move |ui| {
        register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).vertical(true).zoom(true));
        shares.borrow_mut().extend(take_share(ui.ctx(), view));
    });
    fixture.os(Os::Windows);
    fixture.settle();
    fixture.frame(vec![pointer::moved(Pos2::new(200.0, 150.0))]);
    seen.borrow_mut().clear();
    let line = fixture.ctx().options(|options| options.input_options.line_scroll_speed);
    let near = |a: Vec2, b: Vec2| (a - b).length() < 1e-3;

    fixture.frame(vec![wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 1.0), TouchPhase::Move, ctrl)]);
    let notch = std::mem::take(&mut *seen.borrow_mut());
    assert!(notch.len() == 1 && near(notch[0].zoom_points, notch[0].zoom_lines * line), "a notch counts its lines at the line speed: {notch:?}");
    assert!(notch[0].zoom_points.y > notch[0].zoom_lines.y, "a line is more than a point: {notch:?}");

    fixture.advance(1.0);
    fixture.frame(vec![wheel_event(MouseWheelUnit::Point, Vec2::new(0.0, 12.0), TouchPhase::Move, ctrl)]);
    let points = std::mem::take(&mut *seen.borrow_mut());
    assert!(points.len() == 1 && near(points[0].zoom_points, Vec2::new(0.0, 12.0)), "a point event zooms by the points it sent: {points:?}");

    fixture.advance(1.0);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    let plain = std::mem::take(&mut *seen.borrow_mut());
    assert!(plain.iter().all(|share| share.zoom_points == Vec2::ZERO), "a wheel without the modifier zooms by nothing: {plain:?}");
}

#[trial]
fn a_wheel_that_zooms_carries_its_lines_and_the_gesture_gathers_them() {
    // egui reports the Ctrl key as `ctrl` and `command` off macOS; Ctrl is egui's zoom modifier there.
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let ctrl_lines = |dy: f32| wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, dy), TouchPhase::Move, ctrl);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shares = Rc::clone(&seen);
    let view = Id::unique("zoom_lines_view");
    let mut fixture = Fixture::new(move |ui| {
        register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).vertical(true).zoom(true));
        shares.borrow_mut().extend(take_share(ui.ctx(), view));
    });
    fixture.os(Os::Windows);
    fixture.settle();
    fixture.frame(vec![pointer::moved(Pos2::new(200.0, 150.0))]);
    seen.borrow_mut().clear();
    let step = |fixture: &mut Fixture, events: Vec<Event>| -> Vec<Wheel> {
        fixture.frame(events);
        std::mem::take(&mut *seen.borrow_mut())
    };
    let near = |a: Vec2, b: Vec2| (a - b).length() < 1e-4;

    // Two notches in one pass zoom as one factor and count as two lines; the next notch of the gesture gathers on.
    let two = step(&mut fixture, vec![ctrl_lines(1.0), ctrl_lines(1.0)]);
    assert!(two.len() == 1 && two[0].zoom > 1.0 && two[0].scroll == Vec2::ZERO, "two notches zoom: {two:?}");
    assert_eq!((two[0].zoom_lines, two[0].zoom_gathered), (Vec2::new(0.0, 2.0), Vec2::new(0.0, 2.0)), "{two:?}");
    let down = step(&mut fixture, vec![ctrl_lines(-1.0)]);
    assert_eq!((down[0].zoom_lines, down[0].zoom_gathered), (Vec2::new(0.0, -1.0), Vec2::new(0.0, 1.0)), "{down:?}");

    // A touchpad driver's fractional Ctrl+wheel reaches the view as a pinch step and carries its lines too.
    fixture.advance(1.0);
    let folded = step(&mut fixture, vec![ctrl_lines(0.4)]);
    assert!(folded.len() == 1 && folded[0].zoom > 1.0, "a pinch step: {folded:?}");
    assert!(near(folded[0].zoom_lines, Vec2::new(0.0, 0.4)) && near(folded[0].zoom_gathered, Vec2::new(0.0, 0.4)), "a new gesture: {folded:?}");

    // Opposing fine steps carry their metadata to the zoom taker even when every delta cancels.
    for fold in [false, true] {
        fixture.root(RootEnv::default().ctrl_wheel_pinch(fold));
        fixture.advance(1.0);
        let reversed = step(&mut fixture, vec![ctrl_lines(0.5), ctrl_lines(-0.5)]);
        assert!(
            reversed.len() == 1 && reversed[0].zoom_fine && reversed[0].zoom_lines == Vec2::ZERO && reversed[0].zoom == 1.0,
            "fold={fold}: a canceled fine pass still reaches the zoom taker: {reversed:?}"
        );
    }

    // A native pinch and a wheel without the modifier carry none.
    fixture.advance(1.0);
    let native = step(&mut fixture, vec![Event::Zoom(1.1)]);
    assert!(native.len() == 1 && native[0].zoom_lines == Vec2::ZERO, "a native pinch: {native:?}");
    fixture.advance(1.0);
    let plain = step(&mut fixture, vec![pointer::wheel_lines(1.0)]);
    assert!(plain.len() == 1 && plain[0].zoom_lines == Vec2::ZERO && plain[0].zoom == 1.0, "a plain wheel: {plain:?}");

    // With Alt as the zoom modifier, the user's wheel speed scales the notch it zooms by but not the lines it counts.
    fixture.ctx().options_mut(|options| options.input_options.zoom_modifier = Modifiers::ALT);
    fixture.root(RootEnv::default().wheel_speed(WheelSpeed::new(3.0, 3.0)));
    fixture.advance(1.0);
    let alt = step(&mut fixture, vec![wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 1.0), TouchPhase::Move, Modifiers::ALT)]);
    assert!(alt.len() == 1 && near(alt[0].zoom_lines, Vec2::new(0.0, 1.0)), "one notch at three times the speed: {alt:?}");
}

/// A timeline turns the zoom wheel into a scroll. Under a dock over the canvas it does not reach that wheel, so the list
/// in the dock is not scrolled by it.
#[trial]
fn a_covered_sideways_zone_leaves_the_zoom_wheel_of_the_dock_over_it_alone() {
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let [timeline, dock, list] = ["covered_timeline", "covering_dock", "list_in_the_dock"].map(Id::unique);
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
    let scrolled = |covers: bool| {
        let read = Cell::new((None, None));
        let mut show_frame = |ui: &mut Ui| {
            let zone = WheelTaker::new(timeline, rect).horizontal(true).vertical(true).zoom(true).sideways(Some(SidewaysWheel::Command));
            register(ui.ctx(), zone);
            if covers {
                register(ui.ctx(), WheelTaker::new(dock, rect).covers(true));
                register(ui.ctx(), WheelTaker::new(list, rect).vertical(true).scrolls(true));
            }
            read.set((take(ui.ctx(), timeline), take(ui.ctx(), list)));
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        frames.frame(vec![pointer::moved(rect.center())], &mut show_frame);
        frames.hold(ctrl);
        frames.frame(vec![wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, -1.0), TouchPhase::Move, ctrl)], &mut show_frame);
        let moves = |share: Option<Vec2>| share.is_some_and(|scroll| scroll.y != 0.0);
        let (timeline, list) = read.get();
        (moves(timeline), moves(list))
    };
    assert_eq!(scrolled(false), (true, false), "CONTROL: the bare timeline scrolls by the zoom wheel");
    assert_eq!(scrolled(true), (false, false), "under the dock it does not, and neither does the list over it");
}

#[trial]
fn the_system_dialog_blocks_fractional_ctrl_wheel_zoom_until_it_closes() {
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let view = Id::unique("external_dialog_canvas");
    let at = Pos2::new(200.0, 150.0);
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let fine_wheel = || wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 0.4), TouchPhase::Move, ctrl);
    let mut frames = Frames::new();
    let mut step = |external, events| {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default().ctrl_wheel_pinch(true)).external_modal(external));
        let mut share = None;
        frames.frame_without_input(events, |ui| {
            let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
            register(ui.ctx(), WheelTaker::new(view, room).vertical(true).zoom(true));
            share = take_share(ui.ctx(), view);
        });
        share
    };
    step(false, vec![pointer::moved(at)]);
    step(false, vec![]);
    let blocked = step(true, vec![fine_wheel()]);
    assert!(blocked.is_none_or(|wheel| wheel.zoom_lines == Vec2::ZERO && wheel.zoom == 1.0), "the dialog owns the wheel: {blocked:?}");
    let resumed = step(false, vec![fine_wheel()]);
    assert!(resumed.is_some_and(|wheel| wheel.zoom_lines.y > 0.0 && wheel.zoom > 1.0), "canvas zoom resumes: {resumed:?}");
}

#[trial]
fn a_wheel_gesture_ends_for_a_value_control_in_any_wheel_scope_and_not_for_a_scroll_region_or_the_canvas() {
    let panel = Id::unique("gesture_panel");
    let slider = Id::unique("gesture_slider");
    let canvas = Id::unique("gesture_canvas");
    let seen: RefCell<Vec<(Id, Wheel)>> = RefCell::new(Vec::new());
    let mut show_frame = |ui: &mut egui::Ui| {
        let ctx = ui.ctx();
        register(ctx, WheelTaker::new(panel, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).scrolls(true));
        // A slider in a free wheel scope: neither gated nor a field, a value control all the same.
        register(ctx, WheelTaker::new(slider, Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0))).vertical(true).value(true));
        register(ctx, WheelTaker::new(canvas, Rect::from_min_size(Pos2::new(200.0, 200.0), Vec2::splat(180.0))).vertical(true).zoom(true));
        for id in [panel, slider, canvas] {
            if let Some(share) = take_share(ctx, id) {
                seen.borrow_mut().push((id, share));
            }
        }
    };
    let ends = |shares: &[(Id, Wheel)]| -> Vec<Id> {
        let ends: Vec<&(Id, Wheel)> = shares.iter().filter(|(_, share)| share.phase == WheelPhase::End).collect();
        assert!(ends.iter().all(|(_, share)| share.scroll == Vec2::ZERO), "an end share moves nothing: {ends:?}");
        ends.into_iter().map(|(id, _)| *id).collect()
    };
    // Lets the gap pass with idle frames and returns every share seen since the last call.
    let close = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut egui::Ui)| -> Vec<(Id, Wheel)> {
        frames.advance(GESTURE_GAP);
        frames.idle(2, &mut *show_frame);
        std::mem::take(&mut *seen.borrow_mut())
    };
    let (on_slider, on_panel, on_canvas) = (Pos2::new(70.0, 60.0), Pos2::new(300.0, 100.0), Pos2::new(290.0, 290.0));
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    seen.borrow_mut().clear();

    // The gap ends a gesture of a value control: one end share, and a pass is asked for when the gap ends.
    frames.frame(vec![pointer::moved(on_slider)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    let turned = frames.ctx.input(|input| input.time);
    // egui smooths a large wheel step over a few frames and asks for a pass at once until it is spent; the gap's wake
    // is the delay once egui has settled.
    let mut delay = Some(0.0);
    for _ in 0..60 {
        frames.idle(1, &mut show_frame);
        delay = frames.repaint_delay().map(|delay| delay.as_secs_f64());
        if delay != Some(0.0) {
            break;
        }
    }
    let left = GESTURE_GAP - (frames.ctx.input(|input| input.time) - turned);
    assert!(
        left > 0.0 && delay.is_some_and(|delay| (delay - left).abs() < 0.02),
        "a running gesture of a value control asks for a pass when its gap ends: {delay:?} against {left}"
    );
    let shares = close(&mut frames, &mut show_frame);
    assert!(shares.first().is_some_and(|(id, share)| *id == slider && share.phase == WheelPhase::Move), "the slider took the wheel: {shares:?}");
    assert_eq!(ends(&shares), [slider], "the gap ends the slider's gesture once");

    // A press ends it at once.
    frames.frame(vec![pointer::moved(on_slider)], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    seen.borrow_mut().clear();
    frames.frame(vec![pointer::press(on_panel)], &mut show_frame);
    let pressed = std::mem::take(&mut *seen.borrow_mut());
    assert_eq!(ends(&pressed), [slider], "a press ends the slider's gesture in its pass");
    frames.frame(vec![pointer::release(on_panel)], &mut show_frame);
    assert!(ends(&close(&mut frames, &mut show_frame)).is_empty(), "an ended gesture ends once");

    // A scroll region and the canvas hear no end of their own.
    for at in [on_panel, on_canvas] {
        frames.frame(vec![pointer::moved(at)], &mut show_frame);
        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        let shares = close(&mut frames, &mut show_frame);
        assert!(!shares.is_empty(), "the wheel at {at:?} reached its taker");
        assert!(ends(&shares).is_empty(), "no end share for the taker at {at:?}: {shares:?}");
    }

    // A device that reports phases ends the gesture itself; its end reaches the owner as sent, and only once.
    for (at, owner) in [(on_slider, slider), (on_panel, panel)] {
        frames.frame(vec![pointer::moved(at)], &mut show_frame);
        for (dy, phase) in [(-10.0, TouchPhase::Start), (-10.0, TouchPhase::Move), (0.0, TouchPhase::End)] {
            frames.frame(vec![wheel_event(MouseWheelUnit::Point, Vec2::new(0.0, dy), phase, Modifiers::NONE)], &mut show_frame);
        }
        assert_eq!(ends(&close(&mut frames, &mut show_frame)), [owner], "the device's end reaches the gesture's owner once");
    }
}

/// A popup layer that holds one probe.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Popup {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Popup {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PopupStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Popup {}

#[trial]
fn a_wheel_over_an_open_popup_goes_to_the_popup_and_not_to_the_region_under_it() {
    let anchor = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(30.0, 20.0));
    let (field_seen, popup_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let open = std::cell::Cell::new(false);
    let popup_rect = std::cell::Cell::new(Rect::NOTHING);
    let field = std::cell::Cell::new(Id::NULL);
    let popup = Id::unique("wheel_popup");
    let panel = Id::unique("wheel_panel");
    let shares: RefCell<Vec<(Id, Wheel)>> = RefCell::new(Vec::new());
    let mut show_frame = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 20.0));
        field.set(Probe::new(&field_seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
        if open.get() {
            let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
            let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
            // The popup's scroll region registers inside the popup's body, as a region in a layer does.
            let out = Popup { common: Common::new(), props }.id_salt("wheel_popup_layer").show(ui, |ui, _| {
                Probe::new(&popup_seen).size(Vec2::new(120.0, 60.0)).show(ui);
                register(ui.ctx(), WheelTaker::new(popup, popup_rect.get()).vertical(true).scrolls(true));
            });
            popup_rect.set(out.output.rect);
        }
        register(&ctx, WheelTaker::new(panel, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).scrolls(true));
        register(&ctx, WheelTaker::new(field.get(), field_rect).vertical(true).field(true));
        for id in [panel, field.get(), popup] {
            if let Some(share) = take_share(&ctx, id) {
                shares.borrow_mut().push((id, share));
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    pointer::click(&mut frames, Pos2::new(50.0, 10.0), &mut show_frame);
    // Each wheel starts its own gesture, which splits by position.
    let wheel_at = |frames: &mut Frames, at: Pos2, show_frame: &mut dyn FnMut(&mut Ui)| -> Vec<Id> {
        frames.advance(GESTURE_GAP);
        frames.frame(vec![pointer::moved(at)], &mut *show_frame);
        shares.borrow_mut().clear();
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        shares.borrow().iter().map(|(id, _)| *id).collect()
    };

    let beside = Pos2::new(300.0, 300.0);
    assert_eq!(wheel_at(&mut frames, beside, &mut show_frame), [field.get()], "the focused field takes the wheel over the region");

    open.set(true);
    frames.idle(4, &mut show_frame);
    assert!(popup_rect.get().is_positive(), "the popup shows: {:?}", popup_rect.get());
    let on_popup = popup_rect.get().center();
    assert_eq!(
        wheel_at(&mut frames, on_popup, &mut show_frame),
        [popup],
        "the popup under the pointer takes the wheel, not the focused field or the region"
    );
}

/// A floating panel with no scroll region of its own does not pass the wheel to the canvas under it, and one with a
/// scroll region takes the wheel itself. A wheel gesture begun on the canvas goes on there when the pointer crosses
/// into the panel.
#[trial]
fn a_wheel_over_a_floating_panel_does_not_reach_the_canvas_under_it() {
    const PANEL_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(260.0, 220.0) };
    let canvas = Id::unique("floating_wheel_canvas");
    let region = Id::unique("floating_wheel_region");
    let (panel_seen, field_seen) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let field = Cell::new(Id::NULL);
    let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 20.0));
    let panel_rect = Cell::new(Rect::NOTHING);
    let scrolls = Cell::new(false);
    let shares: RefCell<Vec<Id>> = RefCell::new(Vec::new());
    let mut show_frame = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        field.set(Probe::new(&field_seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
        register(&ctx, WheelTaker::new(canvas, Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.0))).vertical(true).zoom(true));
        register(&ctx, WheelTaker::new(field.get(), field_rect).vertical(true).field(true));
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().placed(PANEL_AT))).sizing(Sizing::Content);
        let out = Popup { common: Common::new(), props }.id_salt("floating_wheel_panel").show(ui, |ui, _| {
            Probe::new(&panel_seen).size(PANEL_AT.size()).show(ui);
            if scrolls.get() {
                register(ui.ctx(), WheelTaker::new(region, panel_rect.get()).vertical(true).scrolls(true));
            }
        });
        panel_rect.set(out.output.rect);
        for id in [canvas, region, field.get()] {
            if take_share(&ctx, id).is_some() {
                shares.borrow_mut().push(id);
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show_frame);
    assert!(panel_rect.get().is_positive(), "the panel shows: {:?}", panel_rect.get());
    let (on_panel, on_canvas) = (panel_rect.get().center(), Pos2::new(500.0, 500.0));
    assert!(!panel_rect.get().contains(on_canvas), "the second point is on the canvas, away from the panel");
    let turn = |frames: &mut Frames, at: Pos2, show_frame: &mut dyn FnMut(&mut Ui)| -> Vec<Id> {
        frames.frame(vec![pointer::moved(at)], &mut *show_frame);
        shares.borrow_mut().clear();
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        shares.borrow().clone()
    };

    frames.advance(GESTURE_GAP);
    assert_eq!(turn(&mut frames, on_canvas, &mut show_frame), [canvas], "the canvas takes the wheel over itself");
    frames.advance(GESTURE_GAP);
    assert_eq!(turn(&mut frames, on_panel, &mut show_frame), Vec::<Id>::new(), "over the panel the canvas takes no share");

    // A gesture begun on the canvas keeps its owner while it runs.
    frames.advance(GESTURE_GAP);
    assert_eq!(turn(&mut frames, on_canvas, &mut show_frame), [canvas], "a gesture begins on the canvas");
    assert_eq!(turn(&mut frames, on_panel, &mut show_frame), [canvas], "the running gesture goes on on the canvas");

    scrolls.set(true);
    frames.advance(GESTURE_GAP);
    frames.idle(2, &mut show_frame);
    assert_eq!(turn(&mut frames, on_panel, &mut show_frame), [region], "a scroll region in the panel takes the wheel");

    // A focused field takes the wheel wherever the pointer is, over the panel too.
    scrolls.set(false);
    frames.advance(GESTURE_GAP);
    pointer::click(&mut frames, field_rect.center(), &mut show_frame);
    frames.advance(GESTURE_GAP);
    assert_eq!(turn(&mut frames, on_panel, &mut show_frame), [field.get()], "the focused field takes the wheel over the panel");
}

/// A body shown through a transform on its own sublayer inside a floating panel belongs to the panel: a scroll region
/// of the panel takes the wheel over it, not the canvas under the panel.
#[trial]
fn a_wheel_over_a_transformed_body_in_a_floating_panel_stays_in_the_panel() {
    use craft_behavior::CanvasTransform;
    const PANEL_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(300.0, 260.0) };
    let canvas = Id::unique("transformed_wheel_canvas");
    let region = Id::unique("transformed_wheel_region");
    let body_rect = Rect::from_min_size(PANEL_AT.min + Vec2::splat(20.0), Vec2::new(120.0, 80.0));
    let root = ProbeRoot::new("transformed_wheel_body", body_rect, Sense::HOVER)
        .arena()
        .transformed(CanvasTransform::new(1.0, Vec2::ZERO))
        .blocker(body_rect.size());
    let shares: RefCell<Vec<Id>> = RefCell::new(Vec::new());
    let mut show_frame = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        register(&ctx, WheelTaker::new(canvas, Rect::from_min_size(Pos2::ZERO, Vec2::splat(600.0))).vertical(true).zoom(true));
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().placed(PANEL_AT))).sizing(Sizing::Content);
        Popup { common: Common::new(), props }.id_salt("transformed_wheel_panel").show(ui, |ui, _| {
            show(ui, std::slice::from_ref(&root));
            register(ui.ctx(), WheelTaker::new(region, body_rect).vertical(true).scrolls(true));
        });
        for id in [canvas, region] {
            if take_share(&ctx, id).is_some() {
                shares.borrow_mut().push(id);
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show_frame);
    let on_body = body_rect.center();
    assert_ne!(
        frames.ctx.layer_id_at(on_body),
        frames.ctx.layer_id_at(PANEL_AT.max - Vec2::splat(5.0)),
        "the body shows on a layer of its own inside the panel"
    );
    frames.advance(GESTURE_GAP);
    frames.frame(vec![pointer::moved(on_body)], &mut show_frame);
    shares.borrow_mut().clear();
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert_eq!(*shares.borrow(), [region], "the panel's region takes the wheel over its transformed body");
}

/// A modal layer with an empty body.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct WheelModal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for WheelModal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: WheelModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for WheelModal {}

#[trial]
fn a_wheel_gesture_carries_the_keys_held_during_it_and_whether_it_began_under_a_modal() {
    let canvas = Id::unique("held_canvas");
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let open = Cell::new(false);
    let last: Cell<Option<Wheel>> = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        if open.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            WheelModal { common: Common::new(), props }.id_salt("wheel_modal").show(ui, |_, _| {});
        }
        register(ui.ctx(), WheelTaker::new(canvas, rect).vertical(true).scrolls(true));
        if let Some(share) = take_share(ui.ctx(), canvas) {
            last.set(Some(share));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(390.0, 390.0))], &mut show_frame);
    let turn = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut Ui)| {
        last.set(None);
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        last.take()
    };

    let first = turn(&mut frames, &mut show_frame).expect("the canvas takes the wheel");
    assert_eq!((first.held, first.modal), (craft_keymap::Mods::NONE, false), "a plain turn: {first:?}");
    // Shift tapped between two events of the turn counts for the rest of it.
    frames.hold(Modifiers::SHIFT);
    frames.frame(Vec::new(), &mut show_frame);
    frames.hold(Modifiers::NONE);
    let after = turn(&mut frames, &mut show_frame).expect("the turn goes on");
    assert!(after.held.shift && !after.mods.shift, "the tapped key is held for the turn, not in this event: {after:?}");
    frames.advance(GESTURE_GAP);
    frames.idle(2, &mut show_frame);
    let next = turn(&mut frames, &mut show_frame).expect("a new turn");
    assert!(!next.held.shift, "a new turn starts with no keys held: {next:?}");

    // A turn that begins under a modal stays marked once the modal closes, until the gap ends it.
    frames.advance(GESTURE_GAP);
    open.set(true);
    frames.idle(2, &mut show_frame);
    assert!(turn(&mut frames, &mut show_frame).is_none(), "the modal holds the wheel");
    open.set(false);
    frames.frame(Vec::new(), &mut show_frame);
    let under = turn(&mut frames, &mut show_frame).expect("the canvas takes the rest of the turn");
    assert!(under.modal, "the rest of a turn begun under the modal: {under:?}");
    frames.advance(GESTURE_GAP);
    frames.idle(2, &mut show_frame);
    let fresh = turn(&mut frames, &mut show_frame).expect("a new turn");
    assert!(!fresh.modal, "a turn begun after the gap: {fresh:?}");
}

#[trial]
fn a_wheel_gesture_counts_only_the_shares_its_owner_claimed_and_an_app_modal_marks_it() {
    let canvas = Id::unique("claim_canvas");
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    // What the body does with this pass's share: claim it with this much spent, and mark the turn modal.
    let claim: Cell<Option<Vec2>> = Cell::new(None);
    let modal = Cell::new(false);
    let last: Cell<Option<Wheel>> = Cell::new(None);
    let last_token = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        register(ui.ctx(), WheelTaker::new(canvas, rect).vertical(true).scrolls(true));
        if let Some(share) = take_share(ui.ctx(), canvas) {
            last.set(Some(share));
            let token = craft_ui::runtime::wheel::claim_token(ui.ctx(), canvas).expect("a claimable share");
            last_token.set(Some(token));
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                for spent in [Vec2::new(invalid, 0.0), Vec2::new(0.0, invalid)] {
                    assert!(!craft_ui::runtime::wheel::claim(ui.ctx(), canvas, token, spent), "a claim of {spent:?} is refused");
                }
            }
            if let Some(spent) = claim.get() {
                // A body that runs twice in a pass claims once.
                assert!(craft_ui::runtime::wheel::claim(ui.ctx(), canvas, token, spent));
                assert!(craft_ui::runtime::wheel::claim(ui.ctx(), canvas, token, spent));
            }
            if modal.get() {
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), canvas);
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(200.0, 200.0))], &mut show_frame);
    let turn = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut Ui), take: Option<Vec2>| {
        claim.set(take);
        last.set(None);
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        last.take().expect("the canvas takes the wheel")
    };

    // The first share is not claimed: the claims count nothing of it.
    let first = turn(&mut frames, &mut show_frame, None);
    assert!(!first.claimed && first.claimed_gathered == Vec2::ZERO, "nothing claimed yet: {first:?}");
    assert!(
        !craft_ui::runtime::wheel::claim(&frames.ctx, canvas, last_token.get().expect("the last share's token"), Vec2::new(0.0, 10.0)),
        "a share cannot be claimed between passes"
    );
    assert!(!craft_ui::runtime::wheel::claimed(&frames.ctx, canvas), "a rejected claim does not cancel navigation");
    let second = turn(&mut frames, &mut show_frame, Some(Vec2::new(0.0, 1.0)));
    assert!(!second.claimed && second.claimed_gathered == Vec2::ZERO, "the first share was left unclaimed: {second:?}");
    assert!(
        !craft_ui::runtime::wheel::claim(&frames.ctx, canvas, last_token.get().expect("the last share's token"), Vec2::new(0.0, 10.0)),
        "a late claim cannot replace the body's spent motion"
    );
    let third = turn(&mut frames, &mut show_frame, Some(Vec2::new(0.0, -1.0)));
    assert!(third.claimed, "the second share was claimed: {third:?}");
    assert_eq!((third.claimed_gathered, third.claimed_spent), (second.scroll, Vec2::new(0.0, 1.0)), "one claim of the second share: {third:?}");
    assert_eq!(third.gathered, first.scroll + second.scroll + third.scroll, "the gesture still gathers every share: {third:?}");
    let fourth = turn(&mut frames, &mut show_frame, None);
    assert_eq!((fourth.claimed_gathered, fourth.claimed_spent), (second.scroll + third.scroll, Vec2::ZERO), "{fourth:?}");

    // An app's own modal marks the rest of the turn, and a new turn starts with no claims and no mark.
    modal.set(true);
    let marked = turn(&mut frames, &mut show_frame, None);
    assert!(!marked.modal, "the mark comes after the share: {marked:?}");
    modal.set(false);
    let after = turn(&mut frames, &mut show_frame, None);
    assert!(after.modal && after.claimed, "the rest of the turn is marked: {after:?}");
    frames.advance(GESTURE_GAP);
    frames.idle(2, &mut show_frame);
    let fresh = turn(&mut frames, &mut show_frame, None);
    assert!(!fresh.modal && !fresh.claimed && fresh.claimed_gathered == Vec2::ZERO && fresh.claimed_spent == Vec2::ZERO, "{fresh:?}");
}

/// A value control that marks its gesture modal on the `End` share does not mark the gesture that begins in the same
/// pass on another taker.
#[trial]
fn an_app_modal_mark_on_an_end_share_does_not_mark_the_next_gesture() {
    let slider = Id::unique("end_mark_slider");
    let canvas = Id::unique("end_mark_canvas");
    let slider_rect = Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0));
    let canvas_rect = Rect::from_min_size(Pos2::new(200.0, 200.0), Vec2::splat(200.0));
    let last: Cell<Option<Wheel>> = Cell::new(None);
    let ends = Cell::new(0);
    let mut show_frame = |ui: &mut Ui| {
        register(ui.ctx(), WheelTaker::new(slider, slider_rect).vertical(true).value(true));
        register(ui.ctx(), WheelTaker::new(canvas, canvas_rect).vertical(true).scrolls(true));
        if take_share(ui.ctx(), slider).is_some_and(|share| share.phase == WheelPhase::End) {
            ends.set(ends.get() + 1);
            craft_ui::runtime::wheel::mark_modal(ui.ctx(), slider);
        }
        if let Some(share) = take_share(ui.ctx(), canvas) {
            last.set(Some(share));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(70.0, 60.0))], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    frames.advance(GESTURE_GAP);
    // The gap ends the slider's gesture in the pass whose wheel begins the canvas's.
    frames.frame(vec![pointer::moved(Pos2::new(300.0, 300.0)), pointer::wheel(-30.0)], &mut show_frame);
    let first = last.take().expect("the canvas takes the wheel");
    assert_eq!(ends.take(), 1, "the slider reads its end in the same pass");
    assert!(!first.modal, "{first:?}");
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    let next = last.take().expect("the canvas takes the rest of its gesture");
    assert!(!next.modal, "the slider's mark on its end share stays off the canvas's gesture: {next:?}");

    // Within the gap the gesture goes on on the canvas, and the mark on the slider's end share marks the rest of it.
    frames.advance(GESTURE_GAP);
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(70.0, 60.0))], &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(300.0, 300.0)), pointer::wheel(-30.0)], &mut show_frame);
    let handed = last.take().expect("the canvas takes the running gesture");
    assert_eq!(ends.take(), 1, "the slider reads the end of its part in the same pass");
    assert!(!handed.modal, "the mark comes after the share: {handed:?}");
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    let rest = last.take().expect("the canvas takes the rest of the gesture");
    assert!(rest.modal, "the slider's mark reaches the gesture it handed on: {rest:?}");
}

/// When a scroll owner inside a focused field takes the field's share, that scroll owner marks the gesture modal and
/// the field, which received nothing, does not.
#[trial]
fn a_scroll_owner_inside_a_focused_field_marks_the_gesture_in_the_fields_place() {
    for (field_marks, reset) in [(true, false), (false, false), (false, true)] {
        let text = Id::unique("stand_in_text");
        let field = Cell::new(Id::NULL);
        let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
        let seen = RefCell::new(Seen::default());
        let marking = Cell::new(false);
        let last: Cell<Option<Wheel>> = Cell::new(None);
        let field_shares = Cell::new(0);
        let mut show_frame = |ui: &mut Ui| {
            field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
            register(ui.ctx(), WheelTaker::new(field.get(), field_rect).vertical(true).field(true));
            register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
            if reset && marking.replace(false) {
                reset_scroll(ui.ctx(), text);
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), text);
            }
            if take_share(ui.ctx(), field.get()).is_some() {
                field_shares.set(field_shares.get() + 1);
            }
            if let Some(share) = take_share(ui.ctx(), text) {
                last.set(Some(share));
                if marking.get() {
                    craft_ui::runtime::wheel::mark_modal(ui.ctx(), if field_marks { field.get() } else { text });
                }
            }
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        pointer::click(&mut frames, text_rect.center(), &mut show_frame);
        frames.advance(GESTURE_GAP);
        marking.set(true);
        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        marking.set(false);
        let first = last.take();
        if reset {
            assert!(first.is_none(), "the reset removes the first share");
        } else {
            assert!(first.is_some_and(|share| !share.modal), "the first share reaches the text before its modal mark: {first:?}");
        }
        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        let next = last.take().expect("the text takes the rest of the gesture");
        assert_eq!(field_shares.get(), 0, "the field receives no share");
        assert_eq!(next.modal, !field_marks && !reset, "field marks {field_marks}, reset {reset}: {next:?}");
    }
}

/// A scroll owner inside a focused field that stops registering no longer marks the gesture in the field's place, and
/// the field marks it again.
#[trial]
fn a_focused_field_marks_its_gesture_again_once_the_scroll_owner_inside_it_leaves() {
    let text = Id::unique("leaving_text");
    let field = Cell::new(Id::NULL);
    let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
    let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
    let seen = RefCell::new(Seen::default());
    let shows_text = Cell::new(true);
    let mark = Cell::new(false);
    let last: Cell<Option<Wheel>> = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
        register(ui.ctx(), WheelTaker::new(field.get(), field_rect).vertical(true).field(true));
        if shows_text.get() {
            register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
        }
        if mark.take() {
            craft_ui::runtime::wheel::mark_modal(ui.ctx(), field.get());
        }
        for id in [field.get(), text] {
            if let Some(share) = take_share(ui.ctx(), id) {
                last.set(Some(share));
            }
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    pointer::click(&mut frames, text_rect.center(), &mut show_frame);
    frames.advance(GESTURE_GAP);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    assert!(last.take().is_some_and(|share| !share.modal), "the text inside the field takes the wheel");
    shows_text.set(false);
    frames.frame(Vec::new(), &mut show_frame);
    mark.set(true);
    frames.frame(Vec::new(), &mut show_frame);
    frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
    let next = last.take().expect("the field takes the rest of the gesture");
    assert!(next.modal, "the field's mark counts once the text has left: {next:?}");
}

/// A fresh gesture lets the focused field mark again; a momentum run keeps its swipe's scroll owner as its stand-in.
#[trial]
fn a_focused_field_marks_a_fresh_gesture_but_delegates_a_resumed_swipe() {
    for source in [MouseWheelSource::Wheel, MouseWheelSource::Trackpad, MouseWheelSource::Momentum] {
        for field_marks in [true, false] {
            let text = Id::unique("fresh_gesture_text");
            let field = Cell::new(Id::NULL);
            let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
            let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
            let seen = RefCell::new(Seen::default());
            let mark = Cell::new(false);
            let last: Cell<Option<Wheel>> = Cell::new(None);
            let text_share: Cell<Option<Wheel>> = Cell::new(None);
            let mut show_frame = |ui: &mut Ui| {
                field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
                register(ui.ctx(), WheelTaker::new(field.get(), field_rect).horizontal(true).vertical(true).field(true));
                register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
                if mark.take() {
                    craft_ui::runtime::wheel::mark_modal(ui.ctx(), if field_marks { field.get() } else { text });
                }
                if let Some(share) = take_share(ui.ctx(), field.get()) {
                    last.set(Some(share));
                }
                if let Some(share) = take_share(ui.ctx(), text) {
                    text_share.set(Some(share));
                }
            };
            let mut frames = Frames::new();
            frames.idle(2, &mut show_frame);
            pointer::click(&mut frames, text_rect.center(), &mut show_frame);
            frames.advance(GESTURE_GAP);
            frames.frame(vec![swipe(-30.0, TouchPhase::Start, MouseWheelSource::Trackpad)], &mut show_frame);
            assert!(text_share.take().is_some(), "the text inside the field takes the vertical wheel");
            assert!(last.take().is_none(), "the field receives no vertical share");
            if source == MouseWheelSource::Wheel {
                frames.advance(GESTURE_GAP);
            } else {
                frames.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)], &mut show_frame);
                let end = last.take().expect("the field receives the device end");
                assert_eq!(end.phase, WheelPhase::End);
                assert_eq!(end.scroll, Vec2::ZERO);
            }
            let horizontal = || Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: Vec2::new(-30.0, 0.0),
                phase: TouchPhase::Move,
                modifiers: Modifiers { shift: true, ..Modifiers::NONE },
                source,
            };
            frames.frame(vec![horizontal()], &mut show_frame);
            let first = last.take().expect("the field takes the horizontal wheel");
            assert!(!first.modal && first.scroll.x != 0.0 && first.scroll.y == 0.0, "{source:?}: {first:?}");
            assert!(text_share.take().is_none(), "the text receives no horizontal share");
            mark.set(true);
            frames.frame(Vec::new(), &mut show_frame);
            frames.frame(vec![horizontal()], &mut show_frame);
            let next = last.take().expect("the field takes the rest of the horizontal gesture");
            assert_eq!(next.modal, field_marks != (source == MouseWheelSource::Momentum), "{source:?}, field marks {field_marks}: {next:?}");
        }
    }
}

#[trial]
fn a_device_end_keeps_modal_marking_delegated_to_the_focused_fields_scroll_owner() {
    for (field_marks, horizontal, pinch) in [(true, false, false), (false, false, false), (true, true, false), (true, false, true)] {
        let text = Id::unique("device_end_text");
        let field = Cell::new(Id::NULL);
        let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
        let seen = RefCell::new(Seen::default());
        let mark = Cell::new(false);
        let last: Cell<Option<Wheel>> = Cell::new(None);
        let text_share: Cell<Option<Wheel>> = Cell::new(None);
        let mut show_frame = |ui: &mut Ui| {
            field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
            register(ui.ctx(), WheelTaker::new(field.get(), field_rect).horizontal(true).vertical(true).zoom(true).field(true));
            register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
            if let Some(share) = take_share(ui.ctx(), field.get()) {
                if mark.take() {
                    if horizontal {
                        assert!(share.scroll.x != 0.0 && share.scroll.y == 0.0, "{share:?}");
                    } else if pinch {
                        assert_eq!(share.scroll, Vec2::ZERO);
                        assert_ne!(share.zoom, 1.0);
                    } else {
                        assert_eq!(share.phase, WheelPhase::End);
                        assert_eq!(share.scroll, Vec2::ZERO);
                    }
                    craft_ui::runtime::wheel::mark_modal(ui.ctx(), if field_marks { field.get() } else { text });
                }
                last.set(Some(share));
            }
            if let Some(share) = take_share(ui.ctx(), text) {
                text_share.set(Some(share));
            }
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        pointer::click(&mut frames, text_rect.center(), &mut show_frame);
        frames.advance(GESTURE_GAP);
        frames.frame(vec![swipe(-30.0, TouchPhase::Start, MouseWheelSource::Trackpad)], &mut show_frame);
        let first = text_share.take().expect("the text inside the focused field takes the vertical wheel");
        assert!(!first.modal, "{first:?}");
        assert!(last.take().is_none(), "the field receives no vertical share");

        mark.set(true);
        if pinch {
            frames.frame(vec![Event::Zoom(1.1)], &mut show_frame);
            assert!(!mark.get(), "the field marks while handling its pinch share");
            let share = last.take().expect("the field receives the pinch share");
            assert!(!share.modal, "the mark comes after the share: {share:?}");
            assert!(text_share.take().is_none(), "the text receives no pinch share");
        }
        if horizontal {
            let motion = Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: Vec2::new(-30.0, 0.0),
                phase: TouchPhase::Move,
                modifiers: Modifiers { shift: true, ..Modifiers::NONE },
                source: MouseWheelSource::Trackpad,
            };
            frames.frame(vec![motion], &mut show_frame);
            assert!(!mark.get(), "the field marks while handling its horizontal share");
            let share = last.take().expect("the field receives the horizontal share");
            assert!(!share.modal, "the mark comes after the share: {share:?}");
            assert!(text_share.take().is_none(), "the text receives no horizontal share");
        }
        frames.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)], &mut show_frame);
        assert!(!mark.get(), "the mark is made while the field handles its share");
        let end = last.take().expect("the field receives the device end");
        assert_eq!(end.modal, horizontal || pinch, "horizontal {horizontal}, pinch {pinch}: {end:?}");

        for _ in 0..2 {
            frames.frame(vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Momentum)], &mut show_frame);
            let next = text_share.take().expect("the text takes the resumed swipe");
            assert_eq!(
                next.modal,
                horizontal || pinch || !field_marks,
                "field marks {field_marks}, horizontal {horizontal}, pinch {pinch}: {next:?}"
            );
            assert!(last.take().is_none(), "the field receives no vertical momentum share");
        }
    }
}

#[trial]
fn a_focused_fields_handoff_end_keeps_modal_marking_delegated_to_its_scroll_owner() {
    for field_marks in [true, false] {
        let panel = Id::unique("handoff_end_panel");
        let text = Id::unique("handoff_end_text");
        let field = Cell::new(Id::NULL);
        let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
        let panel_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
        let seen = RefCell::new(Seen::default());
        let end: Cell<Option<Wheel>> = Cell::new(None);
        let panel_share: Cell<Option<Wheel>> = Cell::new(None);
        let text_share: Cell<Option<Wheel>> = Cell::new(None);
        let mut show_frame = |ui: &mut Ui| {
            field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
            register(ui.ctx(), WheelTaker::new(panel, panel_rect).vertical(true).scrolls(true));
            register(ui.ctx(), WheelTaker::new(field.get(), field_rect).vertical(true).value(true).field(true));
            register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
            if let Some(share) = take_share(ui.ctx(), field.get()) {
                end.set(Some(share));
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), if field_marks { field.get() } else { text });
            }
            if let Some(share) = take_share(ui.ctx(), panel) {
                panel_share.set(Some(share));
            }
            if let Some(share) = take_share(ui.ctx(), text) {
                text_share.set(Some(share));
            }
        };
        let mut frames = Frames::new();
        frames.root(RootEnv::default().pointer_scoped_field_wheel(true));
        frames.idle(2, &mut show_frame);
        pointer::click(&mut frames, text_rect.center(), &mut show_frame);
        frames.advance(GESTURE_GAP);
        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        assert!(text_share.take().is_some(), "the text takes the field's vertical share");
        assert!(end.take().is_none(), "the field receives no vertical share");
        assert!(panel_share.take().is_none(), "the panel receives no vertical share");

        frames.frame(vec![pointer::moved(Pos2::new(300.0, 300.0)), pointer::wheel(-30.0)], &mut show_frame);
        let ended = end.take().expect("the field receives its handoff end");
        assert_eq!(ended.phase, WheelPhase::End);
        assert_eq!(ended.scroll, Vec2::ZERO);
        let handed = panel_share.take().expect("the panel takes the running gesture");
        assert!(!handed.modal, "the mark comes after the share: {handed:?}");
        assert!(text_share.take().is_none(), "the text receives no handoff share");

        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        let next = panel_share.take().expect("the panel takes the rest of the gesture");
        assert_eq!(next.modal, !field_marks, "field marks {field_marks}: {next:?}");
    }
}

#[trial]
fn a_focused_field_marks_a_pinch_delivered_with_a_device_end() {
    for phase in [TouchPhase::End, TouchPhase::Cancel] {
        let text = Id::unique("pinch_end_text");
        let field = Cell::new(Id::NULL);
        let field_rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0));
        let text_rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(100.0));
        let seen = RefCell::new(Seen::default());
        let last: Cell<Option<Wheel>> = Cell::new(None);
        let text_share: Cell<Option<Wheel>> = Cell::new(None);
        let mut show_frame = |ui: &mut Ui| {
            field.set(Probe::new(&seen).size(field_rect.size()).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).show(ui).id);
            register(ui.ctx(), WheelTaker::new(field.get(), field_rect).vertical(true).zoom(true).field(true));
            register(ui.ctx(), WheelTaker::new(text, text_rect).vertical(true).scrolls(true));
            if let Some(share) = take_share(ui.ctx(), field.get()) {
                last.set(Some(share));
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), field.get());
            }
            if let Some(share) = take_share(ui.ctx(), text) {
                text_share.set(Some(share));
            }
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        pointer::click(&mut frames, text_rect.center(), &mut show_frame);
        frames.advance(GESTURE_GAP);
        frames.frame(vec![swipe(-30.0, TouchPhase::Start, MouseWheelSource::Trackpad)], &mut show_frame);
        assert!(text_share.take().is_some(), "the text takes the field's vertical share");
        assert!(last.take().is_none(), "the field receives no vertical share");

        frames.frame(vec![Event::Zoom(1.1), swipe(0.0, phase, MouseWheelSource::Trackpad)], &mut show_frame);
        let end = last.take().expect("the field receives the pinch with the device end");
        assert_eq!(end.phase, if phase == TouchPhase::End { WheelPhase::End } else { WheelPhase::Cancel });
        assert_eq!(end.scroll, Vec2::ZERO);
        assert_ne!(end.zoom, 1.0);
        assert!(!end.modal, "the mark comes after the share: {end:?}");
        assert!(text_share.take().is_none(), "the text receives no pinch share");

        frames.frame(vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Momentum)], &mut show_frame);
        let next = text_share.take().expect("the text takes the resumed swipe");
        assert!(next.modal, "the field's pinch mark reaches the resumed swipe after {phase:?}: {next:?}");
        assert!(last.take().is_none(), "the field receives no vertical momentum share");
    }
}

/// An unread cancellation survives gesture close while its owner registers and is released when that owner leaves.
#[trial]
fn unread_claim_cancellations_follow_registered_owners() {
    for discarded in [false, true] {
        let canvas = Id::unique("discarded_claim_canvas");
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
        let registered = Cell::new(true);
        let consume = Cell::new(false);
        let claimed = Cell::new(false);
        let canceled = Cell::new(None);
        let mut show_frame = |ui: &mut Ui| {
            if registered.get() {
                register(ui.ctx(), WheelTaker::new(canvas, rect).vertical(true).scrolls(true));
                if take_share(ui.ctx(), canvas).is_some() {
                    let token = craft_ui::runtime::wheel::claim_token(ui.ctx(), canvas).expect("a claimable share");
                    craft_ui::runtime::wheel::claim(ui.ctx(), canvas, token, Vec2::ZERO);
                    claimed.set(true);
                }
                if consume.take() {
                    canceled.set(Some(craft_ui::runtime::wheel::claimed(ui.ctx(), canvas)));
                }
            }
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        frames.frame(vec![pointer::moved(rect.center())], &mut show_frame);
        frames.frame(vec![pointer::wheel(-30.0)], &mut show_frame);
        assert!(claimed.get(), "the owner claimed its share");
        frames.advance(GESTURE_GAP);
        registered.set(!discarded);
        frames.idle(2, &mut show_frame);
        registered.set(true);
        consume.set(true);
        frames.frame(Vec::new(), &mut show_frame);
        assert_eq!(canceled.get(), Some(!discarded), "discarded {discarded}: only a registered owner retains its cancellation");
    }
}

#[trial]
fn the_end_share_of_a_pressed_wheel_gesture_carries_a_key_tapped_before_the_press_in_its_pass() {
    let slider = Id::unique("press_held_slider");
    let rect = Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0));
    let end: Cell<Option<Wheel>> = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        register(ui.ctx(), WheelTaker::new(slider, rect).vertical(true).value(true));
        if let Some(share) = take_share(ui.ctx(), slider).filter(|share| share.phase == WheelPhase::End) {
            end.set(Some(share));
        }
    };
    let (on_slider, beside) = (Pos2::new(70.0, 60.0), Pos2::new(300.0, 300.0));
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    // Turns the wheel on the slider, then ends the gesture with a pass of `events` that holds a press.
    let pressed = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut Ui), events: Vec<Event>| {
        frames.frame(vec![pointer::moved(on_slider)], &mut *show_frame);
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        end.set(None);
        frames.frame(events, &mut *show_frame);
        let share = end.take().expect("the press ends the slider's gesture in its pass");
        frames.frame(vec![pointer::release(beside)], &mut *show_frame);
        frames.advance(GESTURE_GAP);
        frames.idle(2, &mut *show_frame);
        share
    };
    let tap = || [Event::ModifiersChanged(Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)];

    let plain = pressed(&mut frames, &mut show_frame, vec![pointer::press(beside)]);
    assert_eq!(plain.held, craft_keymap::Mods::NONE, "a plain press: {plain:?}");
    let before = pressed(&mut frames, &mut show_frame, tap().into_iter().chain([pointer::press(beside)]).collect());
    assert!(before.held.shift, "Shift tapped before the press was held during the gesture: {before:?}");
    let after = pressed(&mut frames, &mut show_frame, [pointer::press(beside)].into_iter().chain(tap()).collect());
    assert_eq!(after.held, craft_keymap::Mods::NONE, "Shift tapped after the press came after the gesture: {after:?}");
}

#[trial]
fn a_key_tapped_after_the_rotation_that_begins_a_gesture_is_held_during_it() {
    let canvas = Id::unique("rotate_held_canvas");
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let last: Cell<Option<Wheel>> = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        register(ui.ctx(), WheelTaker::new(canvas, rect).vertical(true).zoom(true));
        if let Some(share) = take_share(ui.ctx(), canvas) {
            last.set(Some(share));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(200.0, 200.0))], &mut show_frame);
    // A pass of `events` begins a gesture; the gap then ends it.
    let begun = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut Ui), events: Vec<Event>| {
        last.set(None);
        frames.frame(events, &mut *show_frame);
        let share = last.take().expect("the canvas takes the rotation");
        frames.advance(GESTURE_GAP);
        frames.idle(2, &mut *show_frame);
        share
    };
    let tap = || [Event::ModifiersChanged(Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)];

    let after = begun(&mut frames, &mut show_frame, [Event::Rotate(0.25)].into_iter().chain(tap()).collect());
    assert!(after.rotation != 0.0 && after.held.shift, "Shift tapped after the rotation was held during its gesture: {after:?}");
    let before = begun(&mut frames, &mut show_frame, tap().into_iter().chain([Event::Rotate(0.25)]).collect());
    assert!(before.rotation != 0.0 && !before.held.shift, "Shift tapped before the rotation came before the gesture: {before:?}");
}

#[trial]
fn the_end_share_of_a_pressed_wheel_gesture_carries_the_ctrl_of_a_folded_pinch_step_before_the_press() {
    // egui reports the Ctrl key as `ctrl` and `command` off macOS.
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let pinch_step = || wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 0.4), TouchPhase::Move, ctrl);
    let slider = Id::unique("folded_press_slider");
    let rect = Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0));
    let seen: Rc<Cell<Option<Wheel>>> = Rc::new(Cell::new(None));
    let end = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        register(ui.ctx(), WheelTaker::new(slider, rect).vertical(true).value(true));
        if let Some(share) = take_share(ui.ctx(), slider).filter(|share| share.phase == WheelPhase::End) {
            end.set(Some(share));
        }
    });
    fixture.os(Os::Windows);
    fixture.settle();
    let (on_slider, beside) = (Pos2::new(70.0, 60.0), Pos2::new(300.0, 300.0));
    // Turns the wheel on the slider, then ends the gesture with a pass of `events` that holds a press.
    let pressed = |fixture: &mut Fixture, events: Vec<Event>| {
        fixture.frame(vec![pointer::moved(on_slider)]);
        fixture.frame(vec![pointer::wheel(-30.0)]);
        seen.set(None);
        fixture.frame(events);
        let share = seen.take().expect("the press ends the slider's gesture in its pass");
        fixture.frame(vec![pointer::release(beside)]);
        fixture.advance(1.0);
        fixture.idle(2);
        share
    };

    let before = pressed(&mut fixture, vec![pinch_step(), pointer::press(beside)]);
    assert!(before.held.cmd || before.held.ctrl, "the Ctrl of a pinch step before the press was held during the gesture: {before:?}");
    let after = pressed(&mut fixture, vec![pointer::press(beside), pinch_step()]);
    assert_eq!(after.held, craft_keymap::Mods::NONE, "a pinch step after the press came after the gesture: {after:?}");
}

#[trial]
fn the_end_share_of_a_pressed_wheel_gesture_is_marked_by_a_wheel_a_modal_held_before_the_press() {
    let slider = Id::unique("modal_press_slider");
    let rect = Rect::from_min_size(Pos2::new(50.0, 50.0), Vec2::new(100.0, 20.0));
    let open = Cell::new(false);
    let end: Cell<Option<Wheel>> = Cell::new(None);
    let mut show_frame = |ui: &mut Ui| {
        if open.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            WheelModal { common: Common::new(), props }.id_salt("press_wheel_modal").show(ui, |_, _| {});
        }
        register(ui.ctx(), WheelTaker::new(slider, rect).vertical(true).value(true));
        if let Some(share) = take_share(ui.ctx(), slider).filter(|share| share.phase == WheelPhase::End) {
            end.set(Some(share));
        }
    };
    let (on_slider, beside) = (Pos2::new(70.0, 60.0), Pos2::new(300.0, 300.0));
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    // Turns the wheel on the slider, opens a modal during the gesture, then ends the gesture with a pass of `events`
    // that holds a press.
    let pressed = |frames: &mut Frames, show_frame: &mut dyn FnMut(&mut Ui), events: Vec<Event>| {
        frames.frame(vec![pointer::moved(on_slider)], &mut *show_frame);
        frames.frame(vec![pointer::wheel(-30.0)], &mut *show_frame);
        open.set(true);
        frames.idle(2, &mut *show_frame);
        end.set(None);
        frames.frame(events, &mut *show_frame);
        let share = end.take().expect("the press ends the slider's gesture in its pass");
        frames.frame(vec![pointer::release(beside)], &mut *show_frame);
        open.set(false);
        frames.advance(2.0 * GESTURE_GAP);
        frames.idle(2, &mut *show_frame);
        share
    };

    let plain = pressed(&mut frames, &mut show_frame, vec![pointer::press(beside)]);
    assert!(!plain.modal, "a press with no wheel in its pass: {plain:?}");
    let before = pressed(&mut frames, &mut show_frame, vec![pointer::wheel(-30.0), pointer::press(beside)]);
    assert!(before.modal, "a wheel the modal held before the press arrived during the gesture: {before:?}");
    let after = pressed(&mut frames, &mut show_frame, vec![pointer::press(beside), pointer::wheel(-30.0)]);
    assert!(!after.modal, "a wheel the modal held after the press came after the gesture: {after:?}");
}

/// What the view under the pointer took over one step: the summed scroll, the product of the zooms and the number of
/// shares, with the lines the line shares carry.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Took {
    scroll: Vec2,
    lines: Vec2,
    zoom: f32,
    shares: usize,
}

/// One step of the wheel-speed trial in `viewport`: a frame with `events` that runs two passes, then a frame with no
/// input, as an app's tick between OS frames runs one. Returns what the view took over both frames.
fn speed_step(
    frames: &mut Frames,
    viewport: ViewportId,
    events: Vec<Event>,
    show: &mut dyn FnMut(&mut egui::Ui),
    rerun: &Cell<bool>,
    seen: &RefCell<Vec<Wheel>>,
) -> Took {
    seen.borrow_mut().clear();
    rerun.set(true);
    let passes = frames.frame_in_viewport(viewport, events, &mut *show);
    rerun.set(false);
    assert_eq!(passes, 2, "the wheel frame runs a second pass, which gets none of the frame's events");
    frames.frame_in_viewport(viewport, Vec::new(), &mut *show);
    let shares = std::mem::take(&mut *seen.borrow_mut());
    Took {
        scroll: shares.iter().fold(Vec2::ZERO, |sum, share| sum + share.scroll),
        lines: shares.iter().fold(Vec2::ZERO, |sum, share| sum + share.lines),
        zoom: shares.iter().map(|share| share.zoom).product(),
        shares: shares.len(),
    }
}

/// The wheel-speed trial's steps on `os` with the user's wheel speed `speed`: a line notch, a point delta, a zoom
/// notch (Ctrl+wheel, Cmd+wheel on macOS) in the main window, then a point delta in a second window.
fn speed_steps(os: Os, speed: WheelSpeed) -> [Took; 4] {
    let view = Id::unique("wheel_speed_view");
    let seen = RefCell::new(Vec::new());
    let rerun = Cell::new(false);
    let mut show = |ui: &mut egui::Ui| {
        register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).vertical(true).zoom(true));
        let share = take_share(ui.ctx(), view);
        seen.borrow_mut().extend(share);
        if rerun.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the wheel frame runs twice");
        }
    };
    let at = Pos2::new(200.0, 150.0);
    let mut frames = Frames::new();
    craft_ui::testing::windows::set_os(&frames.ctx, os);
    frames.root(RootEnv::default().wheel_speed(speed));
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(at)], &mut show);
    let zoom_mods = craft_keymap::Mods::CMD.to_egui(os);
    let zoom_notch = wheel_event(MouseWheelUnit::Line, Vec2::new(0.0, 1.0), TouchPhase::Move, zoom_mods);
    let root = ViewportId::ROOT;
    let line = speed_step(&mut frames, root, vec![pointer::wheel_lines(-1.0)], &mut show, &rerun, &seen);
    let point = speed_step(&mut frames, root, vec![pointer::wheel(-30.0)], &mut show, &rerun, &seen);
    let zoom = speed_step(&mut frames, root, vec![zoom_notch], &mut show, &rerun, &seen);
    let second = ViewportId::from_hash_of("wheel speed second window");
    frames.frame_in_viewport(second, vec![pointer::moved(at)], &mut show);
    frames.frame_in_viewport(second, Vec::new(), &mut show);
    let secondary = speed_step(&mut frames, second, vec![pointer::wheel(-30.0)], &mut show, &rerun, &seen);
    [line, point, zoom, secondary]
}

/// SG-31: the runtime multiplies each wheel delta by the user's `WheelSpeed` in the raw-input step, `line` for notches
/// and `point` for touchpad deltas, in every window. A frame's events reach only its first pass, so a delta is scaled
/// once however many passes the frame runs and whatever frames follow it. A Ctrl+wheel (Cmd+wheel) zooms by the
/// device's notch: its distance does not follow the speed.
#[trial]
fn the_users_wheel_speed_scales_each_delta_once_and_leaves_zoom_alone() {
    let speed = WheelSpeed::new(3.0, 2.0);
    let close = |a: Vec2, b: Vec2| (a - b).length() < 1e-3;
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let [line, point, zoom, secondary] = speed_steps(os, WheelSpeed::default());
        let [fast_line, fast_point, fast_zoom, fast_secondary] = speed_steps(os, speed);
        for (name, took) in [("line", fast_line), ("point", fast_point), ("zoom", fast_zoom), ("second window", fast_secondary)] {
            assert_eq!(took.shares, 1, "{os:?} {name}: one share over the frame's two passes and the frame after: {took:?}");
        }
        assert!(
            line.scroll.y != 0.0 && close(fast_line.scroll, line.scroll * speed.line),
            "{os:?}: a notch scrolls `line` times as far: {fast_line:?} against {line:?}"
        );
        assert!(
            line.lines.y == -1.0 && fast_line.lines == line.lines,
            "{os:?}: a notch carries the device's one line at any speed: {fast_line:?} against {line:?}"
        );
        assert!(
            point.scroll.y != 0.0 && close(fast_point.scroll, point.scroll * speed.point),
            "{os:?}: a point delta scrolls `point` times as far: {fast_point:?} against {point:?}"
        );
        assert!(
            zoom.zoom != 1.0 && (fast_zoom.zoom - zoom.zoom).abs() < 1e-4,
            "{os:?}: a zoom notch zooms as far at any speed: {fast_zoom:?} against {zoom:?}"
        );
        assert!(close(fast_zoom.scroll, Vec2::ZERO), "{os:?}: a zoom notch scrolls nothing: {fast_zoom:?}");
        assert!(
            secondary.scroll.y != 0.0 && close(fast_secondary.scroll, secondary.scroll * speed.point),
            "{os:?}: a second window's delta is scaled too: {fast_secondary:?} against {secondary:?}"
        );
    }
}

/// The points of one wheel line for the takers below.
const NOTCH: f32 = 25.0;

/// A wheel taker that reads its share each pass, eases the share's line scroll as a canvas eases its line pan, and
/// marks its gesture moved when asked: the `Pointer` methods, called as a component calls them. Each pass logs the
/// share it took and the step its ease paid.
#[derive(craft_ui::contract::Component)]
struct Easer<'a> {
    #[common]
    common: Common,
    mark: bool,
    passes: &'a RefCell<Vec<(Option<Wheel>, Vec2)>>,
}

impl Component for Easer<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EaserStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(200.0, 120.0))
    }

    /// A press, so that it can hold the wheel.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::DRAG
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let share = cx.take_wheel();
        if self.mark {
            cx.mark_wheel_moved();
        }
        let pan = share.filter(|share| share.unit == WheelUnit::Line).map_or(Vec2::ZERO, |share| share.scroll);
        let step = cx.ease_wheel(pan);
        self.passes.borrow_mut().push((share, step));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A value control that steps once per notch, and logs the wheel it took as it reads it.
#[derive(craft_ui::contract::Component)]
struct Stepper<'a> {
    #[common]
    common: Common,
    took: &'a RefCell<Vec<Wheel>>,
}

impl Component for Stepper<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StepperStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(200.0, 120.0))
    }

    /// A press, so that it can hold the wheel.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::DRAG
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.took.borrow_mut().extend(cx.take_value_wheel());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A scroll of `dy` points from `source` in device phase `phase`.
fn swipe(dy: f32, phase: TouchPhase, source: MouseWheelSource) -> Event {
    Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, dy), phase, modifiers: Modifiers::NONE, source }
}

/// The shares logged since the last call.
fn shares(log: &RefCell<Vec<(Option<Wheel>, Vec2)>>) -> Vec<Wheel> {
    log.borrow_mut().drain(..).filter_map(|(share, _)| share).collect()
}

/// Two frames with no events, through the trial's own frame runner.
fn idle(frames: &mut Frames, wheel: &mut impl FnMut(&mut Frames, Vec<Event>) -> Vec<Wheel>) {
    for _ in 0..2 {
        wheel(frames, Vec::new());
    }
}

/// The steps logged since the last call, one per pass.
fn steps(log: &RefCell<Vec<(Option<Wheel>, Vec2)>>) -> Vec<Vec2> {
    log.borrow_mut().drain(..).map(|(_, step)| step).collect()
}

#[trial]
fn a_wheel_gesture_keeps_its_gathered_scroll_across_a_momentum_run_and_starts_again_on_a_new_gesture() {
    let (seen, other) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (mark, mark_other, rerun) = (Cell::new(false), Cell::new(false), Cell::new(false));
    let at = Cell::new(Pos2::ZERO);
    let mut show_frame = |ui: &mut egui::Ui| {
        if rerun.take() {
            ui.ctx().request_discard("the trial reruns the pass");
        }
        ui.horizontal(|ui| {
            let owner = Easer { common: Common::new(), mark: mark.get(), passes: &seen }.id_salt("owner").show(ui);
            let beside = Easer { common: Common::new(), mark: mark_other.get(), passes: &other }.id_salt("beside").show(ui);
            for view in [&owner, &beside] {
                register(ui.ctx(), WheelTaker::new(view.id, view.rect).vertical(true).notch(WheelNotch::Points(NOTCH)));
            }
            at.set(owner.rect.center());
        });
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(at.get())], &mut show_frame);
    let mut wheel = |frames: &mut Frames, events: Vec<Event>| -> Vec<Wheel> {
        frames.frame(events, &mut show_frame);
        shares(&other);
        shares(&seen)
    };
    wheel(&mut frames, Vec::new());

    // A line is the owner's notch in points, and the first share of a gesture gathers itself. The frame runs a second
    // pass, which has no input and gathers nothing again.
    rerun.set(true);
    let first = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)]);
    assert_eq!(first.len(), 1, "one share, in the first pass: {first:?}");
    let one = first[0];
    assert_eq!(one.scroll.y.abs(), NOTCH, "a line is the owner's notch: {one:?}");
    assert_eq!((one.gathered, one.moved), (one.scroll, false), "a gesture's first share gathers itself: {one:?}");

    // Later shares gather on; another taker's mark leaves the gesture alone, the owner's marks it.
    mark_other.set(true);
    let two = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)])[0];
    mark_other.set(false);
    mark.set(true);
    let three = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)])[0];
    mark.set(false);
    let four = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)])[0];
    assert_eq!(two.gathered, one.scroll + two.scroll, "the gesture gathers in its owner's points: {two:?}");
    assert_eq!(three.gathered, two.gathered + three.scroll);
    assert!(!two.moved && !three.moved, "another taker's mark is not the owner's: {three:?}");
    assert!(four.moved && four.gathered == three.gathered + four.scroll, "the owner's mark holds for the gesture: {four:?}");

    // The gap starts a new gesture.
    frames.advance(GESTURE_GAP);
    idle(&mut frames, &mut wheel);
    let five = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)])[0];
    assert_eq!((five.gathered, five.moved), (five.scroll, false), "a new gesture after the gap starts again: {five:?}");

    // So does a press, well within the gap.
    mark.set(true);
    wheel(&mut frames, vec![pointer::wheel_lines(-1.0)]);
    mark.set(false);
    wheel(&mut frames, vec![pointer::press(at.get())]);
    wheel(&mut frames, vec![pointer::release(at.get())]);
    let six = wheel(&mut frames, vec![pointer::wheel_lines(-1.0)])[0];
    assert_eq!((six.gathered, six.moved), (six.scroll, false), "a press starts a new gesture: {six:?}");

    // A momentum run right after its swipe's device end goes on with the swipe's gathered scroll and mark.
    frames.advance(GESTURE_GAP);
    idle(&mut frames, &mut wheel);
    wheel(&mut frames, vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    mark.set(true);
    wheel(&mut frames, vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    mark.set(false);
    wheel(&mut frames, vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)]);
    let run = wheel(&mut frames, vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Momentum)]);
    assert!(run.first().is_some_and(|share| share.gathered.y == -30.0 && share.moved), "the momentum run continues its swipe: {run:?}");

    // A momentum run that comes after the gap is a gesture of its own.
    frames.advance(GESTURE_GAP);
    idle(&mut frames, &mut wheel);
    wheel(&mut frames, vec![swipe(-10.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    wheel(&mut frames, vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)]);
    frames.advance(GESTURE_GAP);
    let late = wheel(&mut frames, vec![swipe(-10.0, TouchPhase::Move, MouseWheelSource::Momentum)]);
    assert!(late.first().is_some_and(|share| share.gathered == share.scroll && !share.moved), "a late momentum run starts again: {late:?}");
}

/// The motion a view still owes keeps paying when a tick after the release goes to the view under the pointer.
#[trial]
fn the_press_owner_keeps_easing_after_the_wheel_leaves_it() {
    let (seen, other) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let at = Cell::new((Pos2::ZERO, Pos2::ZERO));
    let mut show_frame = |ui: &mut Ui| {
        ui.horizontal(|ui| {
            let owner = Easer { common: Common::new(), mark: false, passes: &seen }.id_salt("held").show(ui);
            let beside = Easer { common: Common::new(), mark: false, passes: &other }.id_salt("beside").show(ui);
            for view in [&owner, &beside] {
                register(ui.ctx(), WheelTaker::new(view.id, view.rect).vertical(true).notch(WheelNotch::Points(NOTCH)));
            }
            at.set((owner.rect.center(), beside.rect.center()));
        });
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let (on, beside) = at.get();
    for event in [pointer::moved(on), pointer::press(on), pointer::moved(beside), pointer::wheel_lines(-4.0), pointer::release(beside)] {
        frames.frame(vec![event], &mut show_frame);
    }
    seen.borrow_mut().clear();
    other.borrow_mut().clear();
    frames.frame(vec![pointer::wheel_lines(-1.0)], &mut show_frame);
    let (held, panel) = (seen.take(), other.take());
    assert!(held.iter().all(|(share, _)| share.is_none()), "the released view takes no more of the wheel: {held:?}");
    assert!(held.iter().any(|(_, step)| step.y < 0.0), "the released view pays what it owes: {held:?}");
    assert!(panel.iter().any(|(_, step)| step.y < 0.0), "the view under the pointer scrolls: {panel:?}");
}

#[trial]
fn direct_precise_input_cancels_only_older_motion_on_its_axis() {
    let seen = RefCell::new(Vec::new());
    let rerun = Cell::new(false);
    let at = Cell::new(Pos2::ZERO);
    let mut show_frame = |ui: &mut egui::Ui| {
        if rerun.take() {
            ui.ctx().request_discard("the trial reruns the pass");
        }
        let view = Easer { common: Common::new(), mark: false, passes: &seen }.id_salt("eased").show(ui);
        register(ui.ctx(), WheelTaker::new(view.id, view.rect).horizontal(true).vertical(true).notch(WheelNotch::Points(NOTCH)));
        at.set(view.rect.center());
    };
    let line = |dx: f32, dy: f32| Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: Vec2::new(dx, dy),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: MouseWheelSource::Wheel,
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(at.get())], &mut show_frame);
    steps(&seen);

    // A diagonal notch owes motion on both axes; the pass that fed it pays a first part, a second pass of the same
    // frame pays nothing, and the next frame pays more.
    rerun.set(true);
    let passes = frames.frame(vec![line(-1.0, -1.0)], &mut show_frame);
    let fed = steps(&seen);
    assert_eq!((passes, fed.len()), (2, 2), "the frame ran two passes: {fed:?}");
    assert!(fed[0].x < 0.0 && fed[0].y < 0.0 && fed[0].y > -NOTCH, "the notch pays part at once on both axes: {fed:?}");
    assert_eq!(fed[1], Vec2::ZERO, "a second pass of the frame pays nothing");
    let mut step = |frames: &mut Frames, events: Vec<Event>| -> Vec2 {
        frames.frame(events, &mut show_frame);
        steps(&seen).first().copied().unwrap_or(Vec2::ZERO)
    };
    let tail = step(&mut frames, Vec::new());
    assert!(tail.x < 0.0 && tail.y < 0.0, "the owed motion keeps paying: {tail:?}");

    // A trackpad scroll on y drops y's owed tail and only y's: x's keeps paying.
    let cut = step(&mut frames, vec![swipe(-3.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    assert!(cut.x < 0.0 && cut.y == 0.0, "the point scroll stops the y tail and leaves the x tail: {cut:?}");
    let after = step(&mut frames, Vec::new());
    assert!(after.x < 0.0 && after.y == 0.0, "the y tail stays gone: {after:?}");

    // Motion fed after the point scroll is newer than it, and pays.
    let again = step(&mut frames, vec![line(0.0, -1.0)]);
    assert!(again.y < 0.0, "a later notch eases again: {again:?}");

    // A press drops every ease.
    assert_eq!(step(&mut frames, vec![pointer::press(at.get())]), Vec2::ZERO, "a press stops the owed motion");
    assert_eq!(step(&mut frames, vec![pointer::release(at.get())]), Vec2::ZERO);
}

#[trial]
fn a_finger_scroll_keeps_the_modifiers_it_began_with_to_its_end_and_through_its_momentum() {
    // egui reports ⌘ as `mac_cmd` and `command` on macOS, and the Ctrl key as `ctrl` and `command` elsewhere.
    let cmd = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const SCROLLS: (bool, bool) = (true, false);
    const ZOOMS: (bool, bool) = (false, true);
    // macOS reports the fingers and the momentum run after them; Wayland reports the fingers' phases with no source.
    for (os, key, fingers) in [(Os::Mac, cmd, MouseWheelSource::Trackpad), (Os::Linux, ctrl, MouseWheelSource::Unknown)] {
        let region = Id::unique("held_region");
        let view = Id::unique("held_view");
        let seen: Rc<RefCell<Vec<(Id, Wheel)>>> = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let ctx = ui.ctx();
            register(ctx, WheelTaker::new(region, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))).vertical(true).scrolls(true));
            // A view that takes only the zoom share, as a zoomable preview inside a scrolling page does.
            let zooms = WheelTaker::for_sense(view, Rect::from_min_size(Pos2::new(100.0, 75.0), Vec2::new(200.0, 150.0)), Sense::WHEEL_ZOOM);
            register(ctx, zooms.expect("WHEEL_ZOOM registers a wheel taker"));
            for id in [region, view] {
                if let Some(share) = take_share(ctx, id) {
                    log.borrow_mut().push((id, share));
                }
            }
        });
        fixture.os(os);
        fixture.settle();
        fixture.frame(vec![pointer::moved(Pos2::new(200.0, 150.0))]);
        seen.borrow_mut().clear();
        // Whether a frame of `events` scrolled the region, and whether it zoomed the view.
        let step = |fixture: &mut Fixture, events: Vec<Event>| -> (bool, bool) {
            fixture.frame(events);
            let shares = std::mem::take(&mut *seen.borrow_mut());
            let scrolled = shares.iter().any(|(id, share)| *id == region && share.scroll != Vec2::ZERO);
            let zoomed = shares.iter().any(|(id, share)| *id == view && share.zoom != 1.0);
            (scrolled, zoomed)
        };
        let finger = |phase: TouchPhase, dy: f32, modifiers: Modifiers| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase,
            modifiers,
            source: fingers,
        };
        let momentum = |phase: TouchPhase, dy: f32, modifiers: Modifiers| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase,
            modifiers,
            source: MouseWheelSource::Momentum,
        };
        let notch = |modifiers: Modifiers| Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, -1.0),
            phase: TouchPhase::Move,
            modifiers,
            source: if os == Os::Mac { MouseWheelSource::Wheel } else { MouseWheelSource::Unknown },
        };
        let mac = os == Os::Mac;

        // A plain flick, then the zoom key pressed while its momentum runs: the momentum scrolls to its end.
        if mac {
            assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, Modifiers::NONE)]), SCROLLS, "a plain swipe scrolls");
            assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Move, -10.0, Modifiers::NONE)]), SCROLLS);
            step(&mut fixture, vec![finger(TouchPhase::End, 0.0, Modifiers::NONE)]);
            assert_eq!(step(&mut fixture, vec![momentum(TouchPhase::Start, -8.0, Modifiers::NONE)]), SCROLLS, "its momentum scrolls");
            fixture.hold(key);
            for _ in 0..3 {
                assert_eq!(step(&mut fixture, vec![momentum(TouchPhase::Move, -6.0, key)]), SCROLLS, "⌘ pressed during the momentum: it scrolls on");
            }
            assert!(!step(&mut fixture, vec![momentum(TouchPhase::End, 0.0, key)]).1, "its end zooms nothing");
            fixture.hold(Modifiers::NONE);
            fixture.advance(GESTURE_GAP);
        }

        // The zoom key pressed while the fingers still move: the swipe stays a scroll; a pinch during it still zooms.
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, Modifiers::NONE)]), SCROLLS, "{os:?}: a plain swipe scrolls");
        fixture.hold(key);
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Move, -10.0, key)]), SCROLLS, "{os:?}: the key pressed mid-swipe: it scrolls on");
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Move, -10.0, key)]), SCROLLS, "{os:?}");
        assert!(step(&mut fixture, vec![Event::Zoom(1.1)]).1, "{os:?}: a pinch zooms whatever the swipe holds");
        assert!(!step(&mut fixture, vec![finger(TouchPhase::End, 0.0, key)]).1, "{os:?}: its end zooms nothing");

        // The key held before the fingers land: the swipe zooms throughout, after the key's release and through its
        // momentum too. The next swipe reads the keys afresh, also one that lands while the momentum runs.
        fixture.advance(GESTURE_GAP);
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, key)]), ZOOMS, "{os:?}: a swipe begun with the key held zooms");
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Move, -10.0, key)]), ZOOMS, "{os:?}");
        fixture.hold(Modifiers::NONE);
        assert_eq!(
            step(&mut fixture, vec![finger(TouchPhase::Move, -10.0, Modifiers::NONE)]),
            ZOOMS,
            "{os:?}: the key released mid-swipe: it zooms on"
        );
        step(&mut fixture, vec![finger(TouchPhase::End, 0.0, Modifiers::NONE)]);
        if mac {
            assert_eq!(step(&mut fixture, vec![momentum(TouchPhase::Start, -8.0, Modifiers::NONE)]), ZOOMS, "its momentum zooms on");
            assert_eq!(step(&mut fixture, vec![momentum(TouchPhase::Move, -6.0, Modifiers::NONE)]), ZOOMS);
            step(&mut fixture, vec![momentum(TouchPhase::End, 0.0, Modifiers::NONE)]);
        }
        assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, Modifiers::NONE)]), SCROLLS, "{os:?}: the next swipe reads its own keys");
        step(&mut fixture, vec![finger(TouchPhase::End, 0.0, Modifiers::NONE)]);
        if mac {
            step(&mut fixture, vec![momentum(TouchPhase::Start, -8.0, Modifiers::NONE)]);
            fixture.hold(key);
            step(&mut fixture, vec![momentum(TouchPhase::End, 0.0, key)]);
            assert_eq!(step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, key)]), ZOOMS, "fingers that land on the momentum with ⌘ held zoom");
            fixture.hold(Modifiers::NONE);
            step(&mut fixture, vec![finger(TouchPhase::End, 0.0, Modifiers::NONE)]);
        }

        // The window loses focus while the fingers move, as with Cmd+Space: the scroll goes on as what it was.
        let on = |mods: Modifiers| if mac { momentum(TouchPhase::Start, -6.0, mods) } else { finger(TouchPhase::Move, -6.0, mods) };
        for (began, pressed, goes_on) in [(Modifiers::NONE, key, SCROLLS), (key, Modifiers::NONE, ZOOMS)] {
            fixture.advance(GESTURE_GAP);
            fixture.hold(began);
            let start = step(&mut fixture, vec![finger(TouchPhase::Start, -10.0, began)]);
            fixture.hold(pressed);
            let blurred = step(&mut fixture, vec![pointer::window_blurred(), finger(TouchPhase::Move, -10.0, pressed)]);
            let back = step(&mut fixture, vec![Event::WindowFocused(true), pointer::moved(Pos2::new(200.0, 150.0)), on(pressed)]);
            assert_eq!((start, blurred, back), (goes_on, goes_on, goes_on), "{os:?}: a scroll the window loses focus in, begun with {began:?}");
        }

        // A wheel reports no phases: each notch counts with the keys held at it, one notch after another.
        fixture.advance(GESTURE_GAP);
        let keys = if mac { vec![cmd, Modifiers::CTRL] } else { vec![ctrl] };
        for held in keys {
            assert_eq!(step(&mut fixture, vec![notch(Modifiers::NONE)]), SCROLLS, "{os:?}: a plain notch scrolls");
            assert_eq!(step(&mut fixture, vec![notch(held)]), ZOOMS, "{os:?}: a notch with {held:?} zooms");
            assert_eq!(step(&mut fixture, vec![notch(Modifiers::NONE)]), SCROLLS, "{os:?}: the next plain notch scrolls");
        }
    }
}

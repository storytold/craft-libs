//! The input filter's click recording: a component that records clicks takes the window's button presses for itself.

use craft_behavior::PointerEvent;
use craft_keymap::{Button, Key as ChordKey};
use craft_ui::runtime::pointer::{record_clicks, take_recorded_clicks, with_pass_pointer};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Ui};
use std::cell::{Cell, RefCell};

/// While a component records clicks, a modified press over the window reaches it with the key held and never reaches
/// the window; a plain primary press it lets through reaches both; once it stops asking, presses are the window's
/// again. Guards production's recorder rules (a Shift-click over OK records and does not press OK, a plain click goes on
/// to the control under it) at the mechanism every recorder uses.
#[trial]
fn a_recording_component_takes_the_windows_button_presses_and_lets_a_plain_click_through() {
    let mut frames = Frames::new();
    let at = Pos2::new(100.0, 100.0);
    let owner = egui::Id::unique("click recorder");
    let recording = Cell::new(true);
    let window_presses = Cell::new(0usize);
    let recorded = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        recorded.borrow_mut().extend(take_recorded_clicks(&ctx, owner));
        with_pass_pointer(&ctx, |pass| {
            window_presses.set(window_presses.get() + pass.events.iter().filter(|e| matches!(e, PointerEvent::Pressed { .. })).count());
        });
        if recording.get() {
            record_clicks(&ctx, owner, true);
        }
    };
    let button = |button, pressed, modifiers| Event::PointerButton { pos: at, button, pressed, modifiers };
    frames.frame(vec![pointer::moved(at)], &mut show);
    frames.frame(
        vec![
            key_press(Key::K, Modifiers::NONE),
            button(egui::PointerButton::Middle, true, Modifiers::SHIFT),
            button(egui::PointerButton::Middle, false, Modifiers::SHIFT),
            key_release(Key::K, Modifiers::NONE),
        ],
        &mut show,
    );
    frames.idle(1, &mut show);
    {
        let recorded = recorded.borrow();
        assert_eq!(recorded.len(), 1, "{recorded:?}");
        assert!(recorded[0].button == Button::Middle && recorded[0].mods.shift && recorded[0].held == [ChordKey::K] && !recorded[0].passed_on);
    }
    assert_eq!(window_presses.get(), 0, "the window never saw the recorded press");

    frames.frame(
        vec![button(egui::PointerButton::Primary, true, Modifiers::NONE), button(egui::PointerButton::Primary, false, Modifiers::NONE)],
        &mut show,
    );
    frames.idle(1, &mut show);
    assert!(recorded.borrow().last().is_some_and(|click| click.passed_on), "the plain click is reported as passed on");
    assert_eq!(window_presses.get(), 1, "the plain click reached the window");

    recording.set(false);
    frames.idle(1, &mut show);
    let before = recorded.borrow().len();
    frames.frame(
        vec![button(egui::PointerButton::Secondary, true, Modifiers::SHIFT), button(egui::PointerButton::Secondary, false, Modifiers::SHIFT)],
        &mut show,
    );
    frames.idle(1, &mut show);
    assert_eq!(recorded.borrow().len(), before, "nothing is recorded once the component stops asking");
    assert_eq!(window_presses.get(), 2, "the press is the window's again");
}

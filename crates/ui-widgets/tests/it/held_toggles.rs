//! A control that flips back and forth, with its key held: it flips at the press and leaves the auto-repeats out, so it
//! does not flicker and end up as it was. A button that runs something keeps running it.

use craft_behavior::{NavShape, Roving};
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::choice::{Checkbox, Switch};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::layout_components::Row;
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::Initial;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::Cell;
use std::rc::Rc;

/// Focuses the first control of `fixture`, then holds `key` through three repeats over two frames: marked ones, or as a
/// desktop window sends them, presses with no release between them and no repeat mark.
fn hold(fixture: &mut Fixture, key: Key, marked: bool) {
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    let repeat = if marked { key_repeat(key, Modifiers::NONE) } else { key_press(key, Modifiers::NONE) };
    fixture.frame(vec![key_press(key, Modifiers::NONE)]);
    fixture.frame(vec![repeat.clone()]).frame(vec![repeat.clone(), repeat]).idle(2);
}

/// `show`'s control flips once while Space is held, and again at the next press.
fn assert_flips_once(name: &str, show: fn(&mut Ui, &mut bool)) {
    for marked in [true, false] {
        let flips = Rc::new(Cell::new(0));
        let (seen, mut on) = (Rc::clone(&flips), false);
        let mut fixture = Fixture::new(move |ui| {
            let before = on;
            show(ui, &mut on);
            seen.set(seen.get() + usize::from(on != before));
        });
        hold(&mut fixture, Key::Space, marked);
        assert_eq!(flips.get(), 1, "{name} flips once while Space is held, repeats marked: {marked}");
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]);
        fixture.key(Key::Space, Modifiers::NONE).idle(2);
        assert_eq!(flips.get(), 2, "{name} flips again at the next press");
    }
}

#[trial]
fn a_held_space_flips_a_two_state_control_once() {
    assert_flips_once("a check box", |ui, on| {
        let _ = Checkbox::new(Bind::bound(on)).label("Overprint").show(ui);
    });
    assert_flips_once("a switch", |ui, on| {
        let _ = Switch::new(Bind::bound(on)).label("Overprint").show(ui);
    });
    assert_flips_once("a toggle button", |ui, on| {
        let _ = ToggleButton::new("Bold", Bind::bound(on)).show(ui);
    });
    assert_flips_once("a toggle button of a roving row", |ui, on| {
        Row::new().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
            let _ = ToggleButton::new("Bold", Bind::bound(on)).show(ui);
        });
    });
}

/// A popover that leaves the focus on its opener opens at the press of Space and stays open through a repeat; the next
/// press closes it.
#[trial]
fn a_held_space_opens_a_popover_that_leaves_focus_on_its_opener_once() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Group").show(ui);
        Popover::new("Groups", Bind::kept())
            .initial_focus(Initial::Keep)
            .overlay(|mut overlay| {
                overlay.focus = overlay.focus.trap(false);
                overlay.dismiss = overlay.dismiss.focus_left(false);
                overlay.opened_by(&opener, Trigger::Click)
            })
            .show(ui, |ui, _| {
                Button::new("Portraits").show(ui);
            });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).idle(2);
    assert!(fixture.by_label("Portraits").is_some(), "the press opens the popover");
    fixture.frame(vec![key_repeat(Key::Space, Modifiers::NONE)]).settle();
    assert!(fixture.by_label("Portraits").is_some(), "a repeat leaves the popover open");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]);
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(fixture.by_label("Portraits").is_none(), "the next press closes it");
}

#[trial]
fn a_held_key_keeps_running_a_plain_button() {
    let clicks = Rc::new(Cell::new(0));
    let seen = Rc::clone(&clicks);
    let mut fixture = Fixture::new(move |ui| {
        if Button::new("Nudge").show(ui).clicked() {
            seen.set(seen.get() + 1);
        }
    });
    hold(&mut fixture, Key::Space, true);
    assert!(clicks.get() > 1, "the repeats run the button again: {}", clicks.get());
}

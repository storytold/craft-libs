//! Up and Down in a Levels layer's Properties fields add one step to the value as it is, Shift ten steps, instead of
//! going to the next multiple first; the Levels dialog's fields keep stepping to the next multiple
//! (storytold/photocraft#25720).

use craft_imaging::ui::adjust::{AdjustContext, Levels, LevelsPanel, ToneChannels, ToneSpace};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const UP: (Key, Modifiers) = (Key::ArrowUp, Modifiers::NONE);
const PAGE_UP: (Key, Modifiers) = (Key::PageUp, Modifiers::NONE);
const SHIFT_UP: (Key, Modifiers) = (Key::ArrowUp, Modifiers::SHIFT);
const SHIFT_DOWN: (Key, Modifiers) = (Key::ArrowDown, Modifiers::SHIFT);

/// The shown channel's levels after `presses` in the field named `field` of a Levels panel in `context`, every channel
/// starting at `start`.
fn after(context: AdjustContext, start: Levels, field: &str, presses: &[(Key, Modifiers)]) -> Levels {
    let state = Rc::new(RefCell::new(vec![start; 4]));
    let held = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let channels = ToneChannels::of(ToneSpace::Rgb, false);
        let _ = LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), channels).context(context).show(ui);
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let tree = fixture.tree();
    let key = tree
        .keys()
        .into_iter()
        .find(|&key| tree.role_of(key) == Some(Role::SPIN_BUTTON) && tree.name_of(key) == Some(field))
        .unwrap_or_else(|| panic!("the {field} field"));
    let target = fixture.target(key).unwrap_or_else(|| panic!("the {field} field's bounds"));
    fixture.click(&target).settle();
    for &(key, modifiers) in presses {
        fixture.key(key, modifiers).settle();
    }
    state.borrow()[0]
}

fn properties() -> AdjustContext {
    AdjustContext::properties(true)
}

#[trial]
fn properties_fields_step_from_the_value_as_it_is() {
    let start = Levels::new(3.0, 1.05, 203.0, 7.0, 207.0);
    assert_eq!(after(properties(), start, "Input black", &[UP]).in_black, start.in_black + 1.0, "Up adds one");
    assert_eq!(after(properties(), start, "Input black", &[SHIFT_UP]).in_black, start.in_black + 10.0, "Shift+Up adds ten");
    let back = after(properties(), start, "Input black", &[SHIFT_UP, SHIFT_DOWN]).in_black;
    assert_eq!(back, start.in_black, "Shift+Down takes the ten away again");
    assert_eq!(after(properties(), start, "Input white", &[SHIFT_DOWN]).in_white, start.in_white - 10.0, "Input white");
    assert_eq!(after(properties(), start, "Output black", &[SHIFT_UP]).out_black, start.out_black + 10.0, "Output black");
    assert_eq!(after(properties(), start, "Output white", &[SHIFT_DOWN]).out_white, start.out_white - 10.0, "Output white");
    let gamma = after(properties(), start, "Gamma", &[SHIFT_UP]).gamma;
    assert!((gamma - (start.gamma + 0.1)).abs() < 1e-9, "Shift+Up adds a tenth to the gamma: {gamma}");
}

#[trial]
fn a_properties_step_past_a_range_end_stops_at_it() {
    let start = Levels::new(3.0, 1.0, 203.0, 7.0, 253.0);
    assert_eq!(after(properties(), start, "Output white", &[SHIFT_UP]).out_white, 255.0, "Output white stops at 255");
    assert_eq!(after(properties(), start, "Input black", &[SHIFT_DOWN]).in_black, 0.0, "Input black stops at 0");
}

#[trial]
fn dialog_fields_still_step_to_the_next_multiple() {
    let start = Levels::new(3.0, 1.0, 203.0, 7.0, 207.0);
    let black = after(AdjustContext::dialog(true), start, "Input black", &[SHIFT_UP]).in_black;
    assert!(black > start.in_black && black % 10.0 == 0.0, "the dialog goes to the next multiple of ten: {black}");
}

#[trial]
fn properties_page_keys_keep_stepping_to_the_next_multiple() {
    let start = Levels::new(3.0, 1.0, 203.0, 7.0, 207.0);
    let black = after(properties(), start, "Input black", &[PAGE_UP]).in_black;
    assert!(black > start.in_black && black % 10.0 == 0.0, "Page Up goes to the next multiple of ten: {black}");
}

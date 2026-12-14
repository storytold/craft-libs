//! Original synthetic keyboard fixtures for PhotoCraft #19639.
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers};
use std::{cell::Cell, rc::Rc};

fn field(start: f64, opted_in: bool, custom: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let field = NumberField::new("Opacity", Bind::bound(&mut now)).range(0.0..=100.0).step(1.0).fixed_decimals(0).popup_slider(0.0..=100.0);
        let field = if opted_in { field.dialog_step_keys() } else { field };
        let field = if custom { field.stepper(|from, direction, _| from + f64::from(direction) * 7.0) } else { field };
        field.show(ui);
        held.set(now);
    });
    fixture.settle();
    let target = fixture.by_label("Opacity").expect("the number field");
    fixture.click(&target).settle();
    (fixture, value)
}

#[trial]
fn dialog_arrow_steps_add_and_clamp_without_snapping() {
    for (start, key, want) in [
        (51.0, Key::ArrowUp, 61.0),
        (60.0, Key::ArrowDown, 50.0),
        (97.0, Key::ArrowUp, 100.0),
        (95.0, Key::ArrowUp, 100.0),
        (5.0, Key::ArrowDown, 0.0),
    ] {
        let (mut fixture, value) = field(start, true, false);
        fixture.key(key, Modifiers::SHIFT).settle();
        assert_eq!(value.get(), Some(want), "{start} {key:?}");
        if start == 97.0 {
            fixture.key(Key::ArrowDown, Modifiers::SHIFT).settle();
            assert_eq!(value.get(), Some(90.0));
        }
    }
}

#[trial]
fn dialog_alt_and_ctrl_arrows_step_without_opening_and_pages_and_f4_are_inert() {
    let (mut fixture, value) = field(51.0, true, false);
    for (key, mods, want) in [
        (Key::ArrowUp, Modifiers::NONE, 52.0),
        (Key::ArrowDown, Modifiers::NONE, 51.0),
        (Key::ArrowUp, Modifiers::CTRL, 52.0),
        (Key::ArrowUp, Modifiers::ALT, 53.0),
        (Key::ArrowDown, Modifiers::ALT, 52.0),
        (Key::PageUp, Modifiers::NONE, 52.0),
        (Key::PageDown, Modifiers::NONE, 52.0),
        (Key::F4, Modifiers::NONE, 52.0),
    ] {
        fixture.key(key, mods).settle();
        assert_eq!(value.get(), Some(want), "{key:?} {mods:?}");
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "the chord does not open the slider");
    }
}

#[trial]
fn dialog_popup_keeps_arrows_and_endpoints_but_ignores_page_keys() {
    let (mut fixture, value) = field(50.0, true, false);
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the actual popup chevron");
    fixture.click(&chevron).settle();
    let slider = *fixture.by_role(Role::SLIDER).first().expect("pointer still opens the popup");
    fixture.click(&slider).settle();
    let before = value.get();
    fixture.key(Key::PageUp, Modifiers::NONE).key(Key::PageDown, Modifiers::NONE).settle();
    assert_eq!(value.get(), before);
    fixture.key(Key::Home, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(0.0));
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(1.0));
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(100.0));
    fixture.key(Key::ArrowDown, Modifiers::SHIFT).settle();
    assert_eq!(value.get(), Some(90.0));
}

#[trial]
fn ordinary_fields_and_custom_steppers_keep_their_rules() {
    let (mut plain, value) = field(51.0, false, false);
    plain.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(value.get(), Some(60.0));
    plain.key(Key::PageUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(70.0));
    plain.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(!plain.by_role(Role::SLIDER).is_empty(), "the default popup chord stays intact");
    let slider = *plain.by_role(Role::SLIDER).first().expect("the default popup slider");
    plain.click(&slider).key(Key::Home, Modifiers::NONE).key(Key::PageUp, Modifiers::NONE).settle();
    assert!(value.get().is_some_and(|value| value > 0.0), "other popup sliders retain Page stepping");
    let (mut custom, value) = field(51.0, true, true);
    custom.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(value.get(), Some(58.0), "the custom ladder still owns the step");
}

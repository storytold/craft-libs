//! A Posterize layer's Levels field in Properties (`AdjustField::posterize_properties`): a value typed out of range is
//! held to it and reported for the range alert, typed text keeps its leading number, and Shift+Up/Down add ten to the
//! value as it is.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};

struct Shown {
    levels: Vec<f64>,
    alerts: Vec<RangeAlert>,
}

/// The Levels row over `levels`: the Properties row, or the dialog's with `dialog`.
fn posterize(levels: f64, dialog: bool) -> (Fixture, Rc<RefCell<Shown>>) {
    let shown = Rc::new(RefCell::new(Shown { levels: vec![levels], alerts: Vec::new() }));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let words = Env::of(ui).words::<AdjustWords>();
        let (fields, context) = if dialog {
            (AdjustField::posterize(&words), AdjustContext::dialog(true))
        } else {
            (AdjustField::posterize_properties(&words), AdjustContext::properties(true))
        };
        let mut held = held.borrow_mut();
        let mut levels = std::mem::take(&mut held.levels);
        let out = AdjustSliders::new("Posterize adjustment", &fields, Bind::bound(&mut levels)).context(context).show_reporting(ui);
        held.levels = levels;
        held.alerts.extend(out.out_of_range);
    });
    fixture.room(vec2(420.0, 160.0)).settle();
    (fixture, shown)
}

fn field(fixture: &Fixture) -> Target {
    fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|part| fixture.tree().name_of(part.node) == Some("Levels")).expect("the Levels field")
}

fn type_and_enter(fixture: &mut Fixture, text: &str) {
    let field = field(fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
}

fn levels(shown: &Rc<RefCell<Shown>>) -> f64 {
    shown.borrow().levels[0]
}

#[trial]
fn a_levels_value_typed_past_either_limit_is_held_to_it_and_reported() {
    for (typed, inside) in [("300", 255.0), ("1", 2.0), ("0", 2.0)] {
        let (mut fixture, shown) = posterize(4.0, false);
        type_and_enter(&mut fixture, typed);
        assert_eq!(levels(&shown), inside, "{typed} is held to the nearer limit");
        let alerts = &shown.borrow().alerts;
        assert_eq!(alerts.len(), 1, "{typed} is reported once");
        assert!(!alerts[0].range.contains(&alerts[0].typed) && alerts[0].kept == inside, "{typed}: {:?}", alerts[0]);
    }
    for typed in ["2", "255"] {
        let (mut fixture, shown) = posterize(4.0, false);
        type_and_enter(&mut fixture, typed);
        assert!(shown.borrow().alerts.is_empty(), "the limit {typed} is no alert");
    }
}

#[trial]
fn typed_levels_keep_their_leading_number_and_text_without_one_keeps_the_value() {
    let (mut fixture, shown) = posterize(4.0, false);
    type_and_enter(&mut fixture, "3abc");
    assert_eq!(levels(&shown), 3.0);
    for text in ["abc", ""] {
        type_and_enter(&mut fixture, text);
        assert_eq!(levels(&shown), 3.0, "{text:?} keeps the value");
    }
    assert!(shown.borrow().alerts.is_empty());
}

/// A leading `+` adds to the value the edit started from, with or without text after the number.
#[trial]
fn a_relative_levels_entry_with_text_after_it_adds_to_the_value_as_one_without_does() {
    let (mut fixture, plain) = posterize(7.0, false);
    type_and_enter(&mut fixture, "+3");
    let (mut fixture, trailed) = posterize(7.0, false);
    type_and_enter(&mut fixture, "+3abc");
    assert!(levels(&plain) > 7.0, "+3 adds to 7");
    assert_eq!(levels(&trailed), levels(&plain), "+3abc reads as +3 does");
}

#[trial]
fn a_long_paste_keeps_its_leading_number() {
    let (mut fixture, shown) = posterize(4.0, false);
    let pasted = format!("3{}", "a".repeat(10_000));
    type_and_enter(&mut fixture, &pasted);
    assert_eq!(levels(&shown), 3.0);
}

#[trial]
fn a_leading_number_longer_than_the_read_limit_keeps_the_value() {
    // Cut at the read limit, this number would read as 3, a wrong value inside the range.
    let (mut fixture, shown) = posterize(4.0, false);
    let pasted = format!("{}30abc", "0".repeat(63));
    type_and_enter(&mut fixture, &pasted);
    assert_eq!(levels(&shown), 4.0);
}

#[trial]
fn shift_arrows_add_ten_to_the_levels_as_they_are_and_stop_at_the_limits() {
    let (mut fixture, shown) = posterize(7.0, false);
    let target = field(&fixture);
    fixture.click(&target).settle();
    let mut press = |key, mods| {
        let before = levels(&shown);
        fixture.key(key, mods).settle();
        levels(&shown) - before
    };
    assert_eq!(press(Key::ArrowUp, Modifiers::SHIFT), 10.0, "7 + Shift+Up");
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), -1.0);
    assert_eq!(press(Key::ArrowDown, Modifiers::SHIFT), -10.0, "16 + Shift+Down");
    assert_eq!(levels(&shown), 6.0);
    assert_eq!(press(Key::ArrowDown, Modifiers::SHIFT), -4.0, "Shift+Down stops at 2");
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), 0.0);
    assert!(shown.borrow().alerts.is_empty(), "a step at a limit is no alert");

    let (mut fixture, shown) = posterize(250.0, false);
    let target = field(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(levels(&shown), 255.0, "Shift+Up stops at 255");
}

/// The Image > Adjustments > Posterize dialog's row keeps its own Shift step.
#[trial]
fn the_dialog_levels_row_keeps_its_shift_step() {
    let (mut fixture, shown) = posterize(7.0, true);
    let target = field(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert!(levels(&shown) != 17.0 && levels(&shown) > 7.0, "{}", levels(&shown));
}

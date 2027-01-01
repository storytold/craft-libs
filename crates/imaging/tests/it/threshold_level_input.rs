//! A Threshold layer's Threshold Level field in Properties: a value typed out of range or with a fraction is held to
//! the range, rounded and reported for the range alert, typed text keeps its leading number with a leading `+` as its
//! sign, an emptied field commits 1, and Shift+Up/Down add ten to the value as it is (storytold/photocraft#26658). The
//! dialog's row keeps its own rules for text, an emptied field and steps.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{AdjustContext, ThresholdEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};

struct Shown {
    level: f64,
    alerts: Vec<RangeAlert>,
}

/// The editor over `level`: the Properties panel's, or the dialog's with `dialog`.
fn threshold(level: f64, dialog: bool) -> (Fixture, Rc<RefCell<Shown>>) {
    let shown = Rc::new(RefCell::new(Shown { level, alerts: Vec::new() }));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let context = if dialog { AdjustContext::dialog(true) } else { AdjustContext::properties(true) };
        let mut held = held.borrow_mut();
        let mut level = held.level;
        let out = ThresholdEditor::new("Threshold adjustment", Bind::bound(&mut level)).context(context).show_reporting(ui);
        held.level = level;
        held.alerts.extend(out.out_of_range);
    });
    fixture.room(vec2(420.0, 320.0)).settle();
    (fixture, shown)
}

fn field(fixture: &Fixture) -> Target {
    let mut fields = fixture.by_role(Role::SPIN_BUTTON).into_iter();
    fields.find(|part| fixture.tree().name_of(part.node) == Some("Threshold Level")).expect("the Threshold Level field")
}

fn type_and_enter(fixture: &mut Fixture, text: &str) {
    let field = field(fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
}

/// Selects the field's text, deletes it and presses Enter.
fn empty_and_enter(fixture: &mut Fixture) {
    let field = field(fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
}

fn level(shown: &Rc<RefCell<Shown>>) -> f64 {
    shown.borrow().level
}

/// The level after `keys` pressed in the focused field of an editor that starts at `from`, and the alerts reported.
fn stepped(from: f64, dialog: bool, keys: &[(Key, Modifiers)]) -> (f64, usize) {
    let (mut fixture, shown) = threshold(from, dialog);
    let target = field(&fixture);
    fixture.click(&target).settle();
    for &(key, mods) in keys {
        fixture.key(key, mods).settle();
    }
    let alerts = shown.borrow().alerts.len();
    (level(&shown), alerts)
}

/// A host whose numbers are written with a decimal comma.
fn decimal_comma() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de-DE"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Past either end, or with a fraction written with the locale's decimal mark: held to the range and rounded half up,
/// reported once as a whole-number alert over 1..255. A whole number in range, the ends included, is no alert.
#[trial]
fn a_level_typed_out_of_range_or_with_a_fraction_is_held_and_reported() {
    for (typed, kept, comma) in
        [("300", 255.0, false), ("0", 1.0, false), ("-5", 1.0, false), ("12.7", 13.0, false), ("12,7", 13.0, true), ("12,5", 13.0, true)]
    {
        let (mut fixture, shown) = threshold(128.0, false);
        if comma {
            fixture.host(decimal_comma()).settle();
        }
        type_and_enter(&mut fixture, typed);
        assert_eq!(level(&shown), kept, "{typed} commits the closest whole number in range");
        let alerts = &shown.borrow().alerts;
        assert_eq!(alerts.len(), 1, "{typed} is reported once");
        let alert = &alerts[0];
        assert!(alert.whole, "{typed}: the alert asks for a whole number");
        assert!(alert.range.contains(&1.0) && !alert.range.contains(&0.0), "{typed}: the range starts at 1: {alert:?}");
        assert!(alert.range.contains(&255.0) && !alert.range.contains(&256.0), "{typed}: the range ends at 255: {alert:?}");
        assert_eq!(alert.kept, kept, "{typed}: the alert names the value kept");
    }
    for (typed, expected) in [("1", 1.0), ("37", 37.0), ("255", 255.0)] {
        let (mut fixture, shown) = threshold(128.0, false);
        type_and_enter(&mut fixture, typed);
        assert_eq!(level(&shown), expected, "{typed} commits unchanged");
        assert!(shown.borrow().alerts.is_empty(), "{typed} is no alert");
    }
}

/// "3abc" is 3; "+9" is 9, not 9 more; "abc" keeps the value. None of them is an alert.
#[trial]
fn a_typed_level_reads_its_leading_number_and_a_plus_as_its_sign() {
    let (mut fixture, shown) = threshold(128.0, false);
    type_and_enter(&mut fixture, "3abc");
    assert_eq!(level(&shown), 3.0, "text after the number is dropped");
    type_and_enter(&mut fixture, "+9");
    assert_eq!(level(&shown), 9.0, "a leading plus is the number's sign");
    type_and_enter(&mut fixture, "abc");
    assert_eq!(level(&shown), 9.0, "text with no number keeps the value");
    assert!(shown.borrow().alerts.is_empty(), "none of these is an alert");
}

/// A fraction typed with the other of `.` and `,` is not read as its whole part: the value stays, with no alert,
/// whether or not text follows the number.
#[trial]
fn a_fraction_typed_with_the_other_decimal_mark_keeps_the_value() {
    for (typed, comma) in [("12,7", false), ("12.7", true), ("12,7abc", false), ("12.7abc", true)] {
        let (mut fixture, shown) = threshold(128.0, false);
        if comma {
            fixture.host(decimal_comma()).settle();
        }
        type_and_enter(&mut fixture, typed);
        assert_eq!(level(&shown), 128.0, "{typed} is not read as 12");
        assert!(shown.borrow().alerts.is_empty(), "{typed} is no alert");
    }
}

/// An emptied field commits the lowest level, with no alert; it does not keep the value it had.
#[trial]
fn an_emptied_level_field_commits_the_lowest_level_with_no_alert() {
    let (mut fixture, shown) = threshold(128.0, false);
    empty_and_enter(&mut fixture);
    let lowest = {
        let (mut fixture, shown) = threshold(128.0, false);
        type_and_enter(&mut fixture, "-1000");
        level(&shown)
    };
    assert_eq!(level(&shown), lowest, "an emptied field commits the range's start");
    assert!(shown.borrow().alerts.is_empty(), "an emptied field is no alert");
}

/// Up and Down change the level by 1 and Shift+Up and Shift+Down by exactly 10 from the value as it is, stopping at
/// the ends with no alert.
#[trial]
fn level_arrows_step_one_and_shift_arrows_ten_from_the_value_as_it_is() {
    let (up, shift_up, down, shift_down) =
        ((Key::ArrowUp, Modifiers::NONE), (Key::ArrowUp, Modifiers::SHIFT), (Key::ArrowDown, Modifiers::NONE), (Key::ArrowDown, Modifiers::SHIFT));
    let (one_up, _) = stepped(100.0, false, &[up]);
    assert_eq!(one_up - 100.0, 1.0, "Up adds one");
    let (ten_more, _) = stepped(100.0, false, &[up, shift_up]);
    assert_eq!(ten_more - one_up, 10.0, "Shift+Up adds ten to a value that is no multiple of ten");
    let (one_down, alerts) = stepped(100.0, false, &[up, shift_up, down]);
    assert_eq!((one_down, alerts), (110.0, 0), "Down subtracts one with no alert");
    let (back, alerts) = stepped(100.0, false, &[up, shift_up, down, shift_down]);
    assert_eq!((back, alerts), (100.0, 0), "Down takes one and Shift+Down ten, with no alert");

    let (top, alerts) = stepped(250.0, false, &[shift_up]);
    let (bottom, more) = stepped(5.0, false, &[shift_down]);
    assert_eq!(top, 255.0, "Shift+Up stops at the range's end");
    assert_eq!(bottom, 1.0, "Shift+Down stops at the range's start");
    assert_eq!(alerts + more, 0, "a step held at an end is no alert");
}

/// The dialog's row keeps its rules: an emptied field keeps the value, with no alert, and Shift+Up goes to the next
/// multiple of ten. Its alert for a value typed out of range is in `threshold_level_dialog`.
#[trial]
fn the_dialog_level_row_keeps_its_rules() {
    let (mut fixture, shown) = threshold(128.0, true);
    type_and_enter(&mut fixture, "200");
    let held = level(&shown);
    assert_eq!(held, 200.0, "the dialog commits a typed level");
    empty_and_enter(&mut fixture);
    assert_eq!(level(&shown), held, "an emptied dialog field keeps the value");
    assert!(shown.borrow().alerts.is_empty(), "an emptied dialog field is no alert");

    let (snapped, _) = stepped(101.0, true, &[(Key::ArrowUp, Modifiers::SHIFT)]);
    assert_eq!(snapped, 110.0, "the dialog's Shift+Up goes to the next multiple of ten");
}

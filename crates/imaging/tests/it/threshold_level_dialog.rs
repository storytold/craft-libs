//! The Threshold dialog's Threshold Level field: a value typed out of range or with a fraction is held to the range,
//! rounded half up and reported for the range alert, typed letters never reach the text, and a value in range, a step
//! or a slider drag reports nothing (storytold/photocraft#26670). An editor shown without the report keeps no Enter.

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
    /// The Enters that reached the enclosing scope's default action.
    defaults: u32,
}

/// The dialog's editor over `level`, shown for its report.
fn dialog(level: f64) -> (Fixture, Rc<RefCell<Shown>>) {
    dialog_shown(level, true)
}

/// The dialog's editor over `level`, shown with `show_reporting` or, without the report, with `show`.
fn dialog_shown(level: f64, reporting: bool) -> (Fixture, Rc<RefCell<Shown>>) {
    let shown = Rc::new(RefCell::new(Shown { level, alerts: Vec::new(), defaults: 0 }));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = held.borrow_mut();
        let mut level = held.level;
        let editor = ThresholdEditor::new("Threshold", Bind::bound(&mut level)).context(AdjustContext::dialog(true));
        if reporting {
            held.alerts.extend(editor.show_reporting(ui).out_of_range);
        } else {
            let _ = editor.show(ui);
        }
        held.level = level;
        if craft_ui::testing::focus::take_submit(ui.ctx()) {
            held.defaults += 1;
        }
    });
    fixture.room(vec2(420.0, 320.0)).settle();
    (fixture, shown)
}

fn part(fixture: &Fixture, role: Role) -> Target {
    let mut parts = fixture.by_role(role).into_iter();
    parts.find(|part| fixture.tree().name_of(part.node) == Some("Threshold Level")).expect("the Threshold Level row's part")
}

/// Replaces the field's text with `text`, typed as one text event, and commits it with `commit`.
fn type_and_commit(fixture: &mut Fixture, text: &str, commit: Key) {
    let field = part(fixture, Role::SPIN_BUTTON);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(commit, Modifiers::NONE).settle();
}

/// A host whose numbers are written with a decimal comma.
fn decimal_comma() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de-DE"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Past either end, or with a fraction written with the locale's decimal mark, committed with Enter or Tab: the
/// closest whole number in range is kept and reported once, as a whole-number alert over 1..255.
#[trial]
fn a_dialog_level_typed_out_of_range_or_with_a_fraction_is_held_and_reported() {
    for commit in [Key::Enter, Key::Tab] {
        for (typed, kept, comma) in
            [("300", 255.0, false), ("0", 1.0, false), ("-5", 1.0, false), ("12.7", 13.0, false), ("12,7", 13.0, true), ("12,5", 13.0, true)]
        {
            let (mut fixture, shown) = dialog(128.0);
            if comma {
                fixture.host(decimal_comma()).settle();
            }
            type_and_commit(&mut fixture, typed, commit);
            let shown = shown.borrow();
            assert_eq!(shown.level, kept, "{typed} commits the closest whole number in range");
            assert_eq!(shown.alerts.len(), 1, "{typed} is reported once");
            let alert = &shown.alerts[0];
            assert!(alert.whole, "{typed}: the alert asks for a whole number");
            assert!(alert.range.contains(&1.0) && !alert.range.contains(&0.0), "{typed}: the range starts at 1: {alert:?}");
            assert!(alert.range.contains(&255.0) && !alert.range.contains(&256.0), "{typed}: the range ends at 255: {alert:?}");
            assert_eq!(alert.kept, kept, "{typed}: the alert names the value kept");
        }
    }
}

/// A whole number in range, the ends included, an arrow step held at an end and a slider drag past the track's end
/// change the level with no alert.
#[trial]
fn a_dialog_level_in_range_a_step_or_a_slider_drag_is_no_alert() {
    for (typed, expected) in [("1", 1.0), ("37", 37.0), ("255", 255.0)] {
        let (mut fixture, shown) = dialog(128.0);
        type_and_commit(&mut fixture, typed, Key::Enter);
        assert_eq!(shown.borrow().level, expected, "{typed} commits unchanged");
        assert!(shown.borrow().alerts.is_empty(), "{typed} is no alert");
    }

    for (from, key, end) in [(254.0, Key::ArrowUp, 255.0), (2.0, Key::ArrowDown, 1.0)] {
        let (mut fixture, shown) = dialog(from);
        let field = part(&fixture, Role::SPIN_BUTTON);
        fixture.click(&field).settle();
        for _ in 0..3 {
            fixture.key(key, Modifiers::NONE).settle();
        }
        assert_eq!(shown.borrow().level, end, "the steps stop at the range's end");
        assert!(shown.borrow().alerts.is_empty(), "a step held at an end is no alert");
    }

    let (mut fixture, shown) = dialog(128.0);
    let slider = part(&fixture, Role::SLIDER);
    fixture.drag(&slider, vec2(2000.0, 0.0)).settle();
    assert!(shown.borrow().level > 128.0, "the drag raised the level");
    assert!(shown.borrow().alerts.is_empty(), "a slider drag past the track's end is no alert");
}

/// Typed letters never reach the text: the digits typed around them commit as one number, and letters alone leave the
/// value as it was. Neither is an alert.
#[trial]
fn letters_typed_into_the_dialog_level_field_are_not_inserted() {
    let (mut fixture, shown) = dialog(128.0);
    let field = part(&fixture, Role::SPIN_BUTTON);
    fixture.click(&field).settle();
    // `x` and `X` are product signs to the reader ("4x2" would be 8), and letters all the same.
    for (typed, number) in [("4a2b", 42.0), ("4x3", 43.0), ("5X1", 51.0)] {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let text = fixture.tree().value_of(part(&fixture, Role::SPIN_BUTTON).node).unwrap_or_default().to_owned();
        assert!(!text.chars().any(char::is_alphabetic), "{typed}: no letter is in the field's text: {text:?}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(shown.borrow().level, number, "{typed}: the digits typed around the letters are the number");
    }

    type_and_commit(&mut fixture, "abc", Key::Enter);
    assert_eq!(shown.borrow().level, 51.0, "letters alone keep the value");
    assert!(shown.borrow().alerts.is_empty(), "neither is an alert");
}

/// A fraction typed with the decimal mark the locale does not write keeps its mark in the text, so it is read as on
/// any field and never as the number its digits spell without the mark (12.7 is not 127).
#[trial]
fn a_dialog_fraction_typed_with_the_other_decimal_mark_does_not_lose_the_mark() {
    for (typed, mark, comma) in [("12.7", '.', true), ("12,7", ',', false)] {
        let (mut fixture, shown) = dialog(128.0);
        if comma {
            fixture.host(decimal_comma()).settle();
        }
        let field = part(&fixture, Role::SPIN_BUTTON);
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let text = fixture.tree().value_of(part(&fixture, Role::SPIN_BUTTON).node).unwrap_or_default().to_owned();
        assert!(text.contains(mark), "{typed}: the typed mark is in the field's text: {text:?}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_ne!(shown.borrow().level, 127.0, "{typed} is not read without its mark");
    }
}

/// The Enter that commits a reported level stays with the field for the host's alert. An editor shown without the
/// report has no alert to wait for, so the same Enter reaches the dialog's default action.
#[trial]
fn a_dialog_shown_without_the_report_keeps_no_enter() {
    for typed in ["300", "12.7"] {
        let (mut fixture, shown) = dialog_shown(128.0, true);
        type_and_commit(&mut fixture, typed, Key::Enter);
        assert_eq!(shown.borrow().alerts.len(), 1, "{typed} is reported");
        assert_eq!(shown.borrow().defaults, 0, "{typed}: the Enter of a reported commit stays with the field");

        let (mut fixture, plain) = dialog_shown(128.0, false);
        type_and_commit(&mut fixture, typed, Key::Enter);
        assert_eq!(plain.borrow().level, shown.borrow().level, "{typed} commits the same level without the report");
        assert!(plain.borrow().defaults > 0, "{typed}: with no report the Enter reaches the default action");
    }
}

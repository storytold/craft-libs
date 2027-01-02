//! The Rotate View options field's typed degrees, localized input and display of a continuous view angle.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_host::{AppInfo, Host};
use craft_ui::canvas::NavigateBar;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

fn angle_field(start: f64) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::ZERO, 1.0).rotation(start)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        NavigateBar::rotate_view(Bind::bound(&mut current)).show(ui);
        shown.set(current);
    });
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de"));
    fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build()));
    fixture.settle();
    (fixture, view)
}

fn enter(fixture: &mut Fixture, text: &str) {
    let field = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn rotation_angle_entry_rounds_and_clamps_without_folding_the_negative_endpoint() {
    for (typed, expected) in [
        ("-200", -180.0),
        ("-180", -180.0),
        ("180", 180.0),
        ("200", 180.0),
        ("400", 180.0),
        ("45", 45.0),
        ("-30", -30.0),
        ("+20", 20.0),
        ("-0", 0.0),
        ("12,4", 12.0),
        ("12,5", 13.0),
    ] {
        let (mut fixture, view) = angle_field(35.0);
        enter(&mut fixture, typed);
        assert_eq!(view.get().rotation, expected, "typed {typed}");
    }
}

#[trial]
fn rotation_angle_entry_accepts_an_exponent_with_the_localized_significand() {
    for (typed, expected) in [("1e1", 10.0), ("1,25e1", 13.0), ("-1e2", -100.0)] {
        let (mut fixture, view) = angle_field(0.0);
        enter(&mut fixture, typed);
        assert_eq!(view.get().rotation, expected, "typed {typed}");
    }
}

#[trial]
fn rotation_angle_entry_keeps_relative_multiplication_and_division() {
    for (typed, expected) in [("*2", 70.0), ("/2", 18.0)] {
        let (mut fixture, view) = angle_field(35.0);
        enter(&mut fixture, typed);
        assert_eq!(view.get().rotation, expected, "typed {typed}");
    }
}

/// An angle typed and then deleted in the same frame in which Enter ends the edit gives the view its exact angle back.
#[trial]
fn a_rotation_angle_left_empty_gives_the_exact_angle_back() {
    let (mut fixture, view) = angle_field(-37.1);
    let field = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_eq!(view.get().rotation, 7.0, "the typed angle applies");
    fixture.frame([Key::Backspace, Key::Enter].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!(view.get().rotation, -37.1, "the angle from before the typing is back");
}

#[trial]
fn rotation_angle_display_follows_the_view_without_quantizing_its_fractional_rotation() {
    let (mut fixture, view) = angle_field(-37.1);
    assert!(fixture.by_label("Rotation Angle").is_some(), "the field has its complete accessible name");
    assert!(fixture.texts().iter().any(|text| text.text == "-37"), "the angle is shown in whole degrees: {:?}", fixture.texts());
    assert_eq!(view.get().rotation, -37.1, "displaying a fractional canvas turn does not write it back");
    let mut changed = view.get();
    changed.rotation = 23.8;
    view.set(changed);
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text == "24"), "the field follows the active view");
    assert_eq!(view.get().rotation, 23.8);
}

#[trial]
fn rotation_angle_keeps_empty_input_and_the_existing_locale_separator_behavior() {
    let (mut fixture, view) = angle_field(35.0);
    enter(&mut fixture, "");
    assert_eq!(view.get().rotation, 35.0, "an empty commit keeps the angle");
    for typed in ["12.5", "7.6"] {
        let (mut fixture, view) = angle_field(35.0);
        enter(&mut fixture, typed);
        assert_eq!(view.get().rotation, 35.0, "a rejected period in decimal-comma input keeps the nonzero starting angle");
    }
}

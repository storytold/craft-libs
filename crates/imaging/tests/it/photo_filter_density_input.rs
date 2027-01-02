//! A Photo Filter layer's Density field in Properties: it runs 1 to 100 while the dialog's runs 0 to 100, a value typed
//! out of range or with a fraction is held to the range, rounded and reported for the range alert, typed text keeps its
//! leading number with a leading `+` as its sign, and Shift+Up/Down add ten to the value as it is
//! (storytold/photocraft#25845).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{EditEvent, Mixed};
use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{AdjustContext, PhotoFilter, PhotoFilterEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Event, Key, Modifiers, Rect, vec2};

struct Shown {
    value: PhotoFilter,
    alerts: Vec<RangeAlert>,
    events: Vec<EditEvent<PhotoFilter>>,
}

/// The editor over a filter of `density`: the Properties panel's, or the dialog's with `dialog`.
fn photo_filter(density: f64, dialog: bool) -> (Fixture, Rc<RefCell<Shown>>) {
    let value = PhotoFilter { density, ..PhotoFilter::default() };
    let shown = Rc::new(RefCell::new(Shown { value, alerts: Vec::new(), events: Vec::new() }));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let context = if dialog { AdjustContext::dialog(true) } else { AdjustContext::properties(true) };
        let mut held = held.borrow_mut();
        let mut value = held.value;
        let out = PhotoFilterEditor::new("Photo Filter adjustment", Bind::bound(&mut value)).context(context).show(ui);
        held.value = value;
        held.alerts.extend(out.out_of_range);
        held.events.extend(out.edit.events.iter().cloned());
    });
    fixture.room(vec2(420.0, 320.0)).settle();
    (fixture, shown)
}

fn field(fixture: &Fixture) -> Target {
    // The dialog names the field "Density", the Properties panel "Density:".
    fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|part| matches!(fixture.tree().name_of(part.node), Some("Density" | "Density:")))
        .expect("the Density field")
}

fn type_and_enter(fixture: &mut Fixture, text: &str) {
    let field = field(fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
}

fn density(shown: &Rc<RefCell<Shown>>) -> f64 {
    shown.borrow().value.density
}

/// The layer's Density takes nothing below 1; the dialog's still takes 0, with no alert.
#[trial]
fn the_layer_density_starts_at_one_and_the_dialog_keeps_zero() {
    let (mut fixture, shown) = photo_filter(25.0, false);
    type_and_enter(&mut fixture, "0");
    assert!(density(&shown) > 0.0, "the layer's Density holds a typed 0 inside its range");

    let (mut fixture, shown) = photo_filter(25.0, true);
    type_and_enter(&mut fixture, "0");
    assert_eq!(density(&shown), 0.0, "the dialog's Density takes 0");
    type_and_enter(&mut fixture, "150");
    assert!(density(&shown) > 0.0 && density(&shown) < 150.0, "the dialog's Density holds a typed 150 inside its range");
    assert!(shown.borrow().alerts.is_empty(), "the dialog reports no alert");
}

/// A layer stored with Density 0, as the 0..100 row could store it, edits as the 1 its row shows: another control's
/// edit does not write the 0 back.
#[trial]
fn a_layer_stored_below_the_range_edits_from_the_density_its_row_shows() {
    let (mut fixture, shown) = photo_filter(0.0, false);
    let before = shown.borrow().value.preserve_luminosity;
    let preserve = fixture.by_role(Role::CHECK_BOX).into_iter().next().expect("the Preserve Luminosity checkbox");
    fixture.click(&preserve).settle();
    assert_ne!(shown.borrow().value.preserve_luminosity, before, "the checkbox toggled");
    assert!(density(&shown) >= 1.0, "the edit carries a Density inside the layer's range, not {}", density(&shown));
}

/// A Density drag given up with Escape leaves the layer what it stored, also a value its row shows as another one.
#[trial]
fn a_cancelled_density_drag_leaves_the_stored_density() {
    for stored in [0.0, 12.5] {
        let (mut fixture, shown) = photo_filter(stored, false);
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the Density slider");
        let from = slider.center();
        fixture.drag_hold_at(from, vec2(30.0, 0.0));
        assert_ne!(density(&shown), stored, "the drag is running from {stored}");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.release_at(from + vec2(30.0, 0.0)).settle();
        assert_eq!(density(&shown), stored, "Escape goes back to the stored Density");
    }
}

/// Enter on a typed Density with Up in the same frame: the first edit undoes to what the layer stored, also a value its
/// row shows as another one, and the second to the typed number.
#[trial]
fn a_step_in_the_frame_of_a_typed_density_starts_from_the_typed_one() {
    for stored in [0.0, 12.5, 25.0] {
        let (mut fixture, shown) = photo_filter(stored, false);
        let target = field(&fixture);
        fixture.click(&target).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("40").settle();
        let press = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        fixture.frame(vec![press(Key::Enter), press(Key::ArrowUp)]).settle();
        let changes: Vec<_> = shown.borrow().events.iter().filter_map(finished_change).collect();
        assert_eq!(changes, [(stored, 40.0), (40.0, 41.0)], "from {stored}");
    }
}

/// The Density a finished edit took the layer from, and to.
fn finished_change(event: &EditEvent<PhotoFilter>) -> Option<(f64, f64)> {
    match event {
        EditEvent::Set { before: Mixed::Same(before), after, .. } | EditEvent::Commit { before: Mixed::Same(before), after, .. } => {
            Some((before.density, after.density))
        }
        _ => None,
    }
}

/// A host whose numbers are written with a decimal comma.
fn decimal_comma() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de-DE"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Past either end or with a fraction, written with the locale's decimal mark: held to the range and rounded to a whole
/// number, reported once as a whole-number alert over the layer's range. A whole number in range, the ends included,
/// is no alert.
#[trial]
fn a_density_typed_out_of_range_or_with_a_fraction_is_held_and_reported() {
    for (typed, kept, comma) in [("150", 100.0, false), ("0", 1.0, false), ("-5", 1.0, false), ("12.5", 13.0, false), ("12,5", 13.0, true)] {
        let (mut fixture, shown) = photo_filter(25.0, false);
        if comma {
            fixture.host(decimal_comma()).settle();
        }
        type_and_enter(&mut fixture, typed);
        assert_eq!(density(&shown), kept, "{typed} commits the closest whole number in range");
        let alerts = &shown.borrow().alerts;
        assert_eq!(alerts.len(), 1, "{typed} is reported once");
        let alert = &alerts[0];
        assert!(alert.whole, "{typed}: the alert asks for a whole number");
        assert!(alert.range.contains(&1.0) && !alert.range.contains(&0.0) && alert.range.contains(&100.0), "{typed}: {alert:?}");
        assert_eq!(alert.kept, kept, "{typed}: the alert names the value kept");
    }
    for typed in ["1", "37", "100"] {
        let (mut fixture, shown) = photo_filter(25.0, false);
        type_and_enter(&mut fixture, typed);
        assert!(shown.borrow().alerts.is_empty(), "{typed} is no alert");
    }
}

/// "+9" is 9, not 9 more; "3abc" is 3; "abc" and "" keep the value, with no alert.
#[trial]
fn typed_density_reads_its_leading_number_and_a_plus_as_its_sign() {
    let (mut fixture, shown) = photo_filter(13.0, false);
    type_and_enter(&mut fixture, "+9");
    assert_eq!(density(&shown), 9.0, "a leading plus is the number's sign");
    type_and_enter(&mut fixture, "3abc");
    assert_eq!(density(&shown), 3.0, "text after the number is dropped");
    for text in ["abc", ""] {
        type_and_enter(&mut fixture, text);
        assert_eq!(density(&shown), 3.0, "{text:?} keeps the value");
    }
    assert!(shown.borrow().alerts.is_empty(), "none of these is an alert");
}

/// Up and Down change the value by 1 and Shift+Up and Shift+Down by exactly 10, stopping at 1 and 100.
#[trial]
fn density_arrows_step_one_and_shift_arrows_ten_from_the_value_as_it_is() {
    let (mut fixture, shown) = photo_filter(25.0, false);
    let target = field(&fixture);
    fixture.click(&target).settle();
    for (key, mods) in [(Key::ArrowUp, Modifiers::NONE), (Key::ArrowUp, Modifiers::NONE), (Key::ArrowUp, Modifiers::SHIFT)] {
        fixture.key(key, mods).settle();
    }
    assert_eq!(density(&shown), 37.0, "25, Up, Up, Shift+Up");

    let (mut fixture, shown) = photo_filter(5.0, false);
    let target = field(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowDown, Modifiers::SHIFT).settle();
    assert_eq!(density(&shown), 1.0, "Shift+Down stops at 1");

    let (mut fixture, shown) = photo_filter(95.0, false);
    let target = field(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(density(&shown), 100.0, "Shift+Up stops at 100");
    assert!(shown.borrow().alerts.is_empty(), "a step is no alert");

    // A layer stored with a fraction steps from the whole number its field shows.
    let (mut fixture, shown) = photo_filter(12.5, false);
    let target = field(&fixture);
    let (_, written) = number_text(&fixture);
    fixture.click(&target).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(density(&shown) - written, 10.0, "Shift+Up adds ten to the {written} shown");
}

/// Where the Density field writes its number, and the number written, before any edit.
fn number_text(fixture: &Fixture) -> (Rect, f64) {
    let room = field(fixture).rect;
    let inside = fixture.texts().iter().filter(|run| room.contains_rect(run.rect));
    inside.filter_map(|run| Some((run.rect, run.text.parse().ok()?))).next().expect("the Density number")
}

/// Reading typed text its own way leaves the layer's Density field looking like the dialog's: the field is as large and
/// the number is as big and inside it. The panel's caption is longer and its percent sign stands after the field, not
/// inside it, so the number stands nearer the field's end there.
#[trial]
fn the_layer_density_number_stands_where_the_dialog_number_does() {
    let (dialog, _) = photo_filter(25.0, true);
    let (layer, _) = photo_filter(25.0, false);
    let (dialog_field, layer_field) = (field(&dialog).rect, field(&layer).rect);
    assert_eq!(dialog_field.size(), layer_field.size(), "the two fields have the same room");
    let (dialog_number, layer_number) = (number_text(&dialog).0, number_text(&layer).0);
    assert!(layer_field.contains_rect(layer_number), "the number stands inside the layer's field");
    assert_eq!(layer_number.size(), dialog_number.size());
}

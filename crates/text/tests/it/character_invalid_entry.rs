//! The Character panel's size field under a region's number format (PhotoCraft #17865). Under a decimal comma a dot is
//! no digit group, so "12.345" and "0.004" are invalid entries as "abc" is: Enter reports
//! `CharacterControlsOutput::invalid_size` once, with the field's range, and the size stays as it was, so the host adds
//! no history state; under a decimal comma typed text applies when it commits, so no part of the entry changes it
//! first. The comma and typed units still set the size, and a decimal point keeps its reading. First written by Dylan M. Taylor (craft-libs#8906).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_text::ui::character::{CharacterChange, CharacterControls, CharacterValues};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};

/// The size the panel shows before the entry, points.
const START: f32 = 30.0;

/// A host whose number format is the region `tag`'s, whatever the machine's region is.
fn region_host(tag: &str) -> Arc<Host> {
    // English is the source language, not a catalog: one catalog loaded, the format set apart.
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// The sizes the panel's edits leave the binding at, in order, and its invalid-entry reports, after `typed` is typed
/// over the size under the region `tag`, one frame per piece as keystrokes come, and committed with Enter.
fn size_entered(tag: &str, typed: &[&str]) -> (Vec<f32>, Vec<RangeAlert>) {
    let (sizes, reports) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (size_sink, report_sink) = (sizes.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(START), ..CharacterValues::default() };
        let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        size_sink.borrow_mut().extend(out.edits.iter().filter_map(|edit| match edit.landed() {
            Some(CharacterChange::Size(points)) => Some(*points),
            _ => None,
        }));
        report_sink.borrow_mut().extend(out.invalid_size);
    });
    fixture.host(region_host(tag));
    fixture.room(vec2(402.0, 800.0)).settle();
    let field = fixture.by_label("Font size").expect("the font-size field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    for piece in typed {
        fixture.type_text(piece).settle();
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    (sizes.borrow().clone(), reports.borrow().clone())
}

#[trial]
fn a_dot_under_a_decimal_comma_is_an_invalid_size_and_keeps_the_size() {
    for text in ["abc", "0.004", "12.345", "12.5"] {
        let (sizes, reports) = size_entered("de", &[text]);
        assert!(sizes.is_empty(), "{text}: no size edit, so no history state: {sizes:?}");
        assert_eq!(reports.len(), 1, "{text}: one invalid-entry report, in the pass Enter committed: {reports:?}");
        let report = &reports[0];
        assert!(
            report.range.contains(&f64::from(START)) && !report.range.contains(&12345.0),
            "{text}: the report carries the size range: {report:?}"
        );
        assert!(*report.range.start() > 0.0, "{text}: the range starts above 0: {report:?}");
    }
}

/// Typed a key at a time, no part of the entry ("12" of "12.345") changes the size before the invalid entry is
/// reported, so the size stays as it was.
#[trial]
fn an_invalid_entry_typed_key_by_key_never_changes_the_size() {
    for typed in [&["1", "2", ".", "3", "4", "5"][..], &["0", ".", "0", "0", "4"][..]] {
        let (sizes, reports) = size_entered("de", typed);
        assert_eq!(reports.len(), 1, "{typed:?}: one invalid-entry report: {reports:?}");
        assert!(sizes.iter().all(|size| *size == START), "{typed:?}: the size stays where it began: {sizes:?}");
    }
}

#[trial]
fn a_comma_decimal_and_typed_units_still_set_the_size_under_a_decimal_comma() {
    for (text, points) in [("12,5", 12.5), ("10px", 10.0), ("1in", 72.0), ("1cm", 72.0 / 2.54)] {
        let (sizes, reports) = size_entered("de", &[text]);
        assert!(!sizes.is_empty() && sizes.iter().all(|size| (f64::from(*size) - points).abs() < 0.01), "{text} sets {points} pt: {sizes:?}");
        assert!(reports.is_empty(), "{text} is a valid size: {reports:?}");
    }
}

#[trial]
fn a_decimal_point_keeps_its_reading() {
    let (sizes, reports) = size_entered("en", &["12.5"]);
    assert!(!sizes.is_empty() && sizes.iter().all(|size| *size == 12.5), "12.5 sets 12.5 pt under a decimal point: {sizes:?}");
    assert!(reports.is_empty(), "12.5 is a valid size under a decimal point: {reports:?}");
}

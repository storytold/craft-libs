//! The Character panel's size field under a region's number format (PhotoCraft #17865). Under a decimal comma a dot is
//! no digit group, so "12.345" and "0.004" are invalid entries as "abc" is: Enter reports
//! `CharacterControlsOutput::invalid_size` once, with the field's range, and the size stays as it was, so the host adds
//! no history state; under a decimal comma typed text applies when it commits, so no part of the entry changes it
//! first. The comma and typed units still set the size, and a decimal point keeps its reading. First written by Dylan M. Taylor (craft-libs#8906).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_text::ui::character::{CharacterChange, CharacterControls, CharacterValues};
use craft_ui::contract::InsideLabel;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Id, Key, Modifiers, vec2};

/// The size the panel shows before the entry, points.
const START: f32 = 30.0;

/// A host whose number format is the region `tag`'s, whatever the machine's region is.
pub(crate) fn region_host(tag: &str) -> Arc<Host> {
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

/// The entry as one piece, as a paste or an input method sends it, and one key at a time, as a person types it.
fn typings(text: &str) -> [Vec<String>; 2] {
    [vec![text.to_owned()], text.chars().map(String::from).collect()]
}

/// The sizes and reports of `size_entered` over the owned `pieces`.
fn entered(tag: &str, pieces: &[String]) -> (Vec<f32>, Vec<RangeAlert>) {
    let pieces: Vec<&str> = pieces.iter().map(String::as_str).collect();
    size_entered(tag, &pieces)
}

#[trial]
fn a_dot_under_a_decimal_comma_is_an_invalid_size_and_keeps_the_size() {
    for text in ["abc", "0.004", "12.345", "12.5"] {
        for pieces in typings(text) {
            let (sizes, reports) = entered("de", &pieces);
            assert!(sizes.is_empty(), "{text} ({} pieces): no size edit, so no history state: {sizes:?}", pieces.len());
            assert_eq!(reports.len(), 1, "{text} ({} pieces): one invalid-entry report, in the pass Enter committed: {reports:?}", pieces.len());
            let report = &reports[0];
            assert!(
                report.range.contains(&f64::from(START)) && !report.range.contains(&12345.0),
                "{text}: the report carries the size range: {report:?}"
            );
            assert!(*report.range.start() > 0.0, "{text}: the range starts above 0: {report:?}");
        }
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
        for pieces in typings(text) {
            let (sizes, reports) = entered("de", &pieces);
            assert!(
                !sizes.is_empty() && sizes.iter().all(|size| (f64::from(*size) - points).abs() < 0.01),
                "{text} ({} pieces) sets {points} pt: {sizes:?}",
                pieces.len()
            );
            assert!(reports.is_empty(), "{text} ({} pieces) is a valid size: {reports:?}", pieces.len());
        }
    }
}

#[trial]
fn a_decimal_point_keeps_its_reading() {
    let (sizes, reports) = size_entered("en", &["12.5"]);
    assert!(!sizes.is_empty() && sizes.iter().all(|size| *size == 12.5), "12.5 sets 12.5 pt under a decimal point: {sizes:?}");
    assert!(reports.is_empty(), "12.5 is a valid size under a decimal point: {reports:?}");
    // The invalid-entry report belongs to the strict reading: a decimal point keeps its silent refusal of "abc".
    let (sizes, reports) = size_entered("en", &["abc"]);
    assert!(sizes.is_empty(), "abc sets no size under a decimal point: {sizes:?}");
    assert!(reports.is_empty(), "abc reports nothing under a decimal point: {reports:?}");
}

/// The panel over one size that edits apply to, the way a host keeps it: the size shown, the sizes the edits carried,
/// the invalid-entry reports and the size field's id.
struct Panel {
    fixture: Fixture,
    shown: Rc<Cell<Option<f32>>>,
    sizes: Rc<RefCell<Vec<f32>>>,
    reports: Rc<RefCell<Vec<RangeAlert>>>,
    field: Rc<Cell<Option<Id>>>,
    /// The text the controls edit, when the host names it (`CharacterControls::edit_target`): `None` names none.
    text: Rc<Cell<Option<u32>>>,
}

impl Panel {
    fn new(tag: &str, size: Option<f32>, text: Option<u32>) -> Panel {
        let shown = Rc::new(Cell::new(size));
        let (sizes, reports) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let (field, target) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(text)));
        let (shown_in, sizes_in, reports_in, field_in, target_in) = (shown.clone(), sizes.clone(), reports.clone(), field.clone(), target.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: shown_in.get(), ..CharacterValues::default() };
            let controls = CharacterControls::new("Character", &values, &[], &[]);
            let controls = match target_in.get() {
                Some(text) => controls.edit_target(text),
                None => controls,
            };
            let out = controls.show(ui);
            for edit in &out.edits {
                if let Some(CharacterChange::Size(points)) = edit.landed() {
                    shown_in.set(Some(*points));
                    sizes_in.borrow_mut().push(*points);
                }
            }
            reports_in.borrow_mut().extend(out.invalid_size);
            field_in.set(out.size_picker);
        });
        fixture.host(region_host(tag));
        fixture.room(vec2(402.0, 800.0)).settle();
        Panel { fixture, shown, sizes, reports, field, text: target }
    }

    /// Clicks into the size field and types `text` over its number, uncommitted.
    fn type_over(&mut self, text: &str) {
        let field = self.fixture.by_label("Font size").expect("the font-size field");
        self.fixture.click(&field).settle();
        self.fixture.key(Key::A, Modifiers::COMMAND).settle();
        self.fixture.type_text(text).settle();
    }

    fn enter(&mut self) {
        self.fixture.key(Key::Enter, Modifiers::NONE).settle();
    }
}

#[trial]
fn a_preset_picked_over_a_typed_size_ends_it_even_when_it_is_the_current_size() {
    // Only a decimal comma holds a typed size as a draft; under a decimal point it applies as it is typed.
    let tag = "de";
    let mut panel = Panel::new(tag, Some(START), None);
    panel.type_over("20");
    // Alt+Down opens the field's presets list; the row of the size the field already holds is picked.
    panel.fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = panel.fixture.texts().iter().rev().find(|run| run.text.starts_with("30 ")).map(|run| run.rect.center());
    let row = row.unwrap_or_else(|| {
        panic!("{tag}: the list offers the current size: {:?}", panel.fixture.texts().iter().map(|run| &run.text).collect::<Vec<_>>())
    });
    panel.fixture.click_at(row).settle();
    panel.enter();
    assert_eq!(panel.shown.get(), Some(START), "{tag}: the pick stays after Enter, the abandoned draft does not commit: {:?}", panel.sizes.borrow());
    assert!(!panel.sizes.borrow().contains(&20.0), "{tag}: no edit carries the abandoned 20: {:?}", panel.sizes.borrow());
}

#[trial]
fn a_size_typed_for_one_text_is_dropped_when_the_edit_target_moves_to_another() {
    let tag = "de";
    let mut panel = Panel::new(tag, Some(START), Some(1));
    panel.type_over("20");
    // The selection moves to another text of the same size while the field keeps its focus.
    panel.text.set(Some(2));
    panel.fixture.settle();
    panel.enter();
    assert_eq!(panel.shown.get(), Some(START), "{tag}: the size typed for the first text is not the second's: {:?}", panel.sizes.borrow());
    assert!(!panel.sizes.borrow().contains(&20.0), "{tag}: no edit carries the abandoned 20: {:?}", panel.sizes.borrow());
}

/// The size after `text` is typed over `START`, uncommitted, and the label's mark is dragged by 30 points.
fn size_after_a_scrub(tag: &str, text: &str) -> (Option<f32>, Vec<f32>) {
    let mut panel = Panel::new(tag, Some(START), None);
    panel.type_over(text);
    let field = panel.field.get().expect("the size field ran");
    let mark = panel.fixture.part_rect(field, InsideLabel::PART).expect("the size field's mark");
    panel.fixture.drag_at(mark.center(), vec2(30.0, 0.0));
    panel.fixture.settle();
    (panel.shown.get(), panel.sizes.borrow().clone())
}

#[trial]
fn a_scrub_starts_from_a_size_typed_and_not_committed() {
    let (plain, _) = size_after_a_scrub("en", "20");
    assert!(plain.is_some_and(|size| size > 20.0), "the scrub raised the typed 20 under a decimal point: {plain:?}");
    let (held, sizes) = size_after_a_scrub("de", "20");
    assert_eq!(held, plain, "under a decimal comma the scrub starts from the typed 20 as well: {sizes:?}");
    assert!(sizes.contains(&20.0), "the typed size committed before the scrub: {sizes:?}");
}

#[trial]
fn a_drag_on_the_presets_chevron_leaves_a_typed_size_uncommitted() {
    // The chevron senses a drag but is no scrub source: a drag there starts no scrub, so the typed size waits for its
    // commit as before and the size stays until Enter.
    let tag = "de";
    let mut panel = Panel::new(tag, Some(START), None);
    panel.type_over("20");
    let field = panel.field.get().expect("the size field ran");
    let chevron = panel.fixture.part_rect(field, craft_behavior::PartKey::new("presets")).expect("the size field's presets chevron");
    panel.fixture.drag_at(chevron.center(), vec2(30.0, 0.0));
    panel.fixture.settle();
    assert!(panel.sizes.borrow().is_empty(), "{tag}: a drag on the chevron commits no typed size: {:?}", panel.sizes.borrow());
    assert_eq!(panel.shown.get(), Some(START), "{tag}: the size stays while the typed one is uncommitted");
}

#[trial]
fn an_invalid_entry_over_a_mixed_size_reports_no_number() {
    let mut panel = Panel::new("de", None, None);
    panel.type_over("abc");
    panel.enter();
    let reports = panel.reports.borrow();
    assert_eq!(reports.len(), 1, "one report in the pass Enter committed: {reports:?}");
    let report = &reports[0];
    assert!(report.typed.is_nan() && report.kept.is_nan(), "a mixed size holds no number: {report:?}");
    assert!(report.range.contains(&f64::from(START)), "the report still carries the size range: {report:?}");
    assert!(panel.sizes.borrow().is_empty(), "no size edit: {:?}", panel.sizes.borrow());
}

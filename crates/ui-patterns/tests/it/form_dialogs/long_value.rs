//! A read-only row whose value has no break opportunity wraps inside the dialog: the dialog keeps to its share of the
//! window rather than growing to the value's one-line width.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[trial]
fn a_long_unbroken_read_only_value_wraps_inside_the_dialog() {
    let room = vec2(900.0, 700.0);
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        ParamDialog::new("long", "Document Properties", vec![Param::read_only_text("file", "File", "a".repeat(240))])
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.room(room);
    fixture.settle();
    let layers = layer_rects(fixture.ctx());
    let dialog = layers.first().expect("the dialog layer");
    assert!(dialog.left() >= 0.0 && dialog.right() <= room.x, "the dialog stays inside the window: {dialog:?}");
}

/// A number row with a unit shows the unit's symbol after the number, as the parameter says.
#[trial]
fn a_number_row_shows_its_unit_after_the_number() {
    use craft_ui::runtime::env::UnitKind;
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::number("width", "Width", 0.01, 0.001, 3).unit(UnitKind::Inches)];
        ParamDialog::new("units", "Hairlines", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    assert!(
        fixture.texts().iter().any(|run| run.text == "in"),
        "the unit symbol is painted: {:?}",
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    );
}

/// A long read-only note wraps at a reading measure, about 32 em of the body text, rather than at whatever room the
/// dialog would give it: in a wide window it neither stands on one line nor widens the dialog to its share of the
/// window.
#[trial]
fn a_long_read_only_note_wraps_at_a_reading_measure() {
    use craft_ui::runtime::env::Env;
    use craft_ui::style::TypeRole;
    use std::cell::Cell;
    use std::rc::Rc;
    let note = "The printer prints on both sides of the sheet when its driver is set to do so. ".repeat(4);
    let body = Rc::new(Cell::new(0.0_f32));
    let seen = body.clone();
    let shown = note.clone();
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.tokens().typography.get(TypeRole::Body).size);
        let mut fields = DialogFields::new();
        ParamDialog::new("note", "Print", vec![Param::read_only_text("duplex", "Two-sided", shown.clone())])
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.room(vec2(1800.0, 900.0));
    fixture.settle();
    let measure = 32.0 * body.get();
    let lines: Vec<_> = fixture.texts().iter().filter(|run| note.starts_with(run.text.trim_end()) || run.text == note).collect();
    let run = lines.first().unwrap_or_else(|| panic!("the note is painted: {:?}", fixture.texts().iter().map(|run| &run.text).collect::<Vec<_>>()));
    assert!(run.rect.width() <= measure + 0.5, "the note is {} wide, past the measure {measure}", run.rect.width());
    assert!(run.rect.height() > 1.5 * body.get(), "the note wraps over several lines: {:?}", run.rect);
}

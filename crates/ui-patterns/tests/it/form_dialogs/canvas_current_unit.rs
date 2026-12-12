//! Canvas Size shows the current width and height in the Width field's unit (photocraft#14583).

use craft_behavior::PixelSize;
use craft_ui::dialog::{DialogHost, dialog_id};
use craft_ui::patterns::form_dialogs::{CanvasSize, CanvasSizeValues, HostedCanvasSize};
use craft_ui::runtime::env::{ColumnSize, UnitKind};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

/// The measured document: 400 x 300 px at 72 ppi.
const SIZE: PixelSize = PixelSize::new(400, 300);
const COLUMNS: ColumnSize = ColumnSize::new(180.0, 12.0);

fn open(values: CanvasSizeValues) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    let dialog = HostedCanvasSize::new(values.column_size(COLUMNS), |values| CanvasSize::new(values));
    host.open(dialog);
    let host = Rc::new(RefCell::new(host));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);
    (fixture, host)
}

/// The painted texts with a decimal comma read as a point, so the trial holds in either locale.
fn texts(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.replace(',', ".")).collect()
}

fn assert_current(fixture: &Fixture, width: &str, height: &str, why: &str) {
    let texts = texts(fixture);
    assert!(texts.iter().any(|text| text == width) && texts.iter().any(|text| text == height), "{why}: expected {width} / {height} in {texts:?}");
}

/// Picks `unit` from the unit menu labelled `menu`.
fn pick(fixture: &mut Fixture, menu: &str, unit: &str) {
    let field = fixture.by_label(menu).expect("the unit menu");
    fixture.access(AccessActionKind::Focus, &field).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let option = fixture.by_label(unit).expect("the unit is offered");
    fixture.click(&option).idle(4);
}

/// The physical units read the current size through the document's resolution with the unit's digits; Pixels,
/// Percent and Columns read pixels.
#[trial]
fn the_current_size_reads_in_the_width_unit() {
    let (mut fixture, _host) = open(CanvasSizeValues::new(SIZE).pixels_per_inch(72.0));
    assert_current(&fixture, "400 px", "300 px", "Pixels");

    pick(&mut fixture, "Width unit", "Centimetres");
    assert_current(&fixture, "14.11 cm", "10.58 cm", "Centimetres from the Width menu");

    pick(&mut fixture, "Height unit", "Inches");
    assert_current(&fixture, "5.556 in", "4.167 in", "Inches from the Height menu, which switches Width too");

    pick(&mut fixture, "Width unit", "Percent");
    assert_current(&fixture, "400 px", "300 px", "Percent");

    pick(&mut fixture, "Width unit", "Columns");
    assert_current(&fixture, "400 px", "300 px", "Columns");

    let (fixture, _host) = open(CanvasSizeValues::new(SIZE).pixels_per_inch(72.0).unit(UnitKind::Millimetres));
    assert_current(&fixture, "141.11 mm", "105.83 mm", "Millimetres");
}

/// The readout shows the document's size, not the New Size being typed.
#[trial]
fn the_current_size_does_not_follow_the_new_size() {
    let (mut fixture, host) = open(CanvasSizeValues::new(SIZE).pixels_per_inch(72.0).unit(UnitKind::Centimetres));
    let id = dialog_id(HostedCanvasSize::KEY);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "width", json!(20.0)).expect("the width takes a size");
    host.borrow_mut().set_json_field(&ctx, id, "height", json!(5.0)).expect("the height takes a size");
    fixture.idle(4);
    assert_current(&fixture, "14.11 cm", "10.58 cm", "after a new size");
}

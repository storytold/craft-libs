//! Check boxes inside a field: the field's label names the control its body holds directly, and the check boxes of a
//! row inside the field show their own labels.

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

const CREATE: &str = "Create";
const FILLS: &str = "Fills";
const STROKES: &str = "Strokes";
const SNAP: &str = "Snap";

/// A field holding a row of two labelled check boxes paints the field's label and both check boxes' labels. A field
/// holding one labelled check box directly paints only the field's label, which names it.
#[trial]
fn check_boxes_in_a_row_inside_a_field_show_their_labels() {
    let mut fixture = Fixture::new(|ui| {
        Field::new(CREATE).id_salt("create").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Checkbox::new(Bind::given(true)).label(FILLS).id_salt("fills").show(ui);
                Checkbox::new(Bind::given(false)).label(STROKES).id_salt("strokes").show(ui);
            });
        });
        Field::new(SNAP).id_salt("snap").show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Snap to grid").id_salt("snap box").show(ui);
        });
    });
    fixture.room(Vec2::new(400.0, 300.0));
    fixture.settle();
    let texts = fixture.texts();
    let painted = |text: &str| texts.iter().any(|run| run.text == text);
    for text in [CREATE, FILLS, STROKES, SNAP] {
        assert!(painted(text), "{text:?} is painted: {texts:?}");
    }
    assert!(!painted("Snap to grid"), "the field's label names the check box its body holds directly: {texts:?}");
}

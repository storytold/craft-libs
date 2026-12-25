//! A field laid out `Line` inside a row: the label sits on the line of its number field, not in the middle of the row's
//! room.

use craft_ui::contract::{Bind, FieldLayout, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::Vec2;

/// How far two baselines may differ and still line up, in points.
const SLACK: f32 = 1.0;

const NAME: &str = "Opacity";

/// In a row 300 pt wide in a room 600 pt tall, a `Line` field's label and its number field's value share one
/// baseline.
#[trial]
fn a_line_label_in_a_row_sits_on_its_fields_line() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Field::new(NAME).layout(FieldLayout::Line).sizing(Sizing::Content).show(ui, |ui, _| {
                NumberField::new(NAME, Bind::given(Some(50.0))).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 600.0));
    fixture.settle();
    let texts = fixture.texts();
    let run =
        |text: &str| texts.iter().find(|run| run.text.trim_end_matches(':') == text).unwrap_or_else(|| panic!("{text:?} is painted: {texts:?}"));
    let (label, value) = (run(NAME), run("50"));
    assert!(
        (label.baseline - value.baseline).abs() <= SLACK,
        "the label lines up with the field's value: label {:?} at {}, value {:?} at {}",
        label.rect,
        label.baseline,
        value.rect,
        value.baseline
    );
}

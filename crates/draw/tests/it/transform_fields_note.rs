//! The note of the transform fields (`TransformFields::note`): each number field shows it as its tooltip and carries
//! it as its description, in the panel and the bar form; fields without a note have neither.

use craft_behavior::geometry::quad::BoxState;
use craft_behavior::kurbo::Rect;
use craft_draw::ui::transform::{TransformFields, TransformRow};
use craft_ui::contract::Bind;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::{Fixture, Room, trial};
use egui::Event;

const START: Rect = Rect::new(0.0, 0.0, 200.0, 100.0);
const NOTE: &str = "The displayed bounds are approximate.";
const FIELDS: [&str; 7] = ["X position", "Y position", "Width", "Height", "Angle", "Horizontal skew", "Vertical skew"];

/// The fields of a plain box in the panel or the bar form, with `note` when given.
fn fields(bar: bool, note: Option<&'static str>) -> Fixture {
    let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let fields = TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked));
        let fields = if bar { fields.bar() } else { fields };
        let fields = match note {
            Some(note) => fields.note(note),
            None => fields,
        };
        let _ = fields.show(ui);
    });
    fixture.in_room(Room::Window);
    fixture.settle();
    fixture
}

/// The texts the pass adds while the pointer rests on the field named `label`: its tooltip.
fn tooltip(fixture: &mut Fixture, label: &str) -> Vec<String> {
    fixture.frame(vec![Event::PointerGone]);
    fixture.advance(DELAY);
    fixture.settle();
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"));
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![Event::PointerMoved(field.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect()
}

#[trial]
fn every_number_field_shows_the_note_as_its_tooltip_and_description() {
    for bar in [false, true] {
        let mut noted = fields(bar, Some(NOTE));
        let mut plain = fields(bar, None);
        for label in FIELDS {
            let field = noted.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"));
            assert_eq!(noted.tree().description_of(field.node), Some(NOTE), "bar={bar}: {label} carries the note as its description");
            let tip = tooltip(&mut noted, label);
            assert!(tip.iter().any(|text| text == NOTE), "bar={bar}: {label} shows the note as its tooltip: {tip:?}");

            let field = plain.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"));
            assert_eq!(plain.tree().description_of(field.node), None, "bar={bar}: {label} has no description without a note");
            let tip = tooltip(&mut plain, label);
            assert!(tip.is_empty(), "bar={bar}: {label} shows no tooltip without a note: {tip:?}");
        }
    }
}

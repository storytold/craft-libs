//! A row whose control cannot sit beside its group's label column puts the control under its label; the other rows
//! decide from their own controls. Where the column alone is too wide for the room every row stacks, and the rows
//! measured before the widest label take the stacked height too.

use super::kit::Wide;
use craft_theme::Size;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;

/// The rows of the group, with the widest label last, and the value each field shows.
const ROWS: [(&str, f64); 3] = [("Width", 11.0), ("Corner radius", 22.0), ("Maximum number of layers", 33.0)];

fn control(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} names its control")).rect
}

fn caption(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text:?} is painted"))
}

/// In a group 240 pt wide, the last row's label is too wide to sit beside a control, so every row stacks. Each field
/// shows under its label and above the next row, and its value shows whole, not clipped to the row it measured
/// beside a narrower column.
#[trial]
fn every_row_of_a_group_that_stacks_takes_the_stacked_height() {
    let mut fixture = Fixture::new(|ui| {
        FieldGroup::new("Shape").show(ui, |ui, _| {
            for (name, value) in ROWS {
                Field::new(name).show(ui, |ui, _| NumberField::new(name, Bind::given(Some(value))).show(ui));
            }
        });
    });
    fixture.room(Vec2::new(240.0, 600.0)).density(Size::Comfortable);
    fixture.settle();
    let mut above = f32::NEG_INFINITY;
    for (name, value) in ROWS {
        let (label, field) = (caption(&fixture, name), control(&fixture, name));
        assert!(label.max.y <= field.min.y + SLACK, "{name}'s field shows under its label: {label:?} {field:?}");
        assert!(label.min.y >= above - SLACK, "{name}'s row starts under the field before: {label:?} {above}");
        above = field.max.y;
        let digits = format!("{value}");
        let texts = fixture.texts();
        let run = texts.iter().find(|run| run.text.starts_with(&digits)).unwrap_or_else(|| panic!("{digits:?} is painted: {texts:?}"));
        assert!(
            run.clip.min.y <= run.rect.min.y + SLACK && run.clip.max.y >= run.rect.max.y - SLACK,
            "{name}'s value shows whole: {:?} under the clip {:?}",
            run.rect,
            run.clip
        );
    }
}

/// The first row's control shrinks to a few points; the second row's three buttons cannot sit beside the column in a
/// narrow room. There only the second row stacks and the first keeps its control beside its label; in a wide room
/// both sit beside one column.
#[trial]
fn only_the_row_whose_control_cannot_sit_beside_the_column_stacks() {
    let wide = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&wide);
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Group").show(ui, |ui, _| {
            Field::new("Width").show(ui, |ui, _| held.set(Wide::new().show(ui).rect));
            Field::new("Actions").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    for name in ["Alpha", "Bravo", "Charlie"] {
                        Button::new(name).show(ui);
                    }
                });
            });
        });
    });
    // At 170 the buttons are too wide beside the column in a square theme too, where they have less padding than capsules.
    for (room, stacked) in [(170.0, true), (600.0, false)] {
        fixture.room(Vec2::new(room, 400.0));
        fixture.settle();
        let (label, field) = (caption(&fixture, "Width"), wide.get());
        assert!(field.left() > label.right(), "at {room} the shrinking control sits beside its label: {label:?} {field:?}");
        let (label, field) = (caption(&fixture, "Actions"), control(&fixture, "Alpha"));
        match stacked {
            true => assert!(
                label.max.y <= field.min.y + SLACK && (field.left() - label.left()).abs() <= SLACK,
                "at {room} the buttons show under their label, at the row's start: {label:?} {field:?}"
            ),
            false => assert!(
                field.left() > label.right() && (field.left() - wide.get().left()).abs() <= SLACK,
                "at {room} the buttons sit beside their label, on the column's edge: {label:?} {field:?}"
            ),
        }
    }
}

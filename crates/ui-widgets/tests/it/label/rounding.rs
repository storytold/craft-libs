//! A field as wide as its content is placed at a width rounded to egui's layout grid, which can be a hair narrower than
//! its label, gap and control measured. The label keeps the place it was measured in.

use super::kit::Fixed;
use craft_i18n::Direction;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{FieldLayout, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::Field;
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const NAME: &str = "Stroke width";
/// How far two edges may differ and still line up, in points.
const SLACK: f32 = 0.5;
/// How many widths a trial steps through: together they cover one step of egui's layout grid (1/32 pt), so the row of
/// at least one of them rounds down.
const WIDTHS: u8 = 8;

/// The label and the control of a content-sized field laid out as `layout`, whose control is `step` parts of a grid
/// step wider than 100 pt, in a bar or in a plain stack.
fn field(layout: FieldLayout, in_bar: bool, step: u8, direction: Direction, pixels_per_point: f32) -> (Rect, Rect) {
    let width = 100.0 + f32::from(step) / (32.0 * f32::from(WIDTHS));
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let row = |ui: &mut Ui| {
            Field::new(NAME).layout(layout).sizing(Sizing::Content).show(ui, |ui, _| held.set(Fixed::new(width).show(ui).rect));
        };
        if in_bar {
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| row(ui));
        } else {
            Stack::new().show(ui, |ui, _| row(ui));
        }
    });
    fixture.room(Vec2::new(600.0, 200.0)).pixels_per_point(pixels_per_point).direction(direction);
    fixture.settle();
    let label = fixture.texts().iter().find(|run| run.text == NAME).map(|run| run.rect).unwrap_or_else(|| panic!("{NAME:?} is painted"));
    (label, shown.get())
}

/// A label beside its control stays beside it, in either direction and at either scale, whatever fraction of a point
/// the control's width ends in.
#[trial]
fn a_label_stays_beside_a_control_whose_row_rounds_down() {
    for (in_bar, direction, scale) in
        [(true, Direction::Rtl, 1.0), (true, Direction::Ltr, 2.0), (false, Direction::Rtl, 2.0), (false, Direction::Ltr, 1.0)]
    {
        for step in 0..WIDTHS {
            let (label, control) = field(FieldLayout::Beside, in_bar, step, direction, scale);
            let beside = if direction.is_rtl() { control.right() <= label.left() + SLACK } else { control.left() >= label.right() - SLACK };
            assert!(
                beside,
                "in a bar: {in_bar}, {direction:?}, scale {scale}, step {step}: the label sits beside its control: {label:?} {control:?}"
            );
        }
    }
}

/// A label after its control stays on one line there: its text is no taller than the same text beside a control.
#[trial]
fn a_label_after_a_control_whose_row_rounds_down_stays_on_one_line() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let line = field(FieldLayout::Beside, false, 0, direction, 1.0).0.height();
        for step in 0..WIDTHS {
            let (label, control) = field(FieldLayout::After, false, step, direction, 1.0);
            assert!(label.height() < line * 1.5, "{direction:?}, step {step}: the label shows on one line: {label:?}, a line is {line}");
            let after = if direction.is_rtl() { label.right() <= control.left() + SLACK } else { label.left() >= control.right() - SLACK };
            assert!(after, "{direction:?}, step {step}: the label starts after its control: {label:?} {control:?}");
        }
    }
}

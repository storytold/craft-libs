//! A grid resolves its `Controls` and `Toggle` columns from the control height, as a table does.

use craft_behavior::ColumnWidth;
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::Cell;
use std::rc::Rc;

static COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Controls(2.0), ColumnWidth::fill(1.0)];

#[trial]
fn a_controls_column_is_that_many_control_heights_wide() {
    let seen = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut cell = 0.0;
        let mut button = 0.0;
        Grid::new(&COLUMNS).fill_width().show(ui, |ui, _| {
            cell = Stack::new().fill_width().show(ui, |ui, _| {}).output.rect.width();
            button = Button::new("Apply").show(ui).rect.height();
        });
        out.set((cell, button));
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let (cell, control) = seen.get();
    assert!(control > 0.0 && (cell - 2.0 * control).abs() <= 0.5, "the column is two control heights: column {cell}, control {control}");
}

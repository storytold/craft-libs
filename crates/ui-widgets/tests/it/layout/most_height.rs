//! A row with a most height (`MostHeight::Share`) takes its content height while its content fits the share of the
//! room its flow offers, and stops at that share when its content is taller: a 2D view's panel row leaves the rest of a
//! short view to the picture.

use craft_ui::buttons::Button;
use craft_ui::contract::{MostHeight, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(400.0, 600.0);
const SHARE: f32 = 0.25;

/// The rect of a row of most height `SHARE` holding a scrolling stack of `rows` buttons, from the last real run.
fn row(rows: usize) -> Rect {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let shown = Row::new().fill_width().most_height(MostHeight::Share(SHARE)).show(ui, |ui, _| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    for row in 0..rows {
                        Button::new(format!("Row {row}")).show(ui);
                    }
                });
            });
            if !ui.is_sizing_pass() {
                out.set(shown.output.rect);
            }
        });
    });
    fixture.room(ROOM).settle();
    seen.get()
}

#[trial]
fn a_rows_most_height_is_its_content_height_up_to_a_share_of_the_room() {
    let (short, tall) = (row(1), row(40));
    assert!(short.height() > 0.0 && tall.height() > 0.0, "both rows show: {short:?}, {tall:?}");
    assert!(short.height() < tall.height(), "a row whose content fits takes its content height: {short:?} against {tall:?}");
    assert!(tall.height() <= ROOM.y * SHARE + 0.5, "a taller content stops at the share of the room: {tall:?}");
}

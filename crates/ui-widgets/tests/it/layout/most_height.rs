//! A row with a most height (`MostHeight::Share`) takes its content height while its content fits the share of the
//! room its flow offers, and stops at that share when its content is taller: a 2D view's panel row leaves the rest of a
//! short view to the picture.

use craft_ui::buttons::Button;
use craft_ui::contract::{LeastHeight, MostHeight, Scroll, Show as _, ShowContainer as _};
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

/// The rect of a share row of least height `LeastHeight::ViewPanels` holding `rows` buttons, under a filling stack in a
/// `room` high view of the size set `density`, from the last real run; and the height the role names there.
fn panel_row(rows: usize, room: f32, density: craft_theme::Size) -> (Rect, f32) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, 0.0)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let least = LeastHeight::ViewPanels.points(&craft_ui::runtime::env::Env::of(ui).tokens);
        Stack::new().fill().show(ui, |ui, _| {
            Stack::new().fill().show(ui, |ui, _| Button::new("Picture").show(ui));
            let shown = Row::new().fill_width().most_height(MostHeight::Share(SHARE)).least_height(LeastHeight::ViewPanels).show(ui, |ui, _| {
                Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    for row in 0..rows {
                        Button::new(format!("Row {row}")).show(ui);
                    }
                });
            });
            if !ui.is_sizing_pass() {
                out.set((shown.output.rect, least));
            }
        });
    });
    fixture.density(density).room(Vec2::new(ROOM.x, room)).settle();
    seen.get()
}

/// A view's panel row keeps the role's height in each size set while its content is shorter, and grows past it only
/// for taller content, up to its share.
#[trial]
fn a_view_panel_rows_least_height_follows_the_size_set_and_taller_content_grows_it() {
    use craft_theme::Size;
    let tall_room = 2000.0;
    let (compact, compact_least) = panel_row(1, tall_room, Size::Compact);
    let (comfortable, comfortable_least) = panel_row(1, tall_room, Size::Comfortable);
    assert!(compact_least < comfortable_least, "the role follows the size set: {compact_least} against {comfortable_least}");
    for (rect, least) in [(compact, compact_least), (comfortable, comfortable_least)] {
        assert!((rect.height() - least).abs() < 0.5, "a row of short content is as tall as the role: {rect:?} for {least}");
    }
    let (tall, _) = panel_row(40, tall_room, Size::Compact);
    assert!(tall.height() > compact.height() + 1.0, "taller content grows the row past the role: {tall:?} against {compact:?}");
    assert!(tall.height() <= tall_room * SHARE + 0.5, "and stops at its share: {tall:?}");
}

#[trial]
fn a_rows_most_height_is_its_content_height_up_to_a_share_of_the_room() {
    let (short, tall) = (row(1), row(40));
    assert!(short.height() > 0.0 && tall.height() > 0.0, "both rows show: {short:?}, {tall:?}");
    assert!(short.height() < tall.height(), "a row whose content fits takes its content height: {short:?} against {tall:?}");
    assert!(tall.height() <= ROOM.y * SHARE + 0.5, "a taller content stops at the share of the room: {tall:?}");
}

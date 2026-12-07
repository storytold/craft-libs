//! `PlaceMarks`: the pick tool's cursor over the picture, only while picking.

use craft_behavior::{Cursor, IconId, PaintedCursor};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Mark, MarkLine, PlaceMarks};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use egui::{Rect, Ui, Vec2, pos2};

const PICTURE: Rect = Rect { min: pos2(10.0, 10.0), max: pos2(210.0, 110.0) };

fn eyedropper() -> Cursor {
    Cursor::from(PaintedCursor::tool(IconId::new("eyedropper"), Vec2::new(2.0, 22.0), None))
}

/// The cursor requested with the pointer over the picture.
fn cursor_over(picking: bool) -> Option<Cursor> {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let marks = vec![Mark::new(Rect::from_min_max(pos2(20.0, 20.0), pos2(60.0, 40.0)), MarkLine::Solid)];
        PlaceMarks::new(marks).picking(picking).cursor(eyedropper()).show_at(ui, PICTURE);
    };
    frames.frame(vec![], &mut show);
    frames.frame(vec![moved(PICTURE.center())], &mut show);
    frames.frame(vec![], &mut show);
    craft_ui::runtime::cursor::current(&frames.ctx)
}

#[trial]
fn the_picture_shows_the_tools_cursor_only_while_picking() {
    assert_eq!(cursor_over(true), Some(eyedropper()), "the eyedropper over the picture while picking");
    assert_ne!(cursor_over(false), Some(eyedropper()), "no cursor of its own when not picking");
}

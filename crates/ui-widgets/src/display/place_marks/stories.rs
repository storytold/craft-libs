//! Stories of `PlaceMarks`.

use super::{Mark, MarkLine, PlaceMarks};
use crate::buttons::Button;
use crate::contract::{Show as _, ShowContainer as _};
use crate::layout_components::Row;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// Three buttons, each outlined in one line kind, and the last one's tag.
#[story(PlaceMarks, covers = [Default], drive = Drive::Never)]
fn place_marks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown =
        Row::new().show(ui, |ui, _| [Button::new("Picked").show(ui).rect, Button::new("Uses").show(ui).rect, Button::new("Changed").show(ui).rect]);
    // A measuring run of the row shows no buttons.
    let Some([picked, uses, changed]) = shown.inner else { return shown.output.into() };
    let marks = vec![Mark::new(picked, MarkLine::Solid), Mark::new(uses, MarkLine::Dashed), Mark::new(changed, MarkLine::Dotted)];
    PlaceMarks::new(marks).tag((changed, "Button".to_owned())).show_over(ui, shown.output.rect).into()
}

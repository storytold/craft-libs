//! Stories of `SelectableText`.

use super::SelectableText;
use crate::contract::Show as _;
use crate::display::Elide;
use crate::primitives::Span;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const LONG: &str = "A name that runs on well past the end of the field, so the field scrolls its text under the caret";
/// A room that holds the start of `LONG` and not the rest.
const ELIDED_ROOM: f32 = 240.0;

#[story(SelectableText<'static>, covers = [Default], drive = Drive::Never)]
fn selectable_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SelectableText::new("Path", "/projects/poster.indd").show(ui).into()
}

#[story(SelectableText<'static>, covers = [LongText], drive = Drive::Never)]
fn selectable_text_long(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SelectableText::new("Path", LONG).show(ui).into()
}

/// A path too long for its room ends in an ellipsis; it shows whole in its tooltip, and a selection copies it whole.
#[story(SelectableText<'static>, covers = [], drive = Drive::Never)]
fn selectable_text_elided(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(ELIDED_ROOM.min(ui.available_width()));
        SelectableText::new("Path", LONG).elide(Elide::End).show(ui)
    })
    .into()
}

#[story(SelectableText<'static>, covers = [], drive = Drive::Never)]
fn selectable_text_styled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let spans = vec![
        Span::new(".title").strong(),
        Span::new(" {\n  "),
        Span::new("font-size").muted(),
        Span::new(": 12px;\n  "),
        Span::new("fill").muted(),
        Span::new(": #336699;\n}\n"),
        Span::new("#frame > .caption").strong(),
        Span::new(" {\n  "),
        Span::new("opacity").muted(),
        Span::new(": 0.5;\n}"),
    ];
    SelectableText::spans("Rules", spans).mono().multiline().show(ui).into()
}

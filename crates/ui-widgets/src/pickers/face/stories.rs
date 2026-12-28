//! Stories of `SelectFace`.

use super::{FaceKind, SelectFace};
use crate::contract::Show as _;
use crate::list::ThumbAspect;
use crate::testing::pictures::StoryPictures;
use crate::testing::{StoryData, StoryOutput, story};
use egui::Ui;

#[story(SelectFace<'static>, covers = [Default])]
fn face_with_thumbnail_and_name(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SelectFace::new("Soft light").thumb(ThumbAspect::SQUARE, StoryPictures::of(ui.ctx()).thumb(1)).show(ui).into()
}

#[story(SelectFace<'static>, covers = [])]
fn face_with_thumbnail_alone(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SelectFace::new("Soft light").thumb(ThumbAspect::new(3, 2), StoryPictures::of(ui.ctx()).thumb(1)).name(false).show(ui).into()
}

/// A card: the thumbnail, the name over its muted detail, and no chevron.
#[story(SelectFace<'static>, covers = [])]
fn face_card(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SelectFace::new("Soft light")
        .kind(FaceKind::Card)
        .detail("Round tip, 40% hardness")
        .thumb(ThumbAspect::SQUARE, StoryPictures::of(ui.ctx()).thumb(1))
        .show(ui)
        .into()
}

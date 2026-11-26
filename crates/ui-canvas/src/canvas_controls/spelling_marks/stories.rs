//! Stories of spelling marks in document coordinates.
use super::SpellingMarks;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(SpellingMarks<'static>, covers = [Default], drive = Drive::Never)]
fn one_word(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F7")
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn wrapped_words(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F7")
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn rotated_text(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F7")
}

#[story(SpellingMarks<'static>, covers = [], drive = Drive::Never)]
fn zoomed(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("cv.F7")
}

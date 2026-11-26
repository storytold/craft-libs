//! Stories of `CheckSpellingDialog`.

use super::{CheckSpellingDialog, SpellingItem};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

fn items() -> Vec<SpellingItem> {
    vec![
        SpellingItem::new(1, 0..3, "teh", vec!["the".to_owned(), "tea".to_owned()]),
        SpellingItem::new(1, 4..11, "recieve", vec!["receive".to_owned()]),
    ]
}

#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_with_suggestions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    data.value("suggestions", CheckSpellingDialog::new(items())).show(ui).into()
}

#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_in_context(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let item = SpellingItem::new(1, 6..9, "teh", vec!["the".to_owned(), "tea".to_owned()]).context("I saw ", " cat on the mat.");
    data.value("context", CheckSpellingDialog::new(vec![item])).show(ui).into()
}

#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_complete(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    data.value("complete", CheckSpellingDialog::new(Vec::new())).show(ui).into()
}

/// A repeated word offers Delete instead of Change.
#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_repeated_word(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("dl.F15")
}

/// A document-wide check without the layer checkbox.
#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_whole_document(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("dl.F16")
}

/// The modeless spelling dialog leaves the document editable.
#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_modeless(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("dl.F18")
}

//! Stories of `CheckSpellingDialog`.

use super::{CheckSpellingDialog, SpellingItem, SpellingScope};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, clicked};
use craft_ui::dialog::stories::hosted;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use craft_ui::text::TextField;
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
fn check_spelling_repeated_word(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    open_spelling(ui, data, || {
        let item = SpellingItem::new(1, 11..14, "the", Vec::new()).repeated(10..14).context("We saw the ", " cat.");
        CheckSpellingDialog::new(vec![item]).note("Delete removes the repeated word and its preceding space.")
    })
}

/// A document-wide check without the layer checkbox.
#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_whole_document(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    open_spelling(ui, data, || CheckSpellingDialog::new(items()).scope(SpellingScope::Document).note("Checking the whole document."))
}

/// The modeless spelling dialog leaves the document editable.
#[story(CheckSpellingDialog, covers = [], drive = Drive::Never)]
fn check_spelling_modeless(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    TextField::new("Document", data.bind("document", "The cat sat on the mat.".to_owned())).show(ui);
    open_spelling(ui, data, || CheckSpellingDialog::new(items()).modeless())
}

fn open_spelling(ui: &mut Ui, data: &mut StoryData, open: impl FnOnce() -> CheckSpellingDialog) -> StoryOutput {
    let opened = data.value("open", false);
    if clicked(&Button::new("Check Spelling…").show(ui)) {
        *opened = true;
    }
    hosted(ui, data, (), open)
}

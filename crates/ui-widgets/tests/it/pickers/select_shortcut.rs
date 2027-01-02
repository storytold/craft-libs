//! An entry's shortcut text shows in the open list at the end of its row and reads after the label in the row's
//! accessible name; the closed field keeps the label alone.

use craft_ui::contract::{Entry, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::Ui;

/// A select holding Two, whose shortcut is Alt+3; One has none.
fn select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two").shortcut("Alt+3")];
    Select::new("Pick", data.bind("value", 2u8), &entries).show(ui).into()
}

#[trial]
fn an_entry_shortcut_shows_after_its_label_in_the_open_list_and_in_its_name() {
    let mut fixture = Fixture::story(&Story::new("select_shortcut", select));
    fixture.settle();
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().filter(|run| run.text == text).map(|run| run.rect).collect::<Vec<_>>();
    assert!(painted(&fixture, "Alt+3").is_empty(), "the closed field shows the label without the shortcut");
    let face = painted(&fixture, "Two");
    assert_eq!(face.len(), 1, "the closed field shows the held entry's label");

    let field = fixture.by_label("Pick").expect("the select is named Pick");
    fixture.click(&field).settle();
    let names: Vec<String> =
        fixture.by_role(Role::LIST_BOX_OPTION).iter().filter_map(|option| fixture.tree().name_of(option.node).map(str::to_owned)).collect();
    assert_eq!(names, ["One", "Two, Alt+3"], "the shortcut follows the label in the option's name, and only where one is set");

    let keys = painted(&fixture, "Alt+3");
    assert_eq!(keys.len(), 1, "the open list shows the shortcut once");
    let label = painted(&fixture, "Two").into_iter().find(|rect| !face.contains(rect)).expect("the open list shows the entry's label");
    assert!(keys[0].left() >= label.right(), "the shortcut {:?} stands after the label {label:?}", keys[0]);
    assert!(keys[0].y_range().intersects(label.y_range()), "on the label's row: {:?} and {label:?}", keys[0]);
}

/// A shortcut that is a word shows and reads in the scope's language; a spoken form replaces the shown text in the
/// option's name only.
#[trial]
fn a_shortcut_word_shows_translated_and_a_spoken_form_reads_in_the_name_only() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::runtime::env::{Label, WordsOverride, with_env};
    const KEYS: Word = Word::keyed("selectShortcutTrial.keys", "Keys");
    fn story(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(WordRows::new().row(KEYS, "Tasten"))),
            |ui| {
                let entries = [Entry::new(1u8, "One").shortcut(Label::Word(KEYS)), Entry::new(2u8, "Two").shortcut("⌥3").spoken_shortcut("Option+3")];
                Select::new("Pick", data.bind("value", 2u8), &entries).show(ui).into()
            },
        )
    }
    let mut fixture = Fixture::story(&Story::new("select_shortcut_words", story));
    fixture.settle();
    let field = fixture.by_label("Pick").expect("the select is named Pick");
    fixture.click(&field).settle();
    let names: Vec<String> =
        fixture.by_role(Role::LIST_BOX_OPTION).iter().filter_map(|option| fixture.tree().name_of(option.node).map(str::to_owned)).collect();
    assert_eq!(names, ["One, Tasten", "Two, Option+3"], "the word reads translated and the spoken form replaces the shown text");
    let shown = |text: &str| fixture.texts().iter().any(|run| run.text == text);
    assert!(shown("Tasten") && !shown("Keys"), "the word shows translated");
    assert!(shown("⌥3") && !shown("Option+3"), "the list shows the shortcut text, not its spoken form");
}

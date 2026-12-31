//! A mixed Select shows a word in place of a pick and reads that word as its accessible value; a host may name the
//! word, and a select that names none keeps the pickers' own.

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, trial};

/// The face texts and the accessible value of a mixed select, with `word` as its mixed label when given.
fn mixed_select(word: Option<&'static str>) -> (Vec<String>, Option<String>) {
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
        let select = Select::new("Pick", Bind::given(Mixed::<u8>::Mixed), &entries);
        match word {
            Some(word) => select.mixed_label(word).show(ui),
            None => select.show(ui),
        };
    });
    fixture.settle();
    let texts = fixture.texts().iter().map(|run| run.text.clone()).collect();
    let node = fixture.by_role(Role::COMBO_BOX).first().expect("the field").node;
    (texts, fixture.tree().value_of(node).map(str::to_owned))
}

#[trial]
fn a_mixed_select_reads_the_word_its_face_shows() {
    let (texts, value) = mixed_select(None);
    let value = value.filter(|value| !value.is_empty()).expect("a mixed select has an accessible value");
    assert!(texts.contains(&value), "the accessible value {value:?} is the word on the face {texts:?}");
}

#[trial]
fn a_host_names_the_word_a_mixed_select_shows_and_others_keep_theirs() {
    let (texts, value) = mixed_select(Some("Several"));
    assert!(texts.iter().any(|text| text == "Several"), "the face shows the host's word: {texts:?}");
    assert_eq!(value.as_deref(), Some("Several"), "and reads it as the accessible value");

    let (plain, plain_value) = mixed_select(None);
    assert!(!plain.iter().any(|text| text == "Several"), "a select without the word keeps its own: {plain:?}");
    assert_ne!(plain_value.as_deref(), Some("Several"));
}

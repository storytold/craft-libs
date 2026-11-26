//! The Language menu: each language shows in its own name, and exactly the current choice is the checked row.

use craft_menu::{LanguageChoice, LanguageLabels, LanguageMenu, LanguageRow, Node};
use craft_ui::testing::trial;

fn rows() -> Vec<LanguageRow> {
    [("en", "English"), ("es", "Español"), ("uk", "Українська")].into_iter().map(|(code, name)| LanguageRow { code: code.into(), name: name.into() }).collect()
}

/// The (code, label, checked) of each language row; the Automatic row carries the code `auto`.
fn listed(current: LanguageChoice) -> Vec<(String, String, Option<bool>)> {
    LanguageMenu::new(rows(), current)
        .items(&LanguageLabels::default())
        .into_iter()
        .filter_map(|node| match node {
            Node::Item(item) => Some((item.command.params["lang"].as_str()?.to_owned(), item.label.to_string(), item.kind.checked())),
            _ => None,
        })
        .collect()
}

fn checked(rows: &[(String, String, Option<bool>)]) -> Vec<&str> {
    rows.iter().filter(|(_, _, on)| *on == Some(true)).map(|(code, _, _)| code.as_str()).collect()
}

fn names(rows: &[(String, String, Option<bool>)]) -> Vec<String> {
    rows.iter().filter(|(code, _, _)| code != "auto").map(|(_, label, _)| label.clone()).collect()
}

/// Choosing a language checks its row and no other, and the labels do not follow the choice: a reader who cannot read
/// the current language still finds their own.
#[trial]
fn the_current_language_is_the_one_checked_row_and_the_names_stay_their_own() {
    let spanish = listed(LanguageChoice::Code("es".into()));
    assert_eq!(checked(&spanish), ["es"], "only the current language is checked: {spanish:?}");
    let automatic = listed(LanguageChoice::Automatic);
    assert_eq!(checked(&automatic), ["auto"], "Automatic alone is checked when it is the choice: {automatic:?}");
    assert_eq!(names(&spanish), names(&automatic), "the language names do not change with the choice");
    assert!(names(&spanish).iter().any(|name| name == "Українська"), "a language shows in its own name: {spanish:?}");
}

//! Check Spelling's Ignore and restart, and its keys: Enter and Escape are Done (#14179 in storytold/photocraft).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_text::ui::spelling::{CheckSpellingDialog, SpellingAction, SpellingItem, SpellingScope};
use craft_ui::contract::Role;
use craft_ui::dialog::StackDialog as _;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::json;

fn items() -> Vec<SpellingItem> {
    vec![
        SpellingItem::new(1, 0..3, "teh", vec!["the".to_owned(), "tea".to_owned()]),
        SpellingItem::new(1, 4..11, "recieve", vec!["receive".to_owned()]),
    ]
}

#[trial]
fn only_the_current_item_with_a_language_shows_its_label() {
    for scope in [SpellingScope::Layers, SpellingScope::Document] {
        let mut listed = items();
        listed[0] = listed[0].clone().language_label("Language: German");
        let mut dialog = CheckSpellingDialog::new(listed).scope(scope);
        let mut fixture = Fixture::new(move |ui| {
            dialog.show(ui);
        });
        fixture.settle();
        assert!(fixture.by_label("Language: German").is_some());
        let ignore = fixture.by_label("Ignore").expect("the Ignore button");
        fixture.click(&ignore).settle();
        assert!(fixture.by_label("Language: German").is_none(), "the next item has no language label");
    }
}

#[trial]
fn ignore_reports_its_item_and_restart_shows_the_first_item() {
    let dialog = Rc::new(RefCell::new(CheckSpellingDialog::new(items())));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().show(ui);
    });
    fixture.settle();
    let ignore =
        fixture.by_role(Role::BUTTON).into_iter().find(|button| fixture.tree().name_of(button.node) == Some("Ignore")).expect("the Ignore button");
    fixture.click(&ignore).settle();
    assert_eq!(dialog.borrow_mut().take_action(), Some(SpellingAction::Ignore(items()[0].clone())));
    let word = |dialog: &Rc<RefCell<CheckSpellingDialog>>| dialog.borrow().json_fields().expect("fields")["word"].clone();
    assert_eq!(word(&dialog), json!("recieve"), "Ignore moves on");

    dialog.borrow_mut().set_items(items());
    assert_eq!(word(&dialog), json!("recieve"), "set_items keeps the position");
    dialog.borrow_mut().restart(items());
    assert_eq!(word(&dialog), json!("teh"), "restart shows the first item");
    assert_eq!(dialog.borrow().json_fields().expect("fields")["changeTo"], json!("the"), "with its first suggestion");
}

#[trial]
fn restarting_drops_a_change_waiting_on_the_previous_word() {
    let dialog = Rc::new(RefCell::new(CheckSpellingDialog::new(items())));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().show(ui);
    });
    fixture.settle();
    let change = fixture.by_label("Change").expect("the Change button");
    fixture.click(&change).settle();
    let next = SpellingItem::new(2, 0..3, "adn", vec!["and".to_owned()]);
    dialog.borrow_mut().restart(vec![next.clone()]);
    assert!(dialog.borrow_mut().take_action().is_none(), "the previous word's change is discarded");
    fixture.settle();
    let change = fixture.by_label("Change").expect("the restarted Change button");
    fixture.click(&change).settle();
    assert_eq!(dialog.borrow_mut().take_action(), Some(SpellingAction::Change { item: next, to: "and".to_owned() }));
}

/// A fixture showing the dialog, with whether it has closed.
fn shown() -> (Fixture, Rc<RefCell<CheckSpellingDialog>>, Rc<Cell<bool>>) {
    let dialog = Rc::new(RefCell::new(CheckSpellingDialog::new(items())));
    let closed = Rc::new(Cell::new(false));
    let (shown, ended) = (dialog.clone(), closed.clone());
    let mut fixture = Fixture::new(move |ui| {
        if shown.borrow_mut().show(ui).closed.is_some() {
            ended.set(true);
        }
    });
    fixture.settle();
    (fixture, dialog, closed)
}

/// Focuses Change To and types into it, so the keys after go to the field.
fn type_in_change_to(fixture: &mut Fixture, dialog: &Rc<RefCell<CheckSpellingDialog>>) {
    let field = fixture.by_label("Change To:").expect("the Change To field");
    fixture.click(&field).settle();
    fixture.type_text("x").settle();
    assert_eq!(dialog.borrow().json_fields().expect("fields")["changeTo"], json!("thex"), "Change To has the focus");
}

// Done is the default button: Enter in Change To closes the dialog and does not change the word.
#[trial]
fn enter_in_change_to_is_done_and_changes_nothing() {
    let (mut fixture, dialog, closed) = shown();
    type_in_change_to(&mut fixture, &dialog);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(closed.get(), "Enter in Change To closes the dialog");
    assert_eq!(dialog.borrow_mut().take_action(), None, "and does not change the word");
}

#[trial]
fn enter_with_nothing_focused_is_done() {
    let (mut fixture, dialog, closed) = shown();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(closed.get(), "Enter closes the dialog");
    assert_eq!(dialog.borrow_mut().take_action(), None, "as Done, with no action");
}

#[trial]
fn escape_in_change_to_is_done() {
    let (mut fixture, dialog, closed) = shown();
    type_in_change_to(&mut fixture, &dialog);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(closed.get(), "Escape in Change To closes the dialog");
    assert_eq!(dialog.borrow_mut().take_action(), None, "with no action");
}

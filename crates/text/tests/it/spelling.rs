//! Check Spelling's Ignore and restart, and its keys: Enter and Escape are Done (#14179 in storytold/photocraft). Also
//! `CheckSpellingDialog::current`: the misspelling the dialog is showing, so the app can highlight it while the dialog
//! walks the list (photocraft #14188). The list and the button actions stay as they are around it. What Change To
//! holds and when it takes the keyboard (photocraft #14181), and a locked Check All Layers: greyed and unticked for a
//! check the app scoped itself, keeping the remembered state (photocraft #14186).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_text::ui::spelling::{CheckSpellingDialog, SpellingAction, SpellingItem, SpellingScope};
use craft_ui::contract::Role;
use craft_ui::dialog::StackDialog as _;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Rect};
use serde_json::json;

/// Two misspellings in two text objects.
fn two_documents() -> Vec<SpellingItem> {
    vec![
        SpellingItem::new(7, 4..7, "teh", vec!["the".to_owned(), "tea".to_owned()]),
        SpellingItem::new(9, 20..27, "recieve", vec!["receive".to_owned()]),
    ]
}

/// A fixture showing `dialog`, and the dialog itself for reading `current` between the frames.
fn shown_dialog(dialog: CheckSpellingDialog) -> (Fixture, Rc<RefCell<CheckSpellingDialog>>) {
    let dialog = Rc::new(RefCell::new(dialog));
    let shared = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shared.borrow_mut().show(ui);
    });
    fixture.idle(30);
    (fixture, dialog)
}

fn press(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}

#[trial]
fn current_is_the_word_the_dialog_opens_on_and_none_when_nothing_is_left() {
    let (_, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()));
    assert_eq!(dialog.borrow().current().map(|item| (item.object, item.range.clone(), item.word.clone())), Some((7, 4..7, "teh".to_owned())));
    assert!(CheckSpellingDialog::new(Vec::new()).current().is_none(), "an empty list shows no word");
}

#[trial]
fn ignore_moves_current_to_the_next_word_and_past_the_end_is_none() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()));
    press(&mut fixture, "Ignore");
    assert_eq!(dialog.borrow().current().map(|item| (item.object, item.range.clone(), item.word.clone())), Some((9, 20..27, "recieve".to_owned())));
    // Ignore also reports the word it moved past (next's action rule for the button).
    let action = dialog.borrow_mut().take_action();
    assert!(
        matches!(action, Some(SpellingAction::Ignore(ref item)) if item.word == "teh" && item.object == 7),
        "Ignore reports the word it moved past: {action:?}"
    );
    press(&mut fixture, "Ignore");
    assert_eq!(dialog.borrow().current(), None, "the walk has passed the end of the list");
    // The list is untouched around this reader: Ignore keeps the words listed.
    assert_eq!(dialog.borrow().items().len(), 2, "Ignore keeps the listed words");
}

#[trial]
fn after_an_action_the_kept_position_makes_current_the_next_misspelling() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()));
    // Change on the first word: the app replaces it and lists again without it, and `set_items` keeps the position.
    press(&mut fixture, "Change");
    let action = dialog.borrow_mut().take_action();
    assert!(
        matches!(action, Some(SpellingAction::Change { ref item, .. }) if item.word == "teh" && item.object == 7),
        "Change hands the app the first item: {action:?}"
    );
    dialog.borrow_mut().set_items(vec![two_documents().remove(1)]);
    assert_eq!(
        dialog.borrow().current().map(|item| (item.object, item.range.clone(), item.word.clone())),
        Some((9, 20..27, "recieve".to_owned())),
        "the same position is now the next misspelling"
    );
}

/// Two misspellings in one text object.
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

/// Not in Dictionary and Change To share one label column: their fields start at one edge.
#[trial]
fn the_two_word_fields_start_at_one_edge() {
    let (fixture, _) = shown_dialog(CheckSpellingDialog::new(items()));
    let start = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect.min.x;
    let (word, change_to) = (start("Not in Dictionary:"), start("Change To:"));
    assert!((word - change_to).abs() <= 0.5, "Not in Dictionary starts at {word}, Change To at {change_to}");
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

/// The suggestions list's rect in a dialog over `items`.
fn suggestions_list(items: Vec<SpellingItem>) -> Rect {
    let (fixture, _) = shown_dialog(CheckSpellingDialog::new(items));
    let list = fixture.by_role(Role::LIST).into_iter().find(|list| fixture.tree().name_of(list.node) == Some("Suggestions:"));
    list.expect("the suggestions list").rect
}

/// The suggestions list keeps five rows for a word with fewer suggestions or none, and once the check is complete.
#[trial]
fn the_suggestions_list_keeps_its_height_with_few_suggestions_or_none() {
    let suggested = |count: usize| {
        let suggestions = (0..count).map(|at| format!("word {at}")).collect();
        suggestions_list(vec![SpellingItem::new(1, 0..3, "teh", suggestions)]).height()
    };
    let five = suggested(5);
    for count in [0, 1, 4] {
        assert_eq!(suggested(count), five, "{count} suggestions");
    }
    assert_eq!(suggestions_list(Vec::new()).height(), five, "the check is complete");
    assert!(suggested(6) > five, "the list grows with more suggestions");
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

/// A word with no suggestions and one with two, in one text object (photocraft #14181).
fn unsuggested_first() -> Vec<SpellingItem> {
    vec![
        SpellingItem::new(1, 0..8, "xjqvzkwp", Vec::new()),
        SpellingItem::new(1, 9..12, "teh", vec!["the".to_owned(), "tea".to_owned()]),
        SpellingItem::new(1, 13..21, "qzxwvkjp", Vec::new()),
    ]
}

fn change_to(dialog: &Rc<RefCell<CheckSpellingDialog>>) -> serde_json::Value {
    dialog.borrow().json_fields().expect("fields")["changeTo"].clone()
}

// Change To holds the word itself when it has no suggestions, and the first suggestion otherwise: when the dialog
// opens, after Ignore and after the app lists the words again (photocraft #14181).
#[trial]
fn change_to_holds_the_word_without_suggestions() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(unsuggested_first()));
    assert_eq!(change_to(&dialog), json!("xjqvzkwp"), "opened on a word without suggestions");
    press(&mut fixture, "Ignore");
    assert_eq!(change_to(&dialog), json!("the"), "a word with suggestions keeps the first one");
    dialog.borrow_mut().set_items(vec![unsuggested_first().remove(0), unsuggested_first().remove(2)]);
    assert_eq!(change_to(&dialog), json!("qzxwvkjp"), "the list read again shows the next word without suggestions");
    // A repeated word (Delete) has nothing to change to.
    let repeated = SpellingItem::new(1, 4..7, "the", Vec::new()).repeated(3..7);
    let dialog = CheckSpellingDialog::new(vec![repeated]);
    assert_eq!(dialog.json_fields().expect("fields")["changeTo"], json!(""), "a repeated word keeps an empty field");
}

// Each time a word comes up, Change To has the keyboard with its whole text selected: typing replaces it (#14181).
#[trial]
fn change_to_takes_the_keyboard_with_its_text_selected_for_each_word() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(unsuggested_first()));
    fixture.type_text("a").settle();
    assert_eq!(change_to(&dialog), json!("a"), "typing at once replaces the opening word");

    // Ignore takes the keyboard to its button; the next word gives it back to Change To.
    press(&mut fixture, "Ignore");
    fixture.settle();
    fixture.type_text("b").settle();
    assert_eq!(change_to(&dialog), json!("b"), "typing replaces the next word's first suggestion");

    // Change: the app lists the words again and the same position now shows the next one.
    press(&mut fixture, "Change");
    let _ = dialog.borrow_mut().take_action();
    dialog.borrow_mut().set_items(vec![unsuggested_first().remove(0), unsuggested_first().remove(2)]);
    fixture.settle();
    fixture.type_text("c").settle();
    assert_eq!(change_to(&dialog), json!("c"), "typing replaces the word that came up after Change");

    // The same word stays: a click elsewhere keeps the keyboard there.
    let field = fixture.by_label("Change To:").expect("the Change To field");
    fixture.click(&field).settle();
    fixture.type_text("d").settle();
    assert_eq!(change_to(&dialog), json!("cd"), "a word that stays shown does not select the field again");
}

// Checking the text being edited greys Check All Layers and shows it unticked, while the state the dialog opened
// with is kept for the app to remember (photocraft #14186).
#[trial]
fn locked_check_all_layers_is_greyed_unticked_and_kept() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(items()).all_layers(true).all_layers_locked(true));
    let checkbox = fixture.by_label("Check All Layers").expect("the Check All Layers box");
    assert!(fixture.tree().is_disabled_key(checkbox.node), "the box is greyed");
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(false)), "and shown unticked");
    fixture.click(&checkbox).settle();
    assert_eq!(dialog.borrow_mut().take_action(), None, "a click on it asks for no new list");
    assert!(dialog.borrow().all_layers_checked(), "the remembered state is unchanged");
    assert_eq!(dialog.borrow().json_fields().expect("fields")["allLayers"], json!(false), "automation reads it unticked");
    let ctx = egui::Context::default();
    assert!(dialog.borrow_mut().set_json_field(&ctx, "allLayers", json!(false)).is_err(), "and cannot set it");
    assert!(dialog.borrow().all_layers_checked(), "the refused set changes nothing");

    // Change All stays in the edited text.
    press(&mut fixture, "Change All");
    assert!(
        matches!(dialog.borrow_mut().take_action(), Some(SpellingAction::ChangeAll { all_layers: false, .. })),
        "Change All does not reach the other layers"
    );

    // Without the lock the box is live, as before.
    let (fixture, _) = shown_dialog(CheckSpellingDialog::new(items()).all_layers(true));
    let checkbox = fixture.by_label("Check All Layers").expect("the Check All Layers box");
    assert!(!fixture.tree().is_disabled_key(checkbox.node), "the box is live");
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(true)), "and ticked");
}

/// The Check All Layers box of the shown dialog.
fn check_all_layers(fixture: &Fixture) -> Target {
    let boxes = fixture.by_role(Role::CHECK_BOX);
    boxes.into_iter().find(|check| fixture.tree().name_of(check.node) == Some("Check All Layers")).expect("the Check All Layers box")
}

/// Whether the box shows ticked, and whether it is greyed.
fn check_all_layers_shown(fixture: &Fixture) -> (Option<Mixed<bool>>, bool) {
    let check = check_all_layers(fixture);
    (fixture.tree().toggled_of(check.node), fixture.tree().is_disabled_key(check.node))
}

// photocraft#14186: a check the app scoped itself (the text being edited) greys Check All Layers and shows it unticked,
// a click on it changes nothing, and the remembered state stays on for the next check.
#[trial]
fn a_locked_check_all_layers_is_greyed_unticked_and_keeps_the_remembered_state() {
    let (unlocked, _) = shown_dialog(CheckSpellingDialog::new(two_documents()).all_layers(true));
    assert_eq!(check_all_layers_shown(&unlocked), (Some(Mixed::Same(true)), false), "unlocked, the remembered state shows ticked and enabled");

    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()).all_layers(true).all_layers_locked(true));
    assert_eq!(check_all_layers_shown(&fixture), (Some(Mixed::Same(false)), true), "locked, the box is unticked and greyed");
    let check = check_all_layers(&fixture);
    fixture.click(&check).idle(4);
    assert_eq!(check_all_layers_shown(&fixture), (Some(Mixed::Same(false)), true), "a click on the locked box changes nothing");
    assert_eq!(dialog.borrow_mut().take_action(), None, "and asks for no new search");
    assert!(dialog.borrow().all_layers_checked(), "the remembered Check All Layers state stays on");
    assert_eq!(dialog.borrow().current().map(|item| item.word.clone()), Some("teh".to_owned()), "the walk stays on the first word");
}

// The unlocked box still takes a click: it ticks and asks the app to search again (the behaviour without a lock).
#[trial]
fn an_unlocked_check_all_layers_click_relists() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()));
    let check = check_all_layers(&fixture);
    fixture.click(&check).idle(4);
    assert_eq!(dialog.borrow_mut().take_action(), Some(SpellingAction::Relist), "a click asks for a new search");
    assert!(dialog.borrow().all_layers_checked(), "and Check All Layers is on");
}

// Change All acts on the word's own text object while the box is locked, even with the remembered state on.
#[trial]
fn change_all_under_a_locked_check_all_layers_stays_in_one_text_object() {
    let change_all_across = |locked: bool| {
        let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()).all_layers(true).all_layers_locked(locked));
        press(&mut fixture, "Change All");
        let action = dialog.borrow_mut().take_action();
        match action {
            Some(SpellingAction::ChangeAll { all_layers, .. }) => all_layers,
            other => panic!("Change All hands the app a Change All: {other:?}"),
        }
    };
    assert!(change_all_across(false), "unlocked, Change All covers every text object");
    assert!(!change_all_across(true), "locked, Change All stays in the word's text object");
}

// Automation reads what the dialog shows and cannot tick a locked box; the remembered state stays.
#[trial]
fn automation_reads_a_locked_check_all_layers_as_off_and_cannot_set_it() {
    let (fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()).all_layers(true).all_layers_locked(true));
    assert_eq!(dialog.borrow().json_fields().expect("fields")["allLayers"], json!(false), "the field reads as the box shows");
    for on in [true, false] {
        let refused = dialog.borrow_mut().set_json_field(fixture.ctx(), "allLayers", json!(on));
        assert!(refused.is_err(), "the locked field refuses {on}");
    }
    assert_eq!(dialog.borrow_mut().take_action(), None, "no new search is asked for");
    assert!(dialog.borrow().all_layers_checked(), "the remembered state stays on");
}

/// A refused list that ticked Check All Layers leaves the box, the misspelling shown and Change To, and asks for no new
/// search.
#[trial]
fn a_refused_list_leaves_the_misspelling_shown_and_asks_for_no_search() {
    let (mut fixture, dialog) = shown_dialog(CheckSpellingDialog::new(two_documents()));
    press(&mut fixture, "Ignore");
    assert!(dialog.borrow_mut().take_action().is_some(), "Ignore reports its word");
    let before = dialog.borrow().json_fields();
    let list = [("changeTo", json!("x")), ("allLayers", json!(true)), ("noSuchField", json!(1))].map(|(field, value)| (field.to_owned(), value));
    let refused = dialog.borrow_mut().set_json_fields(fixture.ctx(), &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(dialog.borrow().json_fields(), before, "the second misspelling is still shown");
    assert_eq!(dialog.borrow_mut().take_action(), None, "no new search is asked for");
}

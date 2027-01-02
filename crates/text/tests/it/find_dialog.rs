//! The Find and Replace dialog's protocol: fields set by automation are what the next request carries.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_text::find::FindOptions;
use craft_text::ui::find::{FindCheck, FindReplaceDialog, FindRequest, FindTab, GoToKind, ReplaceButtons};
use craft_ui::buttons::Button;
use craft_ui::contract::{Outcome as _, Role, Show as _};
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::testing::access::{focused_key, name};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::json;

/// Presses the button named `name`.
fn press(fixture: &mut Fixture, name: &str) {
    let button = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|button| fixture.tree().name_of(button.node) == Some(name))
        .unwrap_or_else(|| panic!("a button named {name}"));
    fixture.click(&button).settle();
}

/// Another Go To kind clears the target. Escape in the open kind list puts both back. A target that the app set for the
/// other kind while the list was open goes with that kind.
#[trial]
fn escape_in_the_go_to_kind_list_puts_the_target_back() {
    for app_sets in [false, true] {
        let kinds = ["Page", "Line", "Section"].map(|kind| GoToKind::typed(kind, "", false)).to_vec();
        let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::GoTo).go_to_kinds(kinds)));
        let shown = dialog.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.settle();
        let ctx = fixture.ctx().clone();
        let set_target = |target: &str| dialog.borrow_mut().set_json_field(&ctx, "goToTarget", json!(target)).expect("the dialog takes a target");
        let held = || {
            let fields = dialog.borrow().json_fields().expect("the dialog lists its fields");
            (fields["goToKind"].clone(), fields["goToTarget"].clone())
        };
        set_target("42");
        fixture.settle();
        let list = fixture.by_role(Role::COMBO_BOX)[0];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(held(), (json!(1), json!("")), "another kind clears the target");
        if app_sets {
            set_target("7");
            fixture.settle();
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let target = if app_sets { "" } else { "42" };
        assert_eq!(held(), (json!(0), json!(target)), "the app sets a target: {app_sets}");
    }
}

/// The app gives other names while the list of targets is open. Escape puts back the name from before, wherever it stands
/// now. When that name is gone, the previewed one stays.
#[trial]
fn escape_in_the_target_list_puts_the_name_back_after_the_names_changed() {
    let bookmarks = |names: &[&str]| vec![GoToKind::named("Bookmark", names.iter().map(|name| (*name).to_owned()).collect(), "No bookmarks")];
    for (names, want) in [(["Gamma", "Beta", "Alpha"], "Alpha"), (["Gamma", "Beta", "Delta"], "Beta")] {
        let kinds = bookmarks(&["Alpha", "Beta", "Gamma"]);
        let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::GoTo).go_to_kinds(kinds)));
        let shown = dialog.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.settle();
        let target = || dialog.borrow().json_fields().expect("the dialog lists its fields")["goToTarget"].clone();
        assert_eq!(target(), json!("Alpha"), "the first name is the target");
        // The list of kinds comes first.
        let list = fixture.by_role(Role::COMBO_BOX)[1];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(target(), json!("Beta"), "the arrow key previews the next name");
        dialog.borrow_mut().set_go_to_kinds(bookmarks(&names));
        fixture.settle();
        assert_eq!(target(), json!("Beta"), "the previewed name stays with the names {names:?}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(target(), json!(want), "Escape with the names {names:?}");
    }
}

#[trial]
fn find_fields_set_by_automation_reach_the_next_request() {
    let dialog = Rc::new(RefCell::new(
        FindReplaceDialog::new("craft", FindTab::Replace).word(true).replace_buttons(ReplaceButtons::Separate).checks(vec![FindCheck::new(
            "backwards",
            "Search Backwards",
            false,
        )]),
    ));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.settle();
    let ctx = fixture.ctx().clone();
    let set = |field: &str, value: serde_json::Value| dialog.borrow_mut().set_json_field(&ctx, field, value);
    set("find", json!("teh")).unwrap();
    set("replace", json!("the")).unwrap();
    set("matchCase", json!(true)).unwrap();
    set("backwards", json!(true)).unwrap();
    assert_eq!(dialog.borrow().checked("backwards"), Some(true));
    assert!(set("message", json!("x")).unwrap_err().contains("read only"));
    assert!(set("nope", json!(true)).unwrap_err().contains("unknown field"));
    assert!(set("matchCase", json!("yes")).unwrap_err().contains("can't take"));
    let options = FindOptions { match_case: true, ..FindOptions::default() };

    press(&mut fixture, "Find Next");
    assert_eq!(dialog.borrow_mut().take_request(), Some(FindRequest::find_next("teh", options)));
    press(&mut fixture, "Replace");
    assert_eq!(dialog.borrow_mut().take_request(), Some(FindRequest::replace_only("teh", "the", options)), "Separate's Replace replaces only");
    press(&mut fixture, "Replace & Find");
    assert_eq!(dialog.borrow_mut().take_request(), Some(FindRequest::replace("teh", "the", options)));

    dialog.borrow_mut().set_matched(false);
    fixture.settle();
    press(&mut fixture, "Replace");
    assert_eq!(dialog.borrow_mut().take_request(), None, "no match, no Replace");
    dialog.borrow_mut().set_message("nothing found");
    let fields = dialog.borrow().json_fields().expect("fields");
    assert_eq!(fields["message"], json!("nothing found"));
    assert_eq!(fields["backwards"], json!(true));
}

/// A refused list that showed another tab leaves the keyboard in the input that has it: the way back is no change of tab
/// that gives it to the first input.
#[trial]
fn a_refused_list_leaves_the_keyboard_in_its_input() {
    let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("craft", FindTab::Replace).word(true).focus_inputs(true)));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.settle();
    let ctx = fixture.ctx().clone();
    let replace_box = fixture
        .by_role(Role::TEXT_INPUT)
        .into_iter()
        .find(|input| fixture.tree().name_of(input.node) == Some("Replace with:"))
        .expect("Replace with input");
    fixture.click(&replace_box).settle();
    let focused = |fixture: &Fixture| fixture.tree().name_of(focused_key(fixture.tree())).map(str::to_owned);
    assert_eq!(focused(&fixture).as_deref(), Some("Replace with:"));
    let before = dialog.borrow().json_fields();
    let list = [("tab", json!("find")), ("find", json!("teh")), ("matchCase", json!(true)), ("noSuchField", json!(1))]
        .map(|(field, value)| (field.to_owned(), value));
    let refused = dialog.borrow_mut().set_json_fields(&ctx, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(dialog.borrow().json_fields(), before);
    fixture.settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Replace with:"));
}

/// PowerPoint's simpler dialog (`word(false)`) names its word check box "Find whole words only", where Word's Search
/// Options say "Whole words".
#[trial]
fn the_simple_dialogs_whole_word_check_reads_find_whole_words_only() {
    use craft_text::ui::find::FindLabels;
    use craft_ui::runtime::env::Env;
    let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::Find).word(false)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.settle();
    let words = Env::of_root(fixture.ctx()).words::<FindLabels>();
    let checks: Vec<String> =
        fixture.by_role(Role::CHECK_BOX).into_iter().filter_map(|check| fixture.tree().name_of(check.node).map(str::to_owned)).collect();
    assert!(checks.iter().any(|name| name == words.find_whole_words_only.as_str()), "the check boxes are {checks:?}");
    assert!(!checks.iter().any(|name| name == words.whole_words.as_str()), "Word's wording is not used: {checks:?}");
}

// Escape in Find what closes the dialog and puts the focus back on the control that opened it, also where Escape
// otherwise takes a field's focus (`escape_leaves_fields`). Typing in the field is reverted by the first Escape, which
// keeps the focus in the field, and the next Escape closes the dialog.
#[trial]
fn escape_in_find_what_closes_the_dialog_and_returns_the_focus() {
    for leaves in [false, true] {
        for typed in [false, true] {
            let open = Rc::new(Cell::new(false));
            let opener = Rc::new(Cell::new(None));
            let (shown, seen) = (Rc::clone(&open), Rc::clone(&opener));
            let dialog = RefCell::new(FindReplaceDialog::new("craft", FindTab::Find));
            let mut fixture = Fixture::new(move |ui| {
                let button = Button::new("Find").show(ui);
                seen.set(Some(button.response().id));
                if shown.get() && dialog.borrow_mut().show(ui, &DialogStack::default()).is_some() {
                    shown.set(false);
                }
            });
            let mut root = RootEnv::new();
            root.escape_leaves_fields = leaves;
            fixture.root(root).settle();
            request(fixture.ctx(), FocusTarget::Id(opener.get().expect("the opener is shown")));
            fixture.settle();
            assert_eq!(fixture.focused(), opener.get(), "the opener has the focus");
            open.set(true);
            fixture.settle();
            let focused_name = |fixture: &Fixture| name(fixture.tree(), focused_key(fixture.tree())).map(str::to_owned);
            assert_eq!(focused_name(&fixture).as_deref(), Some("Find what:"), "the dialog opens with the focus in Find what");
            let in_field = fixture.focused();
            if typed {
                fixture.type_text("teh").settle();
                fixture.key(Key::Escape, Modifiers::NONE).settle();
                assert!(open.get(), "leaves {leaves}: the first Escape reverts the typing and keeps the dialog open");
                assert_eq!(fixture.focused(), in_field, "leaves {leaves}: the focus stays in Find what");
            }
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert!(!open.get(), "leaves {leaves}, typed {typed}: Escape closes the dialog");
            assert_eq!(fixture.focused(), opener.get(), "leaves {leaves}, typed {typed}: the focus goes back to the opener");
        }
    }
}

#[trial]
fn special_menu_follows_focused_box_on_replace_tab() {
    let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::Replace).word(true)));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.room(egui::vec2(700.0, 700.0)).settle();

    press(&mut fixture, "Search Options");

    let click_label = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("target named {label}"));
        fixture.click(&target).settle();
    };
    let fields = || dialog.borrow().json_fields().expect("fields");

    // Find what focused on Replace tab: Special lists Find codes and inserts into Find what.
    click_label(&mut fixture, "Find what:");
    press(&mut fixture, "Special");
    assert!(fixture.by_label("Any Character  ^?").is_some(), "Find-only code shown when Find what has focus");
    assert!(fixture.by_label("Clipboard Contents  ^c").is_none(), "Replace-only code hidden when Find what has focus");
    click_label(&mut fixture, "Any Character  ^?");
    assert_eq!(fields()["find"], json!("^?"));
    assert_eq!(fields()["replace"], json!(""));

    // Replace with focused on Replace tab: Special lists Replace codes and inserts into Replace with.
    click_label(&mut fixture, "Replace with:");
    press(&mut fixture, "Special");
    assert!(fixture.by_label("Clipboard Contents  ^c").is_some(), "Replace-only code shown when Replace with has focus");
    assert!(fixture.by_label("Any Character  ^?").is_none(), "Find-only code hidden when Replace with has focus");
    click_label(&mut fixture, "Clipboard Contents  ^c");
    assert_eq!(fields()["find"], json!("^?"));
    assert_eq!(fields()["replace"], json!("^c"));

    // Focusing Find what then toggling an option keeps Find what as the Special target (with wildcard items).
    click_label(&mut fixture, "Find what:");
    click_label(&mut fixture, "Use wildcards");
    press(&mut fixture, "Special");
    assert!(fixture.by_label("Beginning of Word  <").is_some(), "Find wildcard codes shown when Find what was last focused");
    assert!(fixture.by_label("Find What Expression  \\1").is_none(), "Replace wildcard code hidden when Find what was last focused");
    click_label(&mut fixture, "Beginning of Word  <");
    assert!(fields()["find"].as_str().is_some_and(|s| s.ends_with('<')), "wildcard code inserted into Find what: {:?}", fields()["find"]);

    // Focusing Replace with, switching to Find, and returning to Replace resets Special to Find what.
    click_label(&mut fixture, "Replace with:");
    click_label(&mut fixture, "Find");
    click_label(&mut fixture, "Replace");
    press(&mut fixture, "Special");
    assert!(fixture.by_label("Beginning of Word  <").is_some(), "tab switch resets Special target to Find what");
    assert!(fixture.by_label("Find What Expression  \\1").is_none());
}

#[trial]
fn special_menu_shows_and_inserts_literal_caret_ampersand() {
    let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::Replace).word(true)));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.room(egui::vec2(900.0, 1000.0)).settle();

    press(&mut fixture, "Search Options");
    let replace_box = fixture
        .by_role(Role::TEXT_INPUT)
        .into_iter()
        .find(|input| fixture.tree().name_of(input.node) == Some("Replace with:"))
        .expect("Replace with input");
    fixture.click(&replace_box).settle();
    press(&mut fixture, "Special");
    let items: Vec<_> = fixture.by_role(Role::MENU_ITEM);
    let labels: Vec<_> = items.iter().filter_map(|item| fixture.tree().name_of(item.node).map(str::to_owned)).collect();
    assert!(labels.iter().any(|label| label == "Find What Text  ^&"), "expected literal `^&` in Special menu, got {labels:?}");
    assert!(!labels.iter().any(|label| label == "Find What Text  ^"), "mnemonic stripping dropped `&` from `^&` in {labels:?}");

    let found_text =
        items.into_iter().find(|item| fixture.tree().name_of(item.node) == Some("Find What Text  ^&")).expect("Find What Text  ^& menu item");
    fixture.click(&found_text).settle();
    let fields = dialog.borrow().json_fields().expect("fields");
    let inserted = [fields["find"].as_str(), fields["replace"].as_str()];
    assert!(inserted.contains(&Some("^&")), "expected raw `^&` to be inserted, got {fields:?}");
}

#[trial]
fn special_menu_includes_section_paragraph_and_wildcard_helpers() {
    let dialog = Rc::new(RefCell::new(FindReplaceDialog::new("", FindTab::Find).word(true)));
    let shown = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.room(egui::vec2(900.0, 1000.0)).settle();

    let menu_labels = |fixture: &Fixture| -> Vec<String> {
        fixture.by_role(Role::MENU_ITEM).iter().filter_map(|item| fixture.tree().name_of(item.node).map(str::to_owned)).collect()
    };
    let pick_item = |fixture: &mut Fixture, label: &str| {
        let item = fixture
            .by_role(Role::MENU_ITEM)
            .into_iter()
            .find(|item| fixture.tree().name_of(item.node) == Some(label))
            .unwrap_or_else(|| panic!("menu item {label}"));
        fixture.click(&item).settle();
    };

    press(&mut fixture, "Search Options");
    press(&mut fixture, "Special");
    let find_labels = menu_labels(&fixture);
    assert!(find_labels.iter().any(|l| l == "Section Character  ^%"), "missing Section Character in {find_labels:?}");
    assert!(find_labels.iter().any(|l| l == "Paragraph Character  ^v"), "missing Paragraph Character in {find_labels:?}");
    pick_item(&mut fixture, "Section Character  ^%");
    assert_eq!(dialog.borrow().json_fields().expect("fields")["find"], json!("^%"));

    let wildcards = fixture.by_label("Use wildcards").expect("Use wildcards checkbox");
    fixture.click(&wildcards).settle();
    press(&mut fixture, "Special");
    let wild_labels = menu_labels(&fixture);
    for expected in [
        "Character in Range  [-]",
        "Expression  ()",
        "Not  [!]",
        "Num Occurrences  {,}",
        "Previous 1 or More  @",
        "Section Character  ^%",
        "Paragraph Character  ^v",
    ] {
        assert!(wild_labels.iter().any(|l| l == expected), "missing `{expected}` in {wild_labels:?}");
    }
    pick_item(&mut fixture, "Character in Range  [-]");
    assert_eq!(dialog.borrow().json_fields().expect("fields")["find"], json!("^%[-]"));

    let replace_tab = fixture.by_role(Role::TAB).into_iter().find(|t| fixture.tree().name_of(t.node) == Some("Replace")).expect("Replace tab");
    fixture.click(&replace_tab).settle();
    let replace_box = fixture
        .by_role(Role::TEXT_INPUT)
        .into_iter()
        .find(|input| fixture.tree().name_of(input.node) == Some("Replace with:"))
        .expect("Replace with input");
    fixture.click(&replace_box).settle();
    press(&mut fixture, "Special");
    let replace_labels = menu_labels(&fixture);
    assert!(replace_labels.iter().any(|l| l == "Section Character  ^%"), "missing Section Character in Replace {replace_labels:?}");
    assert!(replace_labels.iter().any(|l| l == "Paragraph Character  ^v"), "missing Paragraph Character in Replace {replace_labels:?}");
}

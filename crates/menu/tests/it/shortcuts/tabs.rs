//! The app's pages share the Keyboard Shortcuts dialog's width and navigation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_host::target::Os;
use craft_keymap::{ForeignSet, ImportOptions, Overrides, Platform, Profiles};
use craft_menu::shortcuts::{Area, DialogState, DialogTab, Outcome, ShortcutsDialog};
use craft_theme::ThemeId;
use craft_ui::contract::Role;
use craft_ui::runtime::egui::access::AccessTree;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use serde_json::json;

use super::fixture;

#[trial]
fn shortcut_replacement_is_unavailable_on_an_app_tab() {
    shortcut_edit_is_unavailable_on_an_app_tab("replace", json!({"old": "Cmd+S", "new": "Cmd+E"}));
}

#[trial]
fn shortcut_removal_is_unavailable_on_an_app_tab() {
    shortcut_edit_is_unavailable_on_an_app_tab("remove", json!("Cmd+S"));
}

#[trial]
fn a_new_shortcut_cannot_be_pressed_on_an_app_tab() {
    shortcut_edit_is_unavailable_on_an_app_tab("pressed", json!("Cmd+E"));
}

fn shortcut_edit_is_unavailable_on_an_app_tab(field: &'static str, value: serde_json::Value) {
    for (tab, app_tab) in [("menus", true), ("unknown", false)] {
        let value = value.clone();
        let result = Rc::new(RefCell::new(None));
        let observed = result.clone();
        let drawn = Rc::new(Cell::new(false));
        let app_page_drawn = drawn.clone();
        let mut keys = fixture::keymap(Platform::Mac);
        let mut state = DialogState::new().with_tab(tab);
        let mut fixture = Fixture::new(move |ui| {
            let mut tabs = [DialogTab::new("menus", "Menus", |_| {
                app_page_drawn.set(true);
                false
            })];
            if observed.borrow().is_none() {
                ShortcutsDialog::new(&mut keys).tabs(&mut tabs).set_json_field(ui, &mut state, "command", &json!("file.save")).unwrap();
                let answer = ShortcutsDialog::new(&mut keys).tabs(&mut tabs).set_json_field(ui, &mut state, field, &value);
                *observed.borrow_mut() = Some(answer);
            }
            ShortcutsDialog::new(&mut keys).tabs(&mut tabs).show(ui, &mut state);
        });
        fixture.settle();
        assert_eq!(drawn.get(), app_tab);
        assert_eq!(result.borrow().as_ref().unwrap().is_err(), app_tab, "{field} on {tab}");
    }
}

fn dialog_at_125_percent(toolbar_label: &str) -> (Frames, impl FnMut(&mut egui::Ui) + '_) {
    // Use the Windows test context and a 1600 × 1000 physical-pixel window at 125%.
    let mut os = Fixture::new(|_| {});
    os.os(Os::Windows);
    let mut frames = Frames::over(os.ctx().clone());
    frames.screen(egui::vec2(1280.0, 800.0));
    frames.pixels_per_point(1.25);
    let mut root = RootEnv::default();
    root.set_theme(ThemeId::parse("craft.artcraft").unwrap());
    frames.root(root);

    let mut keys = fixture::keymap(Platform::Windows);
    let mut state = DialogState::new();
    let mut profiles = Profiles::default();
    let builtins = fixture::builtins();
    let options = fixture::options().with(|o| {
        o.title = Some("Keyboard Shortcuts and Menus".into());
        o.areas = Area::photoshop();
    });
    let show = move |ui: &mut egui::Ui| {
        let mut tabs = [
            DialogTab::new("menus", "Menus", |ui| {
                ui.label("Menu item visibility");
                false
            }),
            DialogTab::new("toolbar", toolbar_label, |ui| {
                ui.label("Toolbar tool visibility");
                false
            }),
        ];
        ShortcutsDialog::new(&mut keys).sets(&mut profiles, &builtins).options(&options).tabs(&mut tabs).show(ui, &mut state);
    };
    (frames, show)
}

fn tab_bounds(tree: &AccessTree, label: &str) -> egui::Rect {
    let tab = tree.keys().into_iter().find(|&key| tree.role_of(key) == Some(Role::TAB) && tree.name_of(key) == Some(label));
    tab.and_then(|key| tree.bounds_of(key)).unwrap_or_else(|| panic!("no tab labelled {label}"))
}

#[trial]
fn app_tabs_show_full_labels_at_125_percent_and_switch_pages() {
    let (mut frames, mut show) = dialog_at_125_percent("Toolbar");
    frames.idle(12, &mut show);
    assert_eq!(frames.ctx.pixels_per_point(), 1.25);
    let tree = frames.tree();
    let tabs = ["Keyboard Shortcuts", "Menus", "Toolbar"].map(|label| {
        let rect = tab_bounds(&tree, label);
        let text = frames.texts().iter().find(|text| text.text == label).unwrap_or_else(|| panic!("no painted label {label}"));
        assert!(!text.elided && text.clip.contains_rect(text.rect), "{label} is clipped: {text:?}");
        rect
    });
    assert!(tabs.windows(2).all(|pair| pair[0].right() <= pair[1].left()));

    for (label, page) in [("Menus", "Menu item visibility"), ("Toolbar", "Toolbar tool visibility")] {
        // A page can change the dialog's bounds, so target the tab in the current frame.
        frames.idle(2, &mut show);
        let tab = tab_bounds(&frames.tree(), label);
        pointer::click(&mut frames, tab.center(), &mut show);
        assert!(frames.texts().iter().any(|text| text.text == page), "click should show {page}");
    }
}

#[trial]
fn app_tabs_are_named_after_the_dialog() {
    let (mut frames, mut show) = dialog_at_125_percent("Toolbar");
    frames.idle(12, &mut show);
    let tree = frames.tree();
    let lists: Vec<&str> =
        tree.keys().into_iter().filter(|&key| tree.role_of(key) == Some(Role::TAB_LIST)).filter_map(|key| tree.name_of(key)).collect();
    assert_eq!(lists, ["Keyboard Shortcuts and Menus"]);
}

#[trial]
fn app_tabs_keep_overflow_when_the_labels_do_not_fit() {
    let long_label = "Toolbar ".repeat(200);
    let (mut frames, mut show) = dialog_at_125_percent(&long_label);
    frames.idle(12, &mut show);
    let tree = frames.tree();
    let overflow = tree.keys().into_iter().find(|&key| tree.role_of(key) == Some(Role::BUTTON) && tree.name_of(key) == Some("More tabs"));
    let overflow = overflow.and_then(|key| tree.bounds_of(key)).expect("oversized titles still have an overflow menu");
    pointer::click(&mut frames, overflow.center(), &mut show);
    let popup = frames.tree();
    let hidden = popup.keys().into_iter().find(|&key| popup.name_of(key) == Some(long_label.as_str()));
    let hidden = hidden.and_then(|key| popup.bounds_of(key)).expect("the hidden toolbar remains available");
    pointer::click(&mut frames, hidden.center(), &mut show);
    frames.idle(2, &mut show);
    assert!(frames.texts().iter().any(|text| text.text == "Toolbar tool visibility"), "the overflow choice opens the Toolbar page");
}

#[trial]
fn the_controls_under_the_set_row_show_on_the_shortcuts_page_only() {
    for (tab, shown) in [(None, true), (Some("menus"), false)] {
        let drawn = Rc::new(Cell::new(false));
        let controls_drawn = drawn.clone();
        let mut keys = fixture::keymap(Platform::Mac);
        let mut profiles = Profiles::default();
        let builtins = fixture::builtins();
        let mut state = match tab {
            Some(tab) => DialogState::new().with_tab(tab),
            None => DialogState::new(),
        };
        let mut fixture = Fixture::new(move |ui| {
            let mut tabs = [DialogTab::new("menus", "Menus", |_| false)];
            let controls_drawn = controls_drawn.clone();
            ShortcutsDialog::new(&mut keys)
                .sets(&mut profiles, &builtins)
                .tabs(&mut tabs)
                .under_sets(move |ui| {
                    ui.label("Read at the next launch");
                    controls_drawn.set(true);
                })
                .show(ui, &mut state);
        });
        fixture.settle();
        assert_eq!(drawn.get(), shown, "{tab:?}");
    }
}

/// A dialog with a user set, an app tab, and an optional chord staged in the first pass.
fn dialog_with_an_app_tab(mut state: DialogState, mut staged: Option<&'static str>) -> (Fixture, Rc<RefCell<Vec<Outcome>>>) {
    let builtins = fixture::builtins();
    let mut overrides = Overrides::new();
    assert!(overrides.insert("file.save", vec!["F2".into()]));
    let mut keys = fixture::keymap(Platform::Mac);
    keys.set_overrides(overrides.clone());
    let mut profiles = Profiles::default();
    profiles.save_as("Mine", overrides, &builtins).expect("a new set");
    let outcomes = Rc::new(RefCell::new(Vec::new()));
    let reported = outcomes.clone();
    let mut fixture = Fixture::new(move |ui| {
        if !state.is_open() {
            return;
        }
        let mut tabs = [DialogTab::new("menus", "Menus", |_| false)];
        if let Some(chord) = staged.take() {
            ShortcutsDialog::new(&mut keys)
                .sets(&mut profiles, &builtins)
                .tabs(&mut tabs)
                .set_json_field(ui, &mut state, "command", &json!("file.save"))
                .unwrap();
            ShortcutsDialog::new(&mut keys)
                .sets(&mut profiles, &builtins)
                .tabs(&mut tabs)
                .set_json_field(ui, &mut state, "pressed", &json!(chord))
                .unwrap();
        }
        let shown = ShortcutsDialog::new(&mut keys).sets(&mut profiles, &builtins).tabs(&mut tabs).show(ui, &mut state);
        reported.borrow_mut().extend(shown.outcome);
    });
    fixture.os(Os::Mac).room(egui::vec2(1000.0, 700.0));
    fixture.settle();
    (fixture, outcomes)
}

fn click(fixture: &mut Fixture, role: Role, label: &str) {
    let tree = fixture.tree();
    let target = fixture.by_role(role).into_iter().find(|node| tree.name_of(node.node) == Some(label));
    let target = target.unwrap_or_else(|| panic!("no {role:?} named {label:?}"));
    fixture.click(&target).settle();
}

fn shows(fixture: &Fixture, role: Role, label: &str) -> bool {
    let tree = fixture.tree();
    fixture.by_role(role).into_iter().any(|node| tree.name_of(node.node) == Some(label))
}

/// Escape on an app tab closes the dialog also when a Rename form is open on the hidden shortcuts page. On the shortcuts
/// page, where the form is still open after a visit to the app tab, Escape closes the form first.
#[trial]
fn escape_on_an_app_tab_closes_the_dialog_over_a_hidden_set_form() {
    for back in [false, true] {
        let (mut fixture, outcomes) = dialog_with_an_app_tab(DialogState::new(), None);
        if fixture.by_label("Rename…").is_none() {
            let more = fixture.by_label("More").expect("the set row's More");
            fixture.click(&more).settle();
        }
        let rename = fixture.by_label("Rename…").expect("the set row's Rename");
        fixture.click(&rename).settle();
        assert!(shows(&fixture, Role::TEXT_INPUT, "Name:"));
        click(&mut fixture, Role::TAB, "Menus");
        assert!(!shows(&fixture, Role::TEXT_INPUT, "Name:"), "the app tab hides the form");
        if back {
            click(&mut fixture, Role::TAB, "Keyboard Shortcuts");
            assert!(shows(&fixture, Role::TEXT_INPUT, "Name:"), "the form is still open");
        }
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        let closed = outcomes.borrow().iter().any(|outcome| matches!(outcome, Outcome::Cancel));
        assert_eq!(closed, !back, "back on the shortcuts page: {back}");
        assert!(!shows(&fixture, Role::TEXT_INPUT, "Name:"));
    }
}

/// Escape on an app tab closes the dialog with a shortcut staged on the hidden shortcuts page.
#[trial]
fn escape_on_an_app_tab_closes_the_dialog_over_a_staged_shortcut() {
    let (mut fixture, outcomes) = dialog_with_an_app_tab(DialogState::new(), Some("F3"));
    assert!(fixture.by_label("New shortcut: F3").is_some());
    click(&mut fixture, Role::TAB, "Menus");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(outcomes.borrow().iter().any(|outcome| matches!(outcome, Outcome::Cancel)));
}

/// Escape on an app tab closes the dialog with a pending conflict on the hidden shortcuts page.
#[trial]
fn escape_on_an_app_tab_closes_the_dialog_over_a_conflict_bar() {
    let (mut fixture, outcomes) = dialog_with_an_app_tab(DialogState::new(), None);
    click(&mut fixture, Role::BUTTON, "Save: F2");
    fixture.key(egui::Key::E, egui::Modifiers::COMMAND).settle();
    assert!(fixture.by_label("Take It").is_some());
    click(&mut fixture, Role::TAB, "Menus");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(outcomes.borrow().iter().any(|outcome| matches!(outcome, Outcome::Cancel)));
}

/// The Reset All question hides the conflict bar until Escape cancels the question.
#[trial]
fn the_conflict_bar_returns_after_canceling_reset_all() {
    let (mut fixture, _) = dialog_with_an_app_tab(DialogState::new(), None);
    click(&mut fixture, Role::BUTTON, "Save: F2");
    fixture.key(egui::Key::E, egui::Modifiers::COMMAND).settle();
    assert!(fixture.by_label("Take It").is_some());
    click(&mut fixture, Role::BUTTON, "Reset All…");
    assert!(fixture.by_label("Reset All").is_some());
    assert!(fixture.by_label("Take It").is_none());
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Reset All").is_none());
    assert!(fixture.by_label("Take It").is_some());
}

/// Reset All… on an app tab asks on the shortcuts page, where the question shows.
#[trial]
fn reset_all_on_an_app_tab_shows_its_question() {
    let (mut fixture, _) = dialog_with_an_app_tab(DialogState::new().with_tab("menus"), None);
    assert!(fixture.by_label("Reset All").is_none());
    click(&mut fixture, Role::BUTTON, "Reset All…");
    assert!(fixture.by_label("Reset All").is_some(), "the question's answer shows");
}

/// A review the app opens while an app tab is shown moves the dialog to the shortcuts page, where the review shows.
#[trial]
fn an_import_review_opened_on_an_app_tab_shows() {
    let mut keys = fixture::keymap(Platform::Mac);
    let mut state = DialogState::new().with_tab("menus");
    let review = Rc::new(Cell::new(false));
    let asked = review.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut tabs = [DialogTab::new("menus", "Menus", |_| false)];
        if asked.take() {
            ShortcutsDialog::new(&mut keys).tabs(&mut tabs).review_import(ui, &mut state, ForeignSet::default(), ImportOptions::default());
        }
        ShortcutsDialog::new(&mut keys).tabs(&mut tabs).show(ui, &mut state);
    });
    fixture.settle();
    assert!(fixture.by_label("Cancel Import").is_none());
    let _ = take_output(fixture.ctx());
    review.set(true);
    fixture.idle(1);
    let said = take_output(fixture.ctx()).announcements;
    assert!(said.iter().any(|said| said.contains("Imported")), "the review is announced: {said:?}");
    fixture.settle();
    assert!(fixture.by_label("Cancel Import").is_some(), "the review shows");
}

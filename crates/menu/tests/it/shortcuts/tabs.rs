//! The app's pages share the Keyboard Shortcuts dialog's width and navigation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_host::target::Os;
use craft_keymap::{Platform, Profiles};
use craft_menu::shortcuts::{Area, DialogState, DialogTab, ShortcutsDialog};
use craft_theme::ThemeId;
use craft_ui::contract::Role;
use craft_ui::runtime::egui::access::AccessTree;
use craft_ui::runtime::env::RootEnv;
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

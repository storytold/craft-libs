//! `PresetManager`: the host's menu at the top right of the list lists its entries in groups and reports a pick by the
//! entry's value; without entries there is no menu button. The host also hears of every kind the kind select moves to, also
//! the one that Escape puts back.

use craft_ui::contract::{Bind, Entry, PopupKind, Role};
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::presets::{HostedPresetManager, PresetFns, PresetManager, PresetRow, PresetSource};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const RESET: usize = 0;
const REPLACE: usize = 1;
const SET: usize = 2;

/// A manager over two kinds with the names of the first, and `menu` as its host menu, shown in a fixture.
fn open(menu: Vec<Entry<usize>>) -> (Rc<RefCell<DialogHost>>, Fixture, DialogId) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut manager = HostedPresetManager::new("Preset Manager", vec![Entry::new(0u32, "Contours"), Entry::new(1u32, "Tools")], 1u32);
    manager.names(vec!["Crop 4 x 6".to_string(), "Crop 5 x 7".to_string()]);
    manager.menu(menu);
    let id = host.borrow_mut().open(manager);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(900.0, 700.0)).idle(6);
    (host, fixture, id)
}

/// The menu values the manager took since the last call.
fn picks(host: &Rc<RefCell<DialogHost>>) -> Vec<usize> {
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").take().menu
}

fn tools_menu() -> Vec<Entry<usize>> {
    vec![
        Entry::new(RESET, "Reset Tool Presets…"),
        Entry::new(REPLACE, "Replace Tool Presets…"),
        Entry::separator(),
        Entry::new(SET, "Crop and Marquee"),
    ]
}

#[trial]
fn a_manager_without_menu_entries_shows_no_menu_button() {
    let (_host, fixture, _) = open(Vec::new());
    assert!(fixture.by_label("Preset Type").is_some(), "the manager is shown");
    assert!(fixture.by_label("Preset menu").is_none(), "no menu button without entries");
}

#[trial]
fn the_menu_lists_the_hosts_groups_and_reports_the_picked_entry() {
    let (host, mut fixture, _) = open(tools_menu());
    let opener = fixture.by_label("Preset menu").expect("the menu button");
    assert_eq!(fixture.tree().has_popup_of(opener.node), Some(PopupKind::Menu), "the button announces its menu");
    assert!(fixture.by_label("Crop and Marquee").is_none(), "the entries are in the menu");
    let kinds = fixture.by_label("Preset Type").expect("the kind select");
    let first = fixture.by_label("Crop 4 x 6").expect("the first preset");
    assert!(opener.rect.top() >= kinds.rect.bottom() && opener.rect.bottom() <= first.rect.top(), "the button sits between the select and the list");
    assert!(opener.rect.left() > first.rect.center().x, "the button is at the list's reading end");
    fixture.click(&opener).idle(3);
    let reset = fixture.by_label("Reset Tool Presets…").expect("Reset row");
    let replace = fixture.by_label("Replace Tool Presets…").expect("Replace row");
    let set = fixture.by_label("Crop and Marquee").expect("set row");
    assert!(reset.rect.top() < replace.rect.top() && replace.rect.top() < set.rect.top(), "the rows keep the host's order");
    let in_group = replace.rect.top() - reset.rect.bottom();
    let between_groups = set.rect.top() - replace.rect.bottom();
    assert!(between_groups > in_group, "a separator stands between the groups ({between_groups} vs {in_group})");
    assert!(picks(&host).is_empty(), "opening the menu picks nothing");
    fixture.click(&set).idle(3);
    assert_eq!(picks(&host), vec![SET], "the pick is reported by the entry's value");
    assert!(fixture.by_label("Crop and Marquee").is_none(), "the menu closes after the pick");
    assert!(fixture.by_label("Preset Type").is_some(), "the manager stays open");
}

#[trial]
fn automation_picks_an_enabled_menu_entry_and_refuses_others() {
    let mut menu = tools_menu();
    menu.push(Entry::new(7, "Disabled set").enabled(false));
    let (host, fixture, id) = open(menu);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "menu", json!(RESET)).expect("Reset is an enabled entry");
    assert_eq!(picks(&host), vec![RESET]);
    assert!(host.borrow_mut().set_json_field(&ctx, id, "menu", json!(7)).is_err(), "a disabled entry is refused");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "menu", json!(42)).is_err(), "a value no entry has is refused");
    assert!(picks(&host).is_empty(), "a refused pick queues nothing");
}

#[trial]
fn a_refused_batch_queues_none_of_its_menu_picks() {
    let (host, fixture, id) = open(tools_menu());
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "menu", json!(REPLACE)).expect("Replace is an enabled entry");
    let batch = [("menu".to_string(), json!(RESET)), ("kind".to_string(), json!(0)), ("kind".to_string(), json!(99))];
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &batch).is_err(), "no kind 99");
    let mut host = host.borrow_mut();
    let manager = host.get_mut::<HostedPresetManager<u32>>().expect("the manager is open");
    assert_eq!(*manager.kind(), 1, "the kind is as before");
    let taken = manager.take();
    assert_eq!(taken.menu, vec![REPLACE], "the pick made before the batch stays; the batch's pick is gone");
    assert_eq!(taken.kind, None, "the refused batch reports no kind pick");
}

/// One preset per kind, named after it.
fn rows(kind: &u32, _: &Env) -> Vec<PresetRow<u32>> {
    let name = if *kind == 0 { "Soft Round" } else { "Star" };
    vec![PresetRow::item(*kind, name, 0)]
}

#[trial]
fn escape_after_previewing_a_kind_reports_the_kind_it_puts_back() {
    let host = Rc::new(Cell::new(0u32));
    let held = host.clone();
    let mut kind = 0u32;
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let kinds = [Entry::new(0u32, "Brushes"), Entry::new(1u32, "Shapes")];
        let source = PresetSource::new(held.get(), PresetFns::new(rows));
        let out = PresetManager::new("Preset Manager", &kinds, Bind::bound(&mut kind), &source).opened(Bind::bound(&mut open)).show(ui);
        if let Some(taken) = out.taken.kind {
            held.set(taken);
        }
    });
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the kind select").rect;
    fixture.click_at(field.center()).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(host.get(), 1, "the host follows the preview");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(host.get(), 0, "the host hears that the first kind is back");
    assert!(fixture.by_label("Soft Round").is_some(), "the list shows the first kind's presets");
}

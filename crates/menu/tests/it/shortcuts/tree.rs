//! An entry listed as its menus' tree, and a command's later shortcuts on rows of their own.

use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, Platform, Policy};
use std::cell::RefCell;
use std::rc::Rc;

use craft_menu::shortcuts::{Area, DialogState, HostedShortcuts, Layout};
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::list::{ListRowStyle, TreeIndent};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

use super::fixture::{self, Rig};

fn is_tool(def: &CommandDef) -> bool {
    matches!(def.kind, CommandKind::Tool { .. })
}

/// The menu commands as a tree with a row per shortcut, the only entry.
fn tree_rig() -> Rig {
    Rig::tuned(Platform::Mac, |options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree().key_rows()];
    })
}

fn rows(rig: &Rig) -> Vec<String> {
    rig.names_with(Role::ROW, "")
}

fn heading(rig: &Rig, name: &str) -> bool {
    rig.has_role(Role::HEADING, name)
}

/// The top-level menus open closed; a press on one opens it, its submenu is a row of its own ending in ">" that opens
/// in turn, and the arrow keys close and open a menu again.
#[trial]
fn the_tree_opens_closed_and_its_menus_open_one_level_at_a_time() {
    let mut rig = tree_rig();
    assert!(heading(&rig, "File") && heading(&rig, "Object"), "the top-level menus are listed: {:?}", rig.names_with(Role::HEADING, ""));
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Save")), "closed on opening: {:?}", rows(&rig));

    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    assert!(rows(&rig).iter().any(|row| row.starts_with("Save")), "File opened: {:?}", rows(&rig));

    rig.fixture.click(&rig.named("Object", Role::HEADING));
    rig.fixture.settle();
    assert!(heading(&rig, "Arrange>"), "the submenu is a row ending in >: {:?}", rig.names_with(Role::HEADING, ""));
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "its command waits under it");
    let object = rig.named("Object", Role::HEADING).rect;
    let arrange = rig.named("Arrange>", Role::HEADING).rect;
    assert!(arrange.top() > object.top(), "the submenu is listed under its menu");

    rig.fixture.click(&rig.named("Arrange>", Role::HEADING));
    rig.fixture.settle();
    assert!(rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "Arrange opened: {:?}", rows(&rig));

    rig.press(Modifiers::NONE, Key::ArrowLeft);
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "Left closes the submenu that holds the lead");
    rig.press(Modifiers::NONE, Key::ArrowRight);
    assert!(rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "Right opens it again");
}

/// A search shows every menu over a hit open, the submenu too, while the tree is closed without it.
#[trial]
fn a_search_opens_the_menus_over_every_hit() {
    let mut rig = tree_rig();
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("bring");
    rig.fixture.idle(2);
    assert!(heading(&rig, "Object") && heading(&rig, "Arrange>"), "the hit's menus show: {:?}", rig.names_with(Role::HEADING, ""));
    assert!(rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "and the hit under them: {:?}", rows(&rig));
    assert!(!heading(&rig, "File"), "a menu with no hit is not listed");
}

/// A command with two shortcuts shows the second on a row of its own below, and Delete there removes that one.
#[trial]
fn a_second_shortcut_has_a_row_of_its_own_that_delete_clears() {
    let mut rig = tree_rig();
    rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    let first = rig.named("Save: ⌘S", Role::BUTTON).rect;
    let second = rig.named("Save: F2", Role::BUTTON).rect;
    assert!(second.top() >= first.bottom(), "the second shortcut is on the row below the first: {first:?} {second:?}");
    let save_rows = rows(&rig).into_iter().filter(|row| row.starts_with("Save") && !row.starts_with("Save As")).count();
    assert_eq!(save_rows, 2, "a row per shortcut: {:?}", rows(&rig));

    // The second row's empty command cell selects it.
    let row = rig.fixture.by_role(Role::ROW).into_iter().find(|row| row.rect.contains(second.center())).expect("the second shortcut's row");
    rig.fixture.click_at(egui::pos2(row.rect.left() + 20.0, row.rect.center().y));
    rig.fixture.settle();
    rig.press(Modifiers::NONE, Key::Delete);
    assert_eq!(rig.bindings("file.save"), vec!["Cmd+S".to_owned()], "Delete removed the row's own shortcut");
}

/// The top-level menus follow the order the app gives, not the catalog's.
#[trial]
fn the_top_level_menus_follow_the_apps_order() {
    let rig = Rig::tuned(Platform::Mac, |options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree_order(&["Object", "File"])];
    });
    let object = rig.named("Object", Role::HEADING).rect;
    let file = rig.named("File", Role::HEADING).rect;
    assert!(object.top() < file.top(), "Object comes first, as the app orders it");
}

/// Commands follow the rank the app gives, so a menu's items read in its menu order, not the catalog's.
#[trial]
fn commands_follow_the_apps_rank() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree_rank(|def| if def.command.id == "file.export" { 0 } else { 1 })];
    });
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    let shown = rows(&rig);
    let export = shown.iter().position(|row| row.starts_with("Export")).expect("Export");
    let save = shown.iter().position(|row| row.starts_with("Save")).expect("Save");
    assert!(export < save, "Export ranks first: {shown:?}");
}

/// After Delete removes a command's second shortcut, Enter still records over that command, not over the command
/// whose row moved up into the deleted line's place.
#[trial]
fn enter_after_deleting_a_second_shortcut_records_over_its_command() {
    let mut rig = tree_rig();
    rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    let second = rig.named("Save: F2", Role::BUTTON).rect;
    let row = rig.fixture.by_role(Role::ROW).into_iter().find(|row| row.rect.contains(second.center())).expect("the second shortcut's row");
    rig.fixture.click_at(egui::pos2(row.rect.left() + 20.0, row.rect.center().y));
    rig.fixture.settle();
    rig.press(Modifiers::NONE, Key::Delete);
    rig.press(Modifiers::NONE, Key::Enter);
    rig.press(Modifiers::NONE, Key::F3);
    rig.fixture.idle(2);
    assert_eq!(rig.bindings("file.saveAs"), vec!["Cmd+Shift+S".to_owned()], "Save As was not recorded over");
    assert_eq!(rig.bindings("file.save"), vec!["F3".to_owned()], "Enter recorded over Save's remaining shortcut");
}

/// Recording over a command's second shortcut keeps `<key>.cell.<command>` on one node: the recorder.
#[trial]
fn recording_over_a_second_shortcut_keeps_one_keyed_cell() {
    let mut keymap = fixture::keymap(Platform::Mac);
    keymap.assign(&CommandRef::from("file.save"), Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    let mut options = fixture::options();
    options.own_areas = true;
    options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree().key_rows()];
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap).options(options).automation_key("shortcuts"));
    fixture.settle();
    let file = fixture.by_role(Role::HEADING).into_iter().find(|node| fixture.tree().name_of(node.node) == Some("File")).expect("File");
    fixture.click(&file).settle();
    let second = fixture.by_label("Save: F2").expect("Save's second shortcut");
    fixture.click(&second).settle();
    let keyed = fixture.tree().find_key("shortcuts.cell.file.save");
    assert_eq!(keyed.len(), 1, "one node carries the cell's key while the second shortcut records");
    assert_eq!(fixture.tree().focused_key(), keyed[0], "and it is the recorder, which holds key focus");
}

/// The Commands list of the two-list layout stays one flat entry per command: no closed menu hides a command, and a
/// command with two shortcuts is listed once.
#[trial]
fn the_command_lists_layout_stays_flat() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.layout = Layout::CommandLists;
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree().key_rows()];
    });
    rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    rig.pass();
    assert!(rig.has("Bring to Front"), "a command under a submenu is listed");
    let listed = rig.names_with(Role::LIST_ITEM, "Save");
    assert_eq!(listed.iter().filter(|name| *name == "Save").count(), 1, "Save is listed once: {listed:?}");
}

/// Turning an entry into a tree while the dialog is open shows at once: its menus close over the rows it listed flat.
#[trial]
fn a_tree_set_on_an_open_dialog_shows_at_once() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def))];
    });
    assert!(rows(&rig).iter().any(|row| row.starts_with("Save")), "listed flat: {:?}", rows(&rig));
    rig.shared.borrow_mut().options.areas[0] = Area::new("menus", "Menus", |def| !is_tool(def)).tree();
    rig.pass();
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Save")), "the tree opens closed: {:?}", rows(&rig));
}

/// A command selected before the dialog opens (Edit Shortcut) shows with the menus over it open; the others stay
/// closed.
#[trial]
fn a_command_selected_before_opening_shows_in_the_tree() {
    let mut options = fixture::options();
    options.own_areas = true;
    options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree()];
    let mut state = DialogState::new();
    state.select(&CommandRef::from("object.front"));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(fixture::keymap(Platform::Mac)).options(options).state(state));
    fixture.settle();
    let rows: Vec<String> = fixture.by_role(Role::ROW).iter().filter_map(|row| fixture.tree().name_of(row.node).map(str::to_owned)).collect();
    assert!(rows.iter().any(|row| row.starts_with("Bring to Front")), "the selected command's row shows: {rows:?}");
    assert!(!rows.iter().any(|row| row.starts_with("Save")), "a menu over no selection stays closed: {rows:?}");
}

/// When the selected shortcut's line goes (its shortcut removed elsewhere), Delete acts on the line the selection
/// falls back to, the command's first, not on a shortcut picked by the gone line's place.
#[trial]
fn delete_after_the_selected_line_went_removes_the_shortcut_still_selected() {
    let mut rig = tree_rig();
    for key in ["F2", "F4"] {
        rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse(key).expect("a chord"), Policy::Keep).expect("assigns");
    }
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    let third = rig.named("Save: F4", Role::BUTTON).rect;
    let row = rig.fixture.by_role(Role::ROW).into_iter().find(|row| row.rect.contains(third.center())).expect("the third shortcut's row");
    rig.fixture.click_at(egui::pos2(row.rect.left() + 20.0, row.rect.center().y));
    rig.fixture.settle();
    rig.shared.borrow_mut().km.remove(&CommandRef::from("file.save"), &Binding::parse("F4").expect("a chord"));
    rig.pass();
    rig.press(Modifiers::NONE, Key::Delete);
    assert_eq!(rig.bindings("file.save"), vec!["F2".to_owned()], "Delete removed the first line's shortcut");
}

/// A command selected while the dialog is open shows with the menus over it open, once: closing its menu afterwards
/// closes it.
#[trial]
fn a_command_selected_while_open_shows_in_the_tree_once() {
    let mut rig = tree_rig();
    rig.shared.borrow_mut().state.select(&CommandRef::from("object.front"));
    rig.pass();
    rig.fixture.settle();
    assert!(rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "the selected command's row shows: {:?}", rows(&rig));
    rig.fixture.click(&rig.named("Object", Role::HEADING));
    rig.fixture.settle();
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "its menu closes again: {:?}", rows(&rig));
}

/// A shortcut put back above the selected line (an undo) leaves the selection on the selected shortcut: Delete
/// removes it, not the shortcut that took its place.
#[trial]
fn a_shortcut_put_back_above_the_selected_line_keeps_the_selection() {
    let mut rig = tree_rig();
    for key in ["F2", "F4"] {
        rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse(key).expect("a chord"), Policy::Keep).expect("assigns");
    }
    rig.pass();
    let all = rig.shared.borrow().km.overrides().clone();
    rig.shared.borrow_mut().km.remove(&CommandRef::from("file.save"), &Binding::parse("Cmd+S").expect("a chord"));
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    let f4 = rig.named("Save: F4", Role::BUTTON).rect;
    let row = rig.fixture.by_role(Role::ROW).into_iter().find(|row| row.rect.contains(f4.center())).expect("F4's row");
    rig.fixture.click_at(egui::pos2(row.rect.left() + 20.0, row.rect.center().y));
    rig.fixture.settle();
    rig.shared.borrow_mut().km.set_overrides(all);
    rig.pass();
    rig.press(Modifiers::NONE, Key::Delete);
    assert_eq!(rig.bindings("file.save"), vec!["Cmd+S".to_owned(), "F2".to_owned()], "Delete removed F4, the selected shortcut");
}

/// A command selected while a search shows its menu closed opens that menu again, so its row shows.
#[trial]
fn a_command_selected_under_a_menu_closed_in_a_search_shows() {
    let mut rig = tree_rig();
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("bring");
    rig.fixture.idle(2);
    rig.fixture.click(&rig.named("Object", Role::HEADING));
    rig.fixture.settle();
    assert!(!rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "Object closed in the search: {:?}", rows(&rig));
    rig.shared.borrow_mut().state.select(&CommandRef::from("object.front"));
    rig.pass();
    rig.fixture.settle();
    assert!(rows(&rig).iter().any(|row| row.starts_with("Bring to Front")), "the selected command's row shows: {:?}", rows(&rig));
}

/// Clicks the line of `chip` (its chip's name) in its empty command cell, which selects that line.
fn select_line(rig: &mut Rig, chip: &str) {
    let at = rig.named(chip, Role::BUTTON).rect;
    let row = rig.fixture.by_role(Role::ROW).into_iter().find(|row| row.rect.contains(at.center())).expect("the shortcut's row");
    rig.fixture.click_at(egui::pos2(row.rect.left() + 20.0, row.rect.center().y));
    rig.fixture.settle();
}

/// When the selected shortcut is removed elsewhere, the selection falls back to the command's first line: Delete
/// removes the first shortcut, not the one that moved into the removed one's place.
#[trial]
fn a_selected_shortcut_removed_elsewhere_leaves_the_first_line_selected() {
    let mut rig = tree_rig();
    for key in ["F2", "F4"] {
        rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse(key).expect("a chord"), Policy::Keep).expect("assigns");
    }
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    select_line(&mut rig, "Save: F2");
    rig.shared.borrow_mut().km.remove(&CommandRef::from("file.save"), &Binding::parse("F2").expect("a chord"));
    rig.pass();
    rig.press(Modifiers::NONE, Key::Delete);
    assert_eq!(rig.bindings("file.save"), vec!["F4".to_owned()], "Delete removed the first line's shortcut");
}

/// A command's shortcuts put in a new order elsewhere move the keyboard with the selected shortcut: Enter records over
/// it, not over the shortcut that took its line.
#[trial]
fn shortcuts_reordered_elsewhere_keep_enter_on_the_selected_one() {
    let mut rig = tree_rig();
    let save = CommandRef::from("file.save");
    rig.shared.borrow_mut().km.assign(&save, Binding::parse("F2").expect("a chord"), Policy::Keep).expect("assigns");
    let before = rig.shared.borrow().km.overrides().clone();
    let reordered = {
        let mut shared = rig.shared.borrow_mut();
        shared.km.clear(&save);
        for key in ["F2", "Cmd+S"] {
            shared.km.assign(&save, Binding::parse(key).expect("a chord"), Policy::Keep).expect("assigns");
        }
        let reordered = shared.km.overrides().clone();
        shared.km.set_overrides(before);
        reordered
    };
    rig.pass();
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    select_line(&mut rig, "Save: ⌘S");
    rig.shared.borrow_mut().km.set_overrides(reordered);
    rig.pass();
    rig.press(Modifiers::NONE, Key::Enter);
    rig.press(Modifiers::NONE, Key::F3);
    rig.fixture.idle(2);
    assert_eq!(rig.bindings("file.save"), vec!["F2".to_owned(), "F3".to_owned()], "Enter recorded over Cmd+S, the selected shortcut");
}

static DEEP: Adjust<ListRowStyle> = Adjust::new("test.deep-rows", |style, _| style.sizes.indent *= 2.0);
static WIDE_MARK: Adjust<ListRowStyle> = Adjust::new("test.wide-marks", |style, _| style.sizes.mark *= 2.0);
static WIDE: Adjust<ListRowStyle> = Adjust::new("test.wide-disclosures", |style, _| style.sizes.icon *= 2.0);

/// The commands step in with the group headers an app indents further or gives a wider disclosure column; a host's own
/// `TreeIndent` moves the headers alone.
#[trial]
fn the_commands_step_in_with_their_group_headers() {
    let lefts = |change: fn(&mut Overrides)| {
        let mut options = fixture::options();
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree()];
        let mut state = DialogState::new();
        state.select(&CommandRef::from("object.front"));
        let mut host = DialogHost::new();
        host.open(HostedShortcuts::new(fixture::keymap(Platform::Mac)).options(options).state(state));
        let mut fixture = Fixture::new(move |ui| with_env(ui, change, |ui| host.run(ui)));
        fixture.room(egui::vec2(1000.0, 700.0));
        fixture.settle();
        ["Object", "Arrange", "Bring to Front"].map(|name| {
            let text = fixture.texts().iter().find(|text| text.text.starts_with(name));
            text.unwrap_or_else(|| panic!("{name} is not painted")).rect.left()
        })
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    let shared = lefts(|_| {});
    let moved = |change| {
        let adjusted = lefts(change);
        [0, 1, 2].map(|at| adjusted[at] - shared[at])
    };

    // `Object` stands at the top level, `Arrange` one level in and the command two.
    let [top, menu, command] = moved(|scope| _ = scope.adjust(&DEEP));
    assert!(near(top, 0.0) && menu > 1.0 && near(command, 2.0 * menu), "indent: {top} {menu} {command}");
    let [top, menu, command] = moved(|scope| _ = scope.adjust(&WIDE));
    assert!(top > 1.0 && near(menu, top) && near(command, top), "disclosure: {top} {menu} {command}");
    let [top, menu, command] = moved(|scope| _ = scope.adjust(&WIDE_MARK));
    assert!(top > 1.0 && near(menu, top) && near(command, top), "mark: {top} {menu} {command}");
    let [_, menu, command] = moved(|scope| _ = scope.values.set(TreeIndent::new(40.0)));
    assert!(menu > 1.0 && command == 0.0, "a host's step: {menu} {command}");
}

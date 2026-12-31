//! An open dialog follows the app: a rule of [`Options`] that reads the app's state and answers differently, a changed
//! option and a changed interface language all show without reopening it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, Platform, Policy};
use craft_menu::shortcuts::{Area, CellEdit, ClickCells, DialogState, FixedRow, Layout, Options, ShortcutsDialog};
use craft_ui::contract::Role;
use craft_ui::testing::{Fixture, trial};
use serde_json::json;

use super::fixture::{self, Rig};

thread_local! {
    /// The app state the rules below read: the rules are plain functions, so their addresses never change.
    static SWITCHED: Cell<bool> = const { Cell::new(false) };
}

/// Flips the state the rules read and runs the passes that show it.
fn switch(rig: &mut Rig, on: bool) {
    SWITCHED.set(on);
    rig.pass();
}

fn is_tool(def: &CommandDef) -> bool {
    matches!(def.kind, CommandKind::Tool { .. })
}

/// Lists Export… only once switched.
fn export_when_switched(def: &CommandDef) -> bool {
    def.command.id != "file.export" || SWITCHED.get()
}

/// Lists the tools until switched.
fn no_tools_when_switched(def: &CommandDef) -> bool {
    !(is_tool(def) && SWITCHED.get())
}

/// A dialog that starts unswitched.
fn rig(tune: impl FnOnce(&mut Options)) -> Rig {
    SWITCHED.set(false);
    Rig::tuned(Platform::Mac, tune)
}

/// The command rows, top to bottom.
fn rows(rig: &Rig) -> Vec<String> {
    let mut rows = rig.fixture.by_role(Role::ROW);
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows.iter().filter_map(|row| rig.fixture.tree().name_of(row.node).map(str::to_owned)).collect()
}

/// Where the row whose name starts with `label` is among the rows.
fn place(rig: &Rig, label: &str) -> Option<usize> {
    rows(rig).iter().position(|row| row.starts_with(label))
}

/// Whether both rows show, `first` above `second`.
fn above(rig: &Rig, first: &str, second: &str) -> bool {
    matches!((place(rig, first), place(rig, second)), (Some(first), Some(second)) if first < second)
}

fn area(rig: &Rig) -> String {
    let shared = rig.shared.borrow();
    shared.state.snapshot(&shared.km).expect("the dialog has shown").area
}

/// The table lists a command as soon as `Options::visible` lets it in, and drops it as soon as the rule hides it.
#[trial]
fn a_new_answer_of_the_visible_rule_shows_at_once() {
    let mut rig = rig(|options| options.visible = Some(export_when_switched));
    assert!(place(&rig, "Save").is_some() && place(&rig, "Export…").is_none(), "hidden at first: {:?}", rows(&rig));
    switch(&mut rig, true);
    assert!(place(&rig, "Export…").is_some(), "the rule lets it in: {:?}", rows(&rig));
    switch(&mut rig, false);
    assert!(place(&rig, "Export…").is_none(), "the rule hides it again: {:?}", rows(&rig));
}

/// The rows of the app's own area follow its `rows` rule, down to an area that lists nothing and says so.
#[trial]
fn a_new_answer_of_an_areas_rows_rule_shows_at_once() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.keep_empty_areas = true;
        options.areas = vec![Area::new("tools", "Tools", |def| is_tool(def) && !SWITCHED.get())];
    });
    assert!(place(&rig, "Marquee Tool").is_some(), "the tools are listed: {:?}", rows(&rig));
    switch(&mut rig, true);
    assert!(rows(&rig).is_empty(), "the area lists nothing now: {:?}", rows(&rig));
    assert!(rig.has("No commands in this category yet"), "and says so");
}

/// The rows of an area move as soon as its order rule ranks them differently.
#[trial]
fn a_new_answer_of_an_areas_order_rule_shows_at_once() {
    let rank = |def: &CommandDef| Some(usize::from((def.command.id == "tool.marquee") == SWITCHED.get()));
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.areas = vec![Area::new("tools", "Tools", is_tool).order_by(rank)];
    });
    assert!(above(&rig, "Marquee Tool", "Elliptical Marquee Tool"), "{:?}", rows(&rig));
    switch(&mut rig, true);
    assert!(above(&rig, "Elliptical Marquee Tool", "Marquee Tool"), "{:?}", rows(&rig));
}

/// A tree's commands move as soon as its rank rule places them differently.
#[trial]
fn a_new_answer_of_a_trees_rank_rule_shows_at_once() {
    let rank = |def: &CommandDef| usize::from((def.command.id == "file.export") != SWITCHED.get());
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !is_tool(def)).tree_rank(rank)];
    });
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.fixture.settle();
    assert!(above(&rig, "Save", "Export…"), "{:?}", rows(&rig));
    switch(&mut rig, true);
    assert!(above(&rig, "Export…", "Save"), "{:?}", rows(&rig));
}

/// Show drops an area that no longer lists a command and lists it again when it does. When the area on screen goes,
/// the dialog moves to the area that lists the selected command.
#[trial]
fn show_follows_the_visible_rule() {
    let mut rig = rig(|options| {
        options.area_tabs = true;
        options.own_areas = true;
        options.visible = Some(no_tools_when_switched);
        options.areas = vec![
            Area::new("tools", "Tools", is_tool),
            Area::new("panels", "Panels", |def| !def.scope.is_app()),
            Area::new("menus", "Menus", |def| !def.paths.is_empty()),
        ];
    });
    assert_eq!(area(&rig), "tools");
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    switch(&mut rig, true);
    assert_eq!(rig.names_with(Role::TAB, ""), ["Panels", "Menus"], "Show leaves out the area without commands");
    assert_eq!(area(&rig), "menus", "the dialog shows the area that lists the selected command");
    assert!(place(&rig, "Save").is_some(), "with its rows: {:?}", rows(&rig));
    switch(&mut rig, false);
    assert_eq!(rig.names_with(Role::TAB, ""), ["Tools", "Panels", "Menus"], "the area is back in Show");
    assert_eq!(area(&rig), "menus", "and the area on screen stays");
}

/// The area the dialog moves to shows the selected command's row, inside a closed menu of a tree too. A selected
/// command that the rule hid picks no area: the dialog moves to the first one.
#[trial]
fn the_area_moved_to_shows_the_selected_command() {
    let tune = |options: &mut Options| {
        options.own_areas = true;
        options.visible = Some(no_tools_when_switched);
        options.areas = vec![
            Area::new("tools", "Tools", is_tool),
            Area::new("panels", "Panels", |def| !def.scope.is_app()),
            Area::new("app", "Application", |def| def.scope.is_app()).tree(),
        ];
    };
    let mut shown = rig(tune);
    shown.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    // The pass spends the selection's own request to come into view.
    shown.pass();
    switch(&mut shown, true);
    assert_eq!(area(&shown), "app");
    assert!(place(&shown, "Save").is_some(), "the menu over it is open: {:?}", rows(&shown));

    let mut hidden = rig(tune);
    hidden.click("Marquee Tool: M");
    hidden.press(egui::Modifiers::NONE, egui::Key::Escape);
    switch(&mut hidden, true);
    assert_eq!(area(&hidden), "panels", "the hidden tool is an application command, but no area lists it");
}

/// The area the dialog moves to opens the group over the selected command, and a recording in the area that went ends.
#[trial]
fn moving_to_another_area_opens_the_closed_group_and_ends_the_recording() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.areas = vec![
            Area::new("menus", "Menus", |def| !def.paths.is_empty()),
            Area::new("favorites", "Favorites", |def| def.command.id == "file.save" && !SWITCHED.get()).order_by(|_| Some(0)),
        ];
    });
    rig.fixture.click(&rig.named("File", Role::HEADING));
    rig.pass();
    assert!(place(&rig, "Save").is_none(), "the group is closed: {:?}", rows(&rig));
    rig.choose("Show:", "Favorites");
    rig.click("Save: ⌘S");
    assert!(rig.shared.borrow().state.is_recording());
    switch(&mut rig, true);
    assert_eq!(area(&rig), "menus");
    assert!(place(&rig, "Save").is_some(), "the group over Save is open: {:?}", rows(&rig));
    assert!(!rig.shared.borrow().state.is_recording(), "the cell that recorded is gone");
}

/// An automation call that names no options reads nothing from them: the area it picks stays, and so do the entries.
#[trial]
fn a_call_without_the_options_leaves_show_alone() {
    let mut keymap = fixture::keymap(Platform::Mac);
    let mut options = fixture::options();
    options.own_areas = true;
    options.areas = vec![Area::new("tools", "Tools", is_tool), Area::new("menus", "Menus", |def| !def.paths.is_empty())];
    let mut state = DialogState::new();
    let shown = Rc::new(RefCell::new(Vec::new()));
    let areas = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        if !areas.borrow().is_empty() {
            ShortcutsDialog::new(&mut keymap).set_json_field(ui, &mut state, "area", &json!("menus")).expect("Show lists the area");
        }
        ShortcutsDialog::new(&mut keymap).options(&options).show(ui, &mut state);
        areas.borrow_mut().push(state.snapshot(&keymap).expect("the dialog has shown").area);
    });
    fixture.settle();
    let shown = shown.borrow();
    assert_eq!(shown.first().map(String::as_str), Some("tools"));
    assert_eq!(shown.last().map(String::as_str), Some("menus"));
}

/// Go to Conflict into an area whose commands the rule hides before the next pass: the dialog does not stay there.
#[trial]
fn an_area_gone_to_can_go_too() {
    SWITCHED.set(false);
    let mut keymap = fixture::keymap(Platform::Mac);
    let mut options = fixture::options();
    options.own_areas = true;
    options.visible = Some(no_tools_when_switched);
    options.areas = vec![Area::new("menus", "Menus", |def| !def.paths.is_empty()), Area::new("tools", "Tools", is_tool)];
    let mut state = DialogState::new();
    let shown = Rc::new(RefCell::new(Vec::new()));
    let areas = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        ShortcutsDialog::new(&mut keymap).options(&options).show(ui, &mut state);
        let area = state.snapshot(&keymap).expect("the dialog has shown").area;
        // The app hides the tools in the frame that goes to one.
        SWITCHED.set(SWITCHED.get() || area == "tools");
        areas.borrow_mut().push(area);
    });
    fixture.room(egui::vec2(1000.0, 700.0));
    fixture.settle();
    let click = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("no control labelled {label:?}"));
        fixture.click(&target);
        fixture.settle();
    };
    click(&mut fixture, "Save: ⌘S");
    fixture.key(egui::Key::M, egui::Modifiers::NONE);
    fixture.settle();
    click(&mut fixture, "Accept and Go to Conflict");
    let shown = shown.borrow();
    assert!(shown.iter().any(|area| area == "tools"), "it went to the tool: {shown:?}");
    assert_eq!(shown.last().map(String::as_str), Some("menus"));
}

/// While the rule hides every command Show has no entry; the dialog takes the first one Show has again.
#[trial]
fn the_dialog_finds_an_area_after_show_was_empty() {
    let mut rig = rig(|options| {
        options.area_tabs = true;
        options.own_areas = true;
        options.visible = Some(no_tools_when_switched);
        options.areas = vec![Area::new("tools", "Tools", is_tool)];
    });
    switch(&mut rig, true);
    assert!(rig.names_with(Role::TAB, "").is_empty() && rows(&rig).is_empty(), "nothing is listed: {:?}", rows(&rig));
    rig.shared.borrow_mut().options.areas = vec![Area::new("menus", "Menus", |def| !def.paths.is_empty())];
    rig.pass();
    assert_eq!(area(&rig), "menus");
    assert!(place(&rig, "Save").is_some(), "with its rows: {:?}", rows(&rig));
}

/// A rule that hides the command whose cell records ends the recording: the cell is gone, and the keys go back to the
/// app. A recording in a row that stays goes on.
#[trial]
fn hiding_the_recorded_command_ends_the_recording() {
    let mut rig = rig(|options| options.visible = Some(no_tools_when_switched));
    let recording = |rig: &Rig| rig.shared.borrow().state.is_recording();
    rig.click("Marquee Tool: M");
    assert!(recording(&rig), "a press on the cell records");
    switch(&mut rig, true);
    assert!(!recording(&rig), "the cell is gone");
    assert_eq!(rig.bindings("tool.marquee"), ["M"], "and its shortcut stays");

    rig.click("Save: ⌘S");
    switch(&mut rig, false);
    assert!(recording(&rig), "Save's cell is still there");
}

/// The built-in Show entries follow the rule too: a declared panel's entry goes and comes back with its commands.
#[trial]
fn the_built_in_show_entries_follow_the_visible_rule() {
    let mut rig = rig(|options| {
        options.area_tabs = true;
        options.visible = Some(|def| def.scope.is_app() || SWITCHED.get());
    });
    let tabs = |rig: &Rig| rig.names_with(Role::TAB, "");
    assert!(!tabs(&rig).iter().any(|tab| tab == "Timeline Panel"), "its one command is hidden: {:?}", tabs(&rig));
    switch(&mut rig, true);
    assert!(tabs(&rig).iter().any(|tab| tab == "Timeline Panel"), "its command is listed: {:?}", tabs(&rig));
}

/// Sorting by label turned on in an open dialog sorts the rows of each group.
#[trial]
fn sorting_by_label_shows_at_once() {
    let mut rig = rig(|_| {});
    assert!(above(&rig, "Save", "Export…"), "catalog order: {:?}", rows(&rig));
    rig.shared.borrow_mut().options.sort_by_label = true;
    rig.pass();
    assert!(above(&rig, "Export…", "Save"), "sorted: {:?}", rows(&rig));
}

/// An app that replaces its keymap while the dialog is open can give a command another name or another submenu and keep
/// its id and its place in the catalog: the row shows the new texts.
#[trial]
fn a_command_changed_in_place_shows_its_new_name_and_menu_path_at_once() {
    let mut rig = rig(|_| {});
    let painted = |rig: &Rig, part: &str| rig.fixture.texts().iter().any(|run| run.text.contains(part));
    assert!(place(&rig, "Bring to Front").is_some() && painted(&rig, "Arrange"), "{:?}", rows(&rig));
    rig.replace_commands(|catalog| {
        let front = catalog.iter_mut().find(|def| def.command.id == "object.front").expect("Bring to Front");
        front.label = "Raise to Top".into();
        front.paths = vec![["Object", "Arrange", "Raise to Top"].map(str::to_owned).to_vec()];
    });
    assert!(place(&rig, "Raise to Top").is_some() && place(&rig, "Bring to Front").is_none(), "the new name: {:?}", rows(&rig));
    rig.replace_commands(|catalog| {
        let front = catalog.iter_mut().find(|def| def.command.id == "object.front").expect("Raise to Top");
        front.paths = vec![["Object", "Stacking", "Raise to Top"].map(str::to_owned).to_vec()];
    });
    assert!(painted(&rig, "Stacking") && !painted(&rig, "Arrange"), "the new submenu");
}

/// A fixed row the app changes while Fixed Keys is on screen shows its new text.
#[trial]
fn a_changed_fixed_row_shows_at_once() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.fixed = vec![FixedRow::new("Canvas", "Pan", "Space")];
    });
    let painted = |rig: &Rig, text: &str| rig.fixture.texts().iter().any(|painted| painted.text == text);
    assert!(painted(&rig, "Pan"), "the fixed row shows");
    rig.shared.borrow_mut().options.fixed = vec![FixedRow::new("Canvas", "Zoom", "Space")];
    rig.pass();
    assert!(painted(&rig, "Zoom") && !painted(&rig, "Pan"), "the new row is in its place");
}

/// Giving mouse shortcuts a column of their own moves a command's click out of the shortcut column.
#[trial]
fn the_mouse_column_takes_the_clicks_at_once() {
    SWITCHED.set(false);
    let mut rig = Rig::tuned(Platform::Windows, |_| {});
    rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse("Shift+LMB").expect("a click"), Policy::Keep).expect("assigns");
    rig.pass();
    let click = "Save: Shift + LMB";
    assert!(rig.has(click), "the click shows among the shortcuts: {:?}", rig.names_with(Role::BUTTON, "Save"));
    rig.shared.borrow_mut().options.clicks = ClickCells::Column;
    rig.pass();
    let column = rig.named("Mouse", Role::COLUMN_HEADER).rect;
    assert!(column.x_range().contains(rig.find(click).rect.center().x), "the click is in the Mouse column");
}

/// A recording over a click ends when the click moves to the other column: neither column shows a recorder for it.
#[trial]
fn moving_the_clicks_to_another_column_ends_a_recording_over_one() {
    for (from, to) in [(ClickCells::None, ClickCells::Column), (ClickCells::Column, ClickCells::None)] {
        let mut rig = Rig::tuned(Platform::Windows, |options| options.clicks = from);
        let click = Binding::parse("Shift+LMB").expect("a click");
        rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), click, Policy::Keep).expect("assigns");
        rig.pass();
        rig.click("Save: Shift + LMB");
        assert!(rig.shared.borrow().state.is_recording(), "a press on the click records over it: {from:?}");
        rig.shared.borrow_mut().options.clicks = to;
        rig.pass();
        assert!(!rig.shared.borrow().state.is_recording(), "its cell went: {from:?} to {to:?}");
    }
}

/// A chord that waits in a cell for Accept goes with its row: OK does not give it to a command no area lists. One that
/// waits in a row that stays is committed.
#[trial]
fn a_chord_waiting_in_a_hidden_row_is_dropped() {
    // Either rule can take the row away: the one for the whole table, or the one of its only area.
    for whole_table in [true, false] {
        let mut rig = rig(|options| {
            options.cell_edit = CellEdit::Pending;
            if whole_table {
                options.visible = Some(no_tools_when_switched);
            } else {
                options.own_areas = true;
                options.areas = vec![Area::new("main", "Main", |def| def.scope.is_app() && no_tools_when_switched(def))];
            }
        });
        rig.click("Marquee Tool: M");
        rig.press(egui::Modifiers::NONE, egui::Key::F11);
        switch(&mut rig, true);
        rig.click("Save: ⌘S");
        assert_eq!(rig.bindings("tool.marquee"), ["M"], "recording elsewhere commits a waiting chord, and none waits");
        rig.press(egui::Modifiers::NONE, egui::Key::F12);
        switch(&mut rig, false);
        rig.click("OK");
        assert_eq!(rig.bindings("tool.marquee"), ["M"]);
        assert_eq!(rig.bindings("file.save"), ["F12"], "Save's row stayed");
    }
}

/// A chord waiting in the row of a command that no area lists, reached with Go to Conflict, is still there for OK after
/// the user picks another area: no rule took its row away.
#[trial]
fn a_waiting_chord_outlives_a_change_of_area() {
    let mut rig = rig(|options| {
        options.cell_edit = CellEdit::Pending;
        options.own_areas = true;
        options.areas = vec![Area::new("tools", "Tool List", is_tool)];
    });
    rig.click("Marquee Tool: M");
    rig.press(egui::Modifiers::COMMAND, egui::Key::E);
    rig.click("Accept and Go to Conflict");
    rig.click("Export…: None");
    rig.press(egui::Modifiers::NONE, egui::Key::F11);
    rig.choose("Show:", "Tool List");
    rig.click("OK");
    assert_eq!(rig.bindings("file.export"), ["F11"]);
}

/// A chord waiting in a row of the whole catalog, where Go to Conflict led, stays when a rule takes the command out of
/// its area: the row is still on screen. It goes when the user picks an area, which takes the row off the screen.
#[trial]
fn a_waiting_chord_stays_with_a_row_still_on_screen() {
    for (leaves, kept) in [(false, "F11"), (true, "Cmd+E")] {
        let mut rig = rig(|options| {
            options.cell_edit = CellEdit::Pending;
            options.own_areas = true;
            options.areas = vec![Area::new("tools", "Tool List", |def| is_tool(def) && !(def.command.id == "tool.marquee" && SWITCHED.get()))];
        });
        rig.click("Marquee Tool: M");
        rig.press(egui::Modifiers::COMMAND, egui::Key::E);
        rig.click("Accept and Go to Conflict");
        assert_eq!(area(&rig), "all", "no area lists Export…");
        rig.click("Marquee Tool: ⌘E");
        rig.press(egui::Modifiers::NONE, egui::Key::F11);
        switch(&mut rig, true);
        assert!(place(&rig, "Marquee Tool").is_some(), "its row still shows: {:?}", rows(&rig));
        if leaves {
            rig.choose("Show:", "Tool List");
            assert!(place(&rig, "Marquee Tool").is_none(), "the area does not list it: {:?}", rows(&rig));
        }
        rig.click("OK");
        assert_eq!(rig.bindings("tool.marquee"), [kept], "leaves the row: {leaves}");
    }
}

/// Use Default puts a chord into a cell that was not open. When a rule takes the command out of its only area before the
/// next pass, that chord goes with the row, and OK does not commit it.
#[trial]
fn a_default_waiting_in_a_row_hidden_at_once_is_dropped() {
    SWITCHED.set(false);
    let mut km = fixture::keymap(Platform::Mac);
    let marquee = CommandRef::from("tool.marquee");
    km.assign(&marquee, Binding::parse("F11").expect("a chord"), Policy::Keep).expect("assigns");
    assert!(km.remove(&marquee, &Binding::parse("M").expect("a chord")));
    let keymap = Rc::new(RefCell::new(km));
    let shared = Rc::clone(&keymap);
    let mut options = fixture::options();
    options.cell_edit = CellEdit::Pending;
    options.own_areas = true;
    options.areas = vec![Area::new("main", "Main", |def| def.scope.is_app() && no_tools_when_switched(def))];
    let mut state = DialogState::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut keymap = shared.borrow_mut();
        ShortcutsDialog::new(&mut keymap).options(&options).show(ui, &mut state);
        // The app hides the tools in the frame that puts the default into the cell.
        let waits = state.snapshot(&keymap).expect("the dialog has shown").recording.is_some();
        SWITCHED.set(SWITCHED.get() || waits);
    });
    fixture.room(egui::vec2(1000.0, 700.0));
    fixture.settle();
    let click = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("no control labelled {label:?}"));
        fixture.click(&target);
        fixture.settle();
    };
    click(&mut fixture, "Restore the default for Marquee Tool");
    assert!(SWITCHED.get(), "the default waited in the cell");
    click(&mut fixture, "OK");
    let bindings: Vec<String> = keymap.borrow().bindings(&marquee).iter().map(ToString::to_string).collect();
    assert_eq!(bindings, ["F11"], "OK commits nothing to the hidden command");
}

/// Two categories with one label that change places are still two: the arrow keys go on from the shown one.
#[trial]
fn categories_with_one_label_can_change_places() {
    let mut rig = rig(|options| {
        options.layout = Layout::CommandLists;
        options.own_areas = true;
        options.areas = vec![
            Area::new("tools", "List", is_tool),
            Area::new("panels", "List", |def| !def.scope.is_app()),
            Area::new("menus", "Menu List", |def| !def.paths.is_empty()),
        ];
    });
    rig.click("Menu List");
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowUp);
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowUp);
    assert_eq!(area(&rig), "tools");
    rig.shared.borrow_mut().options.areas.swap(0, 1);
    rig.pass();
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowDown);
    assert_eq!(area(&rig), "menus", "the one below it");
}

/// The arrow keys go on from the shown category when a rule takes one above it away.
#[trial]
fn the_categories_keep_the_keyboard_on_the_shown_one() {
    let mut rig = rig(|options| {
        options.layout = Layout::CommandLists;
        options.own_areas = true;
        options.visible = Some(no_tools_when_switched);
        options.areas = vec![
            Area::new("tools", "Tool List", is_tool),
            Area::new("panels", "Panel List", |def| !def.scope.is_app()),
            Area::new("menus", "Menu List", |def| !def.paths.is_empty()),
            Area::new("all", "Everything", |_| true),
        ];
    });
    rig.click("Menu List");
    switch(&mut rig, true);
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowUp);
    assert_eq!(area(&rig), "panels", "the one above it");
}

/// The keyboard does not stay at the old place when the app's fixed rows change under it: Enter would close the group
/// that came there.
#[trial]
fn changed_fixed_rows_start_the_keyboard_over() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.fixed = [("Canvas", "Pan", "Space"), ("Canvas", "Turn", "F4"), ("Text", "Next Word", "F2"), ("View", "Zoom", "F3")]
            .map(|(group, label, keys)| FixedRow::new(group, label, keys))
            .to_vec();
    });
    let painted = |rig: &Rig, text: &str| rig.fixture.texts().iter().any(|painted| painted.text == text);
    rig.fixture.click(&rig.named("Text", Role::HEADING));
    rig.pass();
    assert!(!painted(&rig, "Next Word"), "a press on the header closes the group");
    // One line fewer above: the View header comes to the place of the Text header.
    rig.shared.borrow_mut().options.fixed.remove(0);
    rig.pass();
    rig.press(egui::Modifiers::NONE, egui::Key::Enter);
    assert!(painted(&rig, "Zoom"), "the View group, now where Text was, stays open");
}

/// The same with every group closed, when the headers are the only lines: Enter would open the group that came there.
#[trial]
fn changed_closed_groups_start_the_keyboard_over() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.fixed = [("Canvas", "Pan", "Space"), ("Text", "Next Word", "F2"), ("View", "Zoom", "F3")]
            .map(|(group, label, keys)| FixedRow::new(group, label, keys))
            .to_vec();
    });
    let painted = |rig: &Rig, text: &str| rig.fixture.texts().iter().any(|painted| painted.text == text);
    for group in ["Canvas", "View", "Text"] {
        rig.fixture.click(&rig.named(group, Role::HEADING));
        rig.pass();
    }
    assert!(!["Pan", "Next Word", "Zoom"].iter().any(|row| painted(&rig, row)), "every group is closed");
    rig.press(egui::Modifiers::NONE, egui::Key::Enter);
    assert!(painted(&rig, "Next Word"), "the keyboard is on the header pressed last");
    rig.press(egui::Modifiers::NONE, egui::Key::Enter);
    assert!(!painted(&rig, "Next Word"), "and Enter closes its group again");
    rig.shared.borrow_mut().options.fixed.remove(0);
    rig.pass();
    rig.press(egui::Modifiers::NONE, egui::Key::Enter);
    assert!(!painted(&rig, "Zoom"), "the View group, now where Text was, stays closed");
}

/// The table's texts follow the interface language, also between languages that fold search text alike.
#[trial]
fn a_changed_language_shows_at_once() {
    let host = |code: &str, file: &str| {
        let (i18n, problems) = craft_i18n::I18n::from_owned([(code.to_owned(), String::new(), format!("\tFile\t{file}\n"))], &[code]);
        assert!(problems.is_empty() && i18n.check_all().is_empty(), "{problems:?} {:?}", i18n.check_all());
        let lang = i18n.from_code(code).expect("the language is offered");
        Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).lang(lang).build())
    };
    let mut rig = rig(|_| {});
    rig.fixture.host(host("fr", "Fichier"));
    rig.pass();
    assert!(rig.has_role(Role::HEADING, "Fichier"), "{:?}", rig.names_with(Role::HEADING, ""));
    rig.fixture.host(host("de", "Datei"));
    rig.pass();
    assert!(rig.has_role(Role::HEADING, "Datei"), "{:?}", rig.names_with(Role::HEADING, ""));
}

/// Go to a command that no Show entry lists shows it in the whole catalog, and a later pass does not move the dialog
/// off it.
#[trial]
fn a_command_outside_every_area_stays_on_screen() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.areas = vec![Area::new("tools", "Tools", is_tool)];
    });
    rig.click("Marquee Tool: M");
    rig.press(egui::Modifiers::COMMAND, egui::Key::E);
    rig.click("Accept and Go to Conflict");
    rig.pass();
    assert!(place(&rig, "Export…").is_some(), "the holder's row shows: {:?}", rows(&rig));
}

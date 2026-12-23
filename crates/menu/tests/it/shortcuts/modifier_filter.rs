//! The filter by modifier key (`Options::modifier_filter`): the toggles beside Filter and the rows they leave.

use craft_behavior::Mixed;
use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, Keymap, Platform, Policy, Scope, Scopes, Trigger};
use craft_menu::shortcuts::{Area, FixedRow, Options};
use craft_ui::contract::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::Rig;

const COMMAND: &str = "⌘ Command";
const CONTROL: &str = "⌃ Control";
const OPTION: &str = "⌥ Option";
const SHIFT: &str = "⇧ Shift";

fn offered(options: &mut Options) {
    options.modifier_filter = true;
}

fn assign(rig: &Rig, command: &str, binding: &str) {
    let binding = Binding::parse(binding).unwrap_or_else(|e| panic!("{binding}: {e}"));
    rig.shared.borrow_mut().km.assign(&CommandRef::from(command), binding, Policy::Keep).expect("assigns");
}

/// Whether a row's name starts with each of `names`, in that order.
fn listed<const N: usize>(rig: &Rig, names: [&str; N]) -> [bool; N] {
    let rows = rig.names_with(Role::ROW, "");
    names.map(|name| rows.iter().any(|row| row.starts_with(name)))
}

fn is_on(rig: &Rig, toggle: &str) -> bool {
    rig.fixture.tree().toggled_of(rig.find(toggle).node) == Some(Mixed::Same(true))
}

/// Not asked for, the dialog has no toggles. Asked for, all of them start off and every command is listed; with some on,
/// a row stays when one of its command's shortcuts uses all of them.
#[trial]
fn the_modifiers_that_are_on_leave_the_commands_with_one_shortcut_that_uses_them_all() {
    const NAMES: [&str; 5] = ["Save", "Save As…", "Export…", "Bring to Front", "Marquee Tool"];
    let plain = Rig::mac();
    assert!([COMMAND, CONTROL, OPTION, SHIFT].iter().all(|toggle| !plain.has(toggle)), "the filter is opt-in");

    let mut rig = Rig::tuned(Platform::Mac, offered);
    // Export… holds Command in one shortcut and Shift in another.
    assign(&rig, "file.export", "Shift+F5");
    rig.pass();
    assert!([COMMAND, CONTROL, OPTION, SHIFT].iter().all(|toggle| !is_on(&rig, toggle)), "all off at first");
    assert_eq!(listed(&rig, NAMES), [true; 5]);

    rig.click(COMMAND);
    assert!(is_on(&rig, COMMAND), "the toggle says it is on");
    assert_eq!(listed(&rig, NAMES), [true, true, true, false, false], "no row without a Command shortcut");

    rig.click(SHIFT);
    let rows = rig.names_with(Role::ROW, "");
    assert!(rows.iter().any(|row| row.starts_with("Save As…")), "⇧⌘S uses both: {rows:?}");
    assert!(!rows.iter().any(|row| row.starts_with("Export…")), "no one shortcut of Export… uses both: {rows:?}");

    rig.click(COMMAND);
    assert_eq!(listed(&rig, ["Save As…", "Export…", "Bring to Front"]), [true, true, false], "Shift alone");
    rig.click(SHIFT);
    assert_eq!(listed(&rig, NAMES), [true; 5], "all off lists every command again");
}

/// The toggles are the keymap's platform's: off macOS Ctrl, Alt and Shift, where Ctrl finds a shortcut written with the
/// command modifier; on macOS Control and Command are two keys. A read-only dialog has them too.
#[trial]
fn the_toggles_follow_the_keymaps_platform() {
    let mut windows = Rig::tuned(Platform::Windows, |options| {
        offered(options);
        options.editable = false;
    });
    assert!(["Ctrl", "Alt", "Shift"].iter().all(|toggle| windows.has(toggle)));
    assert!([COMMAND, CONTROL, OPTION, SHIFT, "Control", "Option"].iter().all(|toggle| !windows.has(toggle)));
    windows.click("Ctrl");
    assert_eq!(listed(&windows, ["Save", "Marquee Tool"]), [true, false], "Ctrl+S uses Ctrl");

    let mut mac = Rig::tuned(Platform::Mac, offered);
    assign(&mac, "object.front", "Ctrl+J");
    mac.pass();
    mac.click(CONTROL);
    assert_eq!(listed(&mac, ["Bring to Front", "Save"]), [true, false], "⌘S does not use Control");
}

/// The modifiers narrow what Show, Filter and Search leave, and an empty result says so as theirs does.
#[trial]
fn the_modifiers_combine_with_show_filter_and_search() {
    let mut rig = Rig::tuned(Platform::Mac, offered);
    assign(&rig, "object.front", "Cmd+J");
    rig.pass();
    rig.click(COMMAND);
    rig.choose("Filter:", "Changed");
    assert_eq!(listed(&rig, ["Bring to Front", "Save"]), [true, false], "the one changed command");
    rig.click(SHIFT);
    assert!(rig.names_with(Role::ROW, "Bring to Front").is_empty(), "⌘J has no Shift");
    assert!(rig.has("No matching commands"), "the empty table says why");

    rig.choose("Filter:", "All");
    rig.click(SHIFT);
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("save");
    rig.fixture.settle();
    assert_eq!(listed(&rig, ["Save", "Save As…", "Export…"]), [true, true, false], "the search's hits on Command");
    rig.click(SHIFT);
    assert_eq!(rig.names_with(Role::ROW, "Save").len(), 1, "Save As… alone uses Shift too");
}

/// Hold and mouse shortcuts count by the modifiers held with them.
#[trial]
fn hold_and_mouse_shortcuts_count() {
    let command = |id: &str, label: &str, key: &str| {
        CommandDef::new(id, label, Scope::app()).with_default(Binding::parse(key).unwrap_or_else(|e| panic!("{key}: {e}")))
    };
    let catalog = vec![
        command("view.peek", "Peek", "Hold Shift+K"),
        command("mouse.line", "Paint a straight line", "Shift+LMB").with_kind(CommandKind::Gesture),
        command("view.zoom", "Zoom", "Z"),
    ];
    let mut keymap = Keymap::new(catalog, Scopes::new(), Platform::Mac);
    keymap.set_holds(true);
    let mut rig = Rig::new(keymap, Options::default().with(offered), None);
    rig.click(SHIFT);
    assert_eq!(listed(&rig, ["Peek", "Paint a straight line", "Zoom"]), [true, true, false]);
}

/// In an entry listed as a tree, the menus over the commands the modifiers leave show open, as over a search's hits,
/// and are closed again without them.
#[trial]
fn the_modifiers_open_the_menus_of_a_tree() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        offered(options);
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !matches!(def.kind, CommandKind::Tool { .. })).tree().key_rows()];
    });
    assert_eq!(listed(&rig, ["Save As…"]), [false], "the menus open closed");
    rig.click(SHIFT);
    assert_eq!(listed(&rig, ["Save As…", "Export…"]), [true, false]);
    assert!(rig.has_role(Role::HEADING, "File") && !rig.has_role(Role::HEADING, "Object"), "only the menus over a command it leaves");
    rig.click(SHIFT);
    assert_eq!(listed(&rig, ["Save As…"]), [false], "closed as before");
}

/// A fixed row counts by its trigger, or by its keys where they spell one; keys that spell none use no modifier.
#[trial]
fn fixed_rows_count_by_their_trigger_or_their_keys() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        offered(options);
        options.fixed = vec![
            FixedRow::new("Canvas", "Constrain", "Shift while dragging").chord(Trigger::parse("Shift+K").expect("a trigger")),
            FixedRow::new("Canvas", "Nudge", "⇧↑"),
            FixedRow::new("Canvas", "Zoom", "⌘+"),
            FixedRow::new("Canvas", "Pan", "Drag with Space"),
        ];
    });
    rig.choose("Show:", "Fixed Keys");
    assert_eq!(listed(&rig, ["Constrain", "Nudge", "Zoom", "Pan"]), [true; 4]);
    rig.click(SHIFT);
    assert_eq!(listed(&rig, ["Constrain", "Nudge", "Zoom", "Pan"]), [true, true, false, false]);
}

/// Tab reaches the toggles, and Space turns the focused one on and off, which keeps the focus.
#[trial]
fn the_toggles_work_by_keyboard() {
    let mut rig = Rig::tuned(Platform::Mac, offered);
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.settle();
    let toggle = rig.find(SHIFT).node;
    let reached = (0..12).any(|_| {
        rig.press(Modifiers::SHIFT, Key::Tab);
        rig.fixture.tree().focused_key() == toggle
    });
    assert!(reached, "Shift+Tab from the search field reaches the last toggle before it");
    rig.press(Modifiers::NONE, Key::Space);
    assert!(is_on(&rig, SHIFT));
    assert_eq!(listed(&rig, ["Save As…", "Export…"]), [true, false]);
    assert_eq!(rig.fixture.tree().focused_key(), rig.find(SHIFT).node, "the toggle keeps the focus");
    rig.press(Modifiers::NONE, Key::Space);
    assert!(!is_on(&rig, SHIFT));
}

/// Going to the command that holds a shortcut shows its row, so it turns off the modifiers that hid it.
#[trial]
fn going_to_a_conflict_turns_the_modifiers_off() {
    let mut rig = Rig::tuned(Platform::Mac, offered);
    rig.click(SHIFT);
    assert_eq!(listed(&rig, ["Export…"]), [false]);
    rig.click("Save As…: ⇧⌘S");
    rig.press(Modifiers::COMMAND, Key::E);
    rig.click("Accept and Go to Conflict");
    assert!(!is_on(&rig, SHIFT));
    assert_eq!(listed(&rig, ["Export…"]), [true]);
}

/// A toggle turned on by an assistive tool leaves the focus in the cell being recorded into. It ends the recording all
/// the same, so the dialog does not wait for a shortcut in a row it no longer shows.
#[trial]
fn hiding_the_row_being_recorded_ends_the_recording() {
    let mut rig = Rig::tuned(Platform::Mac, offered);
    rig.click("Save: ⌘S");
    assert!(rig.shared.borrow().state.is_recording());
    let shift = rig.find(SHIFT);
    rig.fixture.access(AccessActionKind::Click, &shift);
    rig.fixture.settle();
    assert_eq!(listed(&rig, ["Save As…", "Export…"]), [true, false]);
    assert!(!rig.shared.borrow().state.is_recording());
    rig.press(Modifiers::COMMAND, Key::J);
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
}

/// The toggles stay inside a narrow dialog, clear of Filter.
#[trial]
fn the_toggles_stay_inside_a_narrow_dialog() {
    let rig = Rig::tuned(Platform::Mac, |options| {
        offered(options);
        options.size = Some(egui::vec2(560.0, 500.0));
    });
    let dialog = rig.fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
    let filter = rig.control("Filter:", Role::COMBO_BOX).rect;
    for toggle in [COMMAND, CONTROL, OPTION, SHIFT] {
        let rect = rig.find(toggle).rect;
        assert!(dialog.contains_rect(rect), "{toggle} at {rect:?} in {dialog:?}");
        assert!(!rect.intersects(filter), "{toggle} at {rect:?} over Filter at {filter:?}");
    }
}

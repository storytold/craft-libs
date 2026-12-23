//! The table sorted by its column headers (`Options::sortable_columns`).

use craft_keymap::{Binding, CommandDef, CommandRef, Keymap, Platform, Policy, Scope, Scopes, Trigger};
use craft_menu::shortcuts::{Area, ClickCells, FixedRow, Layout, Options};
use craft_ui::contract::Role;
use craft_ui::testing::{Target, trial};
use egui::{Key, Modifiers};
use serde_json::json;

use super::fixture::Rig;

/// A Mac dialog over the fixture catalog whose headers sort, with the options `tune` sets besides.
fn rig(tune: impl FnOnce(&mut Options)) -> Rig {
    Rig::tuned(Platform::Mac, |options| {
        options.sortable_columns = true;
        tune(options);
    })
}

fn shortcut(text: &str) -> Binding {
    Binding::parse(text).expect("a shortcut")
}

/// Gives `command` these shortcuts and no other.
fn bind(rig: &mut Rig, command: &str, shortcuts: &[&str]) {
    let command = CommandRef::from(command);
    rig.shared.borrow_mut().km.clear(&command);
    for text in shortcuts {
        rig.shared.borrow_mut().km.assign(&command, shortcut(text), Policy::Keep).expect("assigns");
    }
    rig.pass();
}

/// The names of the nodes of `role`, from the top of the table down.
fn listed(rig: &Rig, role: Role) -> Vec<String> {
    let tree = rig.fixture.tree();
    let mut nodes = rig.fixture.by_role(role);
    nodes.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    nodes.into_iter().filter_map(|node| tree.name_of(node.node).map(str::to_owned)).collect()
}

/// The rows' names from the top down, without the notes after a command's name.
fn rows(rig: &Rig) -> Vec<String> {
    listed(rig, Role::ROW).into_iter().map(|name| name.split(" (").next().unwrap_or_default().to_owned()).collect()
}

fn header(rig: &Rig, name: &str) -> Target {
    rig.named(name, Role::COLUMN_HEADER)
}

/// Presses the header of the column `name`.
fn sort_by(rig: &mut Rig, name: &str) {
    let header = header(rig, name);
    rig.fixture.click(&header);
    rig.fixture.settle();
}

/// What the header of the column `name` tells a screen reader: `Some(true)` while its rows are descending.
fn sorted(rig: &Rig, name: &str) -> Option<bool> {
    rig.fixture.tree().sort_of(header(rig, name).node)
}

/// The texts painted on the row named `row` under the header of the column `column`.
fn cell(rig: &Rig, row: &str, column: &str) -> Vec<String> {
    let (row, column) = (rig.named(row, Role::ROW).rect, header(rig, column).rect);
    let inside = |at: egui::Pos2| column.x_range().contains(at.x) && row.y_range().contains(at.y);
    rig.fixture.texts().iter().filter(|text| inside(text.rect.center())).map(|text| text.text.clone()).collect()
}

fn reversed(mut rows: Vec<String>) -> Vec<String> {
    rows.reverse();
    rows
}

#[trial]
fn without_the_option_the_headers_do_not_sort() {
    let mut rig = Rig::mac();
    let (headings, rows_before) = (listed(&rig, Role::HEADING), rows(&rig));
    assert!(!rig.has_role(Role::COLUMN_HEADER, "Menu"), "no Menu column");
    for name in ["Command", "Shortcut"] {
        assert!(!rig.fixture.tree().declares_sort(header(&rig, name).node), "{name} offers no sort");
        sort_by(&mut rig, name);
    }
    assert_eq!((listed(&rig, Role::HEADING), rows(&rig)), (headings, rows_before), "a press on a header changes nothing");
}

/// By Command the menu headings go and every command stands by its name, in a read-only dialog too. The Menu column
/// says where each command is, and the header says how the rows are sorted.
#[trial]
fn by_command_the_rows_are_one_list_in_name_order() {
    for editable in [true, false] {
        let mut rig = rig(|options| options.editable = editable);
        assert!(rig.has_role(Role::HEADING, "File"), "the dialog opens grouped by menu");
        sort_by(&mut rig, "Command");
        assert!(!rig.has_role(Role::HEADING, "File") && !rig.has_role(Role::HEADING, "Tools"), "no menu headings");
        let by_name = ["Bold", "Bring to Front", "Elliptical Marquee Tool", "Export…", "Loop", "Marquee Tool", "Save", "Save As…"];
        assert_eq!(rows(&rig), by_name);
        assert_eq!((sorted(&rig, "Command"), sorted(&rig, "Shortcut")), (Some(false), None));

        assert_eq!(cell(&rig, "Bring to Front", "Menu"), ["Object › Arrange"], "the menus over a command");
        assert!(rig.has("Object › Arrange"), "a screen reader finds it too");
        assert_eq!(cell(&rig, "Loop", "Menu"), ["Timeline Panel"], "the group of a command in no menu");
        assert_eq!(cell(&rig, "Bring to Front", "Command"), ["Bring to Front"], "the path is not said twice");

        sort_by(&mut rig, "Command");
        assert_eq!(rows(&rig), reversed(by_name.map(str::to_owned).to_vec()), "a second press turns the list round");
        assert_eq!(sorted(&rig, "Command"), Some(true));
    }
}

/// By Shortcut the commands of one key stand together, the one with fewer modifiers first, mouse shortcuts after the
/// keys; a command without a shortcut is last whichever way the list runs.
#[trial]
fn by_shortcut_the_rows_follow_their_keys_and_the_ones_without_come_last() {
    let mut rig = rig(|_| {});
    bind(&mut rig, "file.export", &["S"]);
    bind(&mut rig, "timeline.loop", &[]);
    bind(&mut rig, "type.bold", &["Shift+MMB"]);

    sort_by(&mut rig, "Shortcut");
    assert_eq!(
        rows(&rig),
        ["Elliptical Marquee Tool", "Marquee Tool", "Export…", "Save", "Save As…", "Bold", "Bring to Front", "Loop"],
        "M, S, ⌘S, ⇧⌘S, the mouse button, then the two without a shortcut"
    );
    assert_eq!((sorted(&rig, "Shortcut"), sorted(&rig, "Command")), (Some(false), None));

    sort_by(&mut rig, "Shortcut");
    assert_eq!(
        rows(&rig),
        ["Bold", "Save As…", "Save", "Export…", "Elliptical Marquee Tool", "Marquee Tool", "Bring to Front", "Loop"],
        "the shortcuts turn round and the commands without one stay last"
    );
}

/// With mouse shortcuts in a column of their own, a command that has only those has nothing in the Shortcut column, so
/// it stands with the commands without a shortcut there.
#[trial]
fn a_command_with_only_a_mouse_column_shortcut_has_no_place_by_shortcut() {
    let mut rig = rig(|options| options.clicks = ClickCells::Column);
    bind(&mut rig, "object.front", &["Shift+MMB"]);
    bind(&mut rig, "file.export", &[]);
    sort_by(&mut rig, "Shortcut");
    assert_eq!(rows(&rig).split_off(6), ["Bring to Front", "Export…"], "after every command with a key, by name");
}

/// The Menu header gives a tree back as it was left, with its open and closed menus; sorted, the tree is one list, and
/// a command's shortcuts stay on lines next to each other.
#[trial]
fn the_menu_header_brings_back_the_tree_as_it_was() {
    let mut rig = rig(|options| {
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |def| !def.paths.is_empty()).tree().key_rows()];
    });
    bind(&mut rig, "file.save", &["Cmd+S", "F2"]);
    let file = rig.named("File", Role::HEADING);
    rig.fixture.click(&file);
    rig.fixture.settle();
    let tree = (listed(&rig, Role::HEADING), rows(&rig));

    sort_by(&mut rig, "Shortcut");
    assert_eq!(rows(&rig), ["Export…", "Save", "Save", "Save As…", "Bring to Front"], "every command, in closed menus too");
    let chip = |name: &str| rig.named(name, Role::BUTTON).rect;
    assert!(chip("Save: ⌘S").bottom() <= chip("Save: F2").top(), "Save stands at its first shortcut, its second below it");

    sort_by(&mut rig, "Menu");
    assert_eq!((listed(&rig, Role::HEADING), rows(&rig)), tree);
    assert_eq!((sorted(&rig, "Command"), sorted(&rig, "Shortcut")), (None, None));
}

/// Fixed Keys sort as commands do; a row whose keys are not a shortcut comes after the ones whose are.
#[trial]
fn fixed_keys_sort_too() {
    let fixed = |group: &str, label: &str, keys: &str| FixedRow::new(group, label, keys);
    let chord = |keys: &str| Trigger::parse(keys).expect("a chord");
    let mut rig = rig(|options| {
        options.fixed = vec![
            fixed("Canvas", "Zoom", "Wheel"),
            fixed("Canvas", "Pan", "Space").chord(chord("Space")),
            fixed("Text", "Accept", "⌘Return").chord(chord("Cmd+Enter")),
        ];
    });
    rig.choose("Show:", "Fixed Keys");
    let names = |rig: &Rig| listed(rig, Role::ROW).iter().map(|name| name.split(':').next().unwrap_or_default().to_owned()).collect::<Vec<_>>();
    assert_eq!(names(&rig), ["Zoom", "Pan", "Accept"]);

    sort_by(&mut rig, "Command");
    assert_eq!(names(&rig), ["Accept", "Pan", "Zoom"]);
    assert_eq!(cell(&rig, "Accept: ⌘Return", "Menu"), ["Text"], "its group");
    sort_by(&mut rig, "Shortcut");
    assert_eq!(names(&rig).last().map(String::as_str), Some("Zoom"), "a wheel is no shortcut");
    sort_by(&mut rig, "Menu");
    assert_eq!(names(&rig), ["Zoom", "Pan", "Accept"]);
}

/// A search and another Show entry keep the order.
#[trial]
fn a_search_and_another_area_keep_the_sort() {
    let mut rig = rig(|_| {});
    sort_by(&mut rig, "Command");
    sort_by(&mut rig, "Command");
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("save");
    rig.fixture.idle(2);
    assert_eq!(rows(&rig), ["Save As…", "Save"]);
    rig.press(Modifiers::COMMAND, Key::A);
    rig.press(Modifiers::NONE, Key::Backspace);
    rig.choose("Show:", "File Menu");
    assert_eq!(rows(&rig), ["Save As…", "Save", "Export…"]);
}

/// From the keyboard: Enter on a header sorts, and the header keeps the focus, the Menu header when it brings the menus
/// back too.
#[trial]
fn a_header_sorts_from_the_keyboard_and_keeps_the_focus() {
    let mut rig = rig(|_| {});
    let grouped = rows(&rig);
    sort_by(&mut rig, "Command");
    let focused = |rig: &Rig| {
        let tree = rig.fixture.tree();
        let key = craft_ui::testing::access::focused_key(tree);
        (tree.role_of(key), tree.name_of(key).map(str::to_owned))
    };
    let on = |name: &str| (Some(Role::COLUMN_HEADER), Some(name.to_owned()));
    for _ in 0..60 {
        if focused(&rig).0 == Some(Role::COLUMN_HEADER) {
            break;
        }
        rig.press(Modifiers::NONE, Key::Tab);
    }
    assert_eq!(focused(&rig), on("Command"), "Tab reaches the headers");
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!((sorted(&rig, "Command"), focused(&rig)), (Some(true), on("Command")));
    rig.press(Modifiers::NONE, Key::ArrowRight);
    assert_eq!(focused(&rig), on("Menu"));
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!((rows(&rig), focused(&rig)), (grouped, on("Menu")), "the menus' order is back under the same header");
}

const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// The selected command stays in view when a header moves its row far down the list, and when a new shortcut moves it
/// up again.
#[trial]
fn the_selected_command_stays_in_view_as_its_row_moves() {
    let command = |n: usize| {
        let command =
            CommandDef::new(format!("edit.{n}").as_str(), format!("Step {n}"), Scope::app()).with_path(vec!["Edit".to_owned(), format!("Step {n}")]);
        if n < LETTERS.len() { command.with_default(shortcut(&format!("Cmd+{}", &LETTERS[n..=n]))) } else { command }
    };
    // The catalog runs from the last name to the first.
    let catalog = (0..120).rev().map(command).collect();
    let options = Options::default().with(|options| options.sortable_columns = true);
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), options, None);
    let last = rig.named("Step 119", Role::ROW);
    rig.fixture.click(&last);
    rig.fixture.settle();

    // The selected row keeps its node when it is scrolled away, so the trial reads where the row is.
    let in_view = |rig: &Rig| {
        let tree = rig.fixture.tree();
        let named = |row: &Target| tree.name_of(row.node).is_some_and(|name| name.starts_with("Step 119"));
        let row = rig.fixture.by_role(Role::ROW).into_iter().find(named).expect("the selected row").rect;
        row.top() >= header(rig, "Command").rect.bottom() && row.bottom() <= rig.named("OK", Role::BUTTON).rect.top()
    };
    assert!(in_view(&rig));
    sort_by(&mut rig, "Command");
    assert_eq!(rows(&rig).last().map(String::as_str), Some("Step 119"));
    assert!(in_view(&rig), "its row went to the end of the list");

    sort_by(&mut rig, "Shortcut");
    rig.set_json_field("pressed", json!("A")).expect("a field for the selected command");
    rig.set_json_field("assign", json!(true)).expect("assigns");
    rig.pass();
    assert_eq!(rows(&rig).first().map(String::as_str), Some("Step 119"), "A stands before ⌘A");
    assert!(in_view(&rig), "its row went to the top of the list");
}

/// Automation orders the rows and reads the order back, where the headers can do it.
#[trial]
fn automation_sorts_the_rows_as_the_headers_do() {
    let order = |rig: &Rig| {
        let shared = rig.shared.borrow();
        shared.state.snapshot(&shared.km).expect("the dialog runs").sort
    };
    let mut with = rig(|_| {});
    let grouped = rows(&with);
    assert_eq!(order(&with), Some("menu"));
    with.set_json_field("sort", json!("shortcutDescending")).expect("a known order");
    with.pass();
    assert_eq!((sorted(&with, "Shortcut"), order(&with)), (Some(true), Some("shortcutDescending")));
    assert!(with.set_json_field("sort", json!("size")).is_err(), "no such order");
    assert_eq!(order(&with), Some("shortcutDescending"), "a refused order changes nothing");
    with.set_json_field("sort", json!("menu")).expect("the menus' order");
    with.pass();
    assert_eq!(rows(&with), grouped);

    let without = Rig::mac();
    let lists = rig(|options| options.layout = Layout::CommandLists);
    for mut rig in [without, lists] {
        assert!(rig.set_json_field("sort", json!("command")).is_err(), "nothing sorts there");
        assert_eq!(order(&rig), None);
    }
}

//! The focus ring of focusable parts: Tab to each part of a story and the paint step rings it, as it rings a button.
//! A collection rings its focused parts, and rings itself while no part is active, empty or not. A rename in place gives
//! the collection its focus back with the ring as the rename found it.

use craft_behavior::{EditEvent, PartKey};
use craft_ui::contract::{CollectionEvent, Props as _, cancel_rename, commit_rename, request_rename};
use craft_ui::testing::{Fixture, Registry, trial};
use egui::{Id, Key, Modifiers, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The story named `name`, settled.
fn story(name: &str) -> Fixture {
    let registry = Registry::of(&[crate::register, craft_ui::testing::register]);
    let _ = registry.install_story_sets();
    let entry = registry.stories().iter().find(|entry| entry.story.name == name).unwrap_or_else(|| panic!("a story named {name}"));
    let mut fixture = Fixture::story(&entry.story);
    fixture.settle();
    fixture
}

/// Presses Tab until the stop `part` (`None` for a component's own stop) holds the focus, and returns its rect.
fn tab_to(fixture: &mut Fixture, part: Option<&'static str>) -> Option<Rect> {
    let wanted = part.map(PartKey::new);
    for _ in 0..24 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let Some((owner, focused)) = fixture.focused_stop() else { continue };
        if focused.map(|focused| focused.key) != wanted {
            continue;
        }
        return match focused {
            Some(focused) => fixture.part_rect(owner, focused),
            None => fixture.node_of(owner).map(|target| target.rect),
        };
    }
    None
}

/// Whether the latest frame paints a focus ring (a rectangle stroke at least two points wide) around `target`.
fn ringed(fixture: &mut Fixture, target: Rect) -> bool {
    fixture.frame_shapes().iter().any(|shape| match shape {
        Shape::Rect(rect) if rect.stroke.width >= 2.0 => rect.rect.expand(1.0).contains_rect(target),
        _ => false,
    })
}

/// Each focusable part, and each control that is its own stop, is ringed when Tab reaches it.
#[trial]
fn focused_parts_show_the_focus_ring() {
    const STOPS: &[(&str, Option<&str>)] = &[
        ("notice", Some("action")),
        ("toast_stack", Some("dismiss")),
        ("bar_items", Some("item")),
        ("list_row", None),
        ("list_row_trailing_items", Some("trailing")),
        ("list_row_status_cell", Some("status-action")),
        ("list_row_thumbnails_only", Some("link")),
        ("chip_field", Some("chip")),
        ("alt_text_field", Some("decorative")),
        ("tile", None),
        ("tile_actions", Some("action")),
        ("tile_grid_insert_gaps", Some("insert_gap")),
        ("thumbnail_slider", Some("out")),
        ("tab_strip_ribbon_end_items", Some("end")),
        ("table_one", Some("header")),
        ("table_editable_grid", Some("header_remove")),
    ];
    let mut unringed = Vec::new();
    for &(name, part) in STOPS {
        let mut fixture = story(name);
        let rect = tab_to(&mut fixture, part).unwrap_or_else(|| panic!("Tab reaches {part:?} in {name}"));
        if !ringed(&mut fixture, rect) {
            unringed.push(format!("{name} {part:?}"));
        }
    }
    assert!(unringed.is_empty(), "these focused stops show no ring: {unringed:?}");
}

/// A focused collection with no active part is ringed around itself, an empty one included.
#[trial]
fn a_focused_collection_rings_itself() {
    const COLLECTIONS: &[&str] = &[
        "list_empty",
        "table_empty",
        "table_one",
        "tab_strip_empty",
        "tile_grid_insert_gaps",
        "tile_grid_empty",
        "swatch_table",
        "swatch_table_empty",
        "undo_list_empty",
        "event_list_empty",
        "findings_empty",
    ];
    let mut unringed = Vec::new();
    for &name in COLLECTIONS {
        let mut fixture = story(name);
        let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the collection in {name}"));
        if !ringed(&mut fixture, rect) {
            unringed.push(name);
        }
    }
    assert!(unringed.is_empty(), "these focused collections show no ring: {unringed:?}");
}

/// The keys of the app's commands ring no collection that a press focused: a command's chord, its single key with the
/// text it types, a Ctrl chord that runs nothing now, and Escape. The arrows, which move the collection's lead, and typing
/// ring it.
#[trial]
fn an_app_commands_keys_do_not_ring_a_collection_the_pointer_focused() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::{key_press, text};
    const TOOL: &str = "ringTrial.tool";
    for name in ["swatch_table", "tile_grid_insert_gaps"] {
        let mut fixture = story(name);
        // The catalog's own Undo is on Cmd+Z.
        let tool = CommandDef::new(TOOL, "Tool", Scope::app()).with_default(Binding::parse("V").expect("the trial's chord parses"));
        let catalog = AppCatalog::new(vec![tool], 1).expect("the trial's catalog is taken");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the collection in {name}"));
        fixture.click_at(rect.center()).settle();
        assert!(fixture.focused_stop().is_some(), "{name}: the press leaves the focus in the collection");
        assert!(!ringed(&mut fixture, rect), "{name}: the press hides the ring");

        // A platform sends a key's text after its press or before it.
        let (undo, tool) = (key_press(Key::Z, Modifiers::COMMAND), key_press(Key::V, Modifiers::NONE));
        for (key, mods, events) in [
            (Key::Z, Modifiers::COMMAND, vec![undo.clone()]),
            (Key::Z, Modifiers::COMMAND, vec![undo, egui::Event::Ime(egui::ImeEvent::Commit("{".into()))]),
            (Key::V, Modifiers::NONE, vec![tool.clone(), text("v")]),
            (Key::V, Modifiers::NONE, vec![text("v"), tool.clone()]),
            (Key::V, Modifiers::NONE, vec![tool, key_release(Key::X, Modifiers::NONE), text("v")]),
            (Key::V, Modifiers::NONE, vec![text("v")]),
            (Key::V, Modifiers::NONE, vec![text("v"), key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)]),
        ] {
            let escaped = events.iter().any(|event| matches!(event, egui::Event::Key { key: Key::Escape, pressed: true, .. }));
            take_output(fixture.ctx());
            fixture.frame(events);
            assert!(!take_output(fixture.ctx()).fired.is_empty(), "{name}: {key:?} runs its command");
            fixture.frame(vec![key_release(key, mods)]).settle();
            assert!(!ringed(&mut fixture, rect), "{name}: the command key {key:?} rings nothing");
            // L-245: an Escape the collection does not take lets the keyboard go; every other key leaves it there.
            assert!(escaped || fixture.focused_stop().is_some(), "{name}: {key:?} leaves the focus in the collection");
            if escaped {
                fixture.click_at(rect.center()).settle();
            }
        }
        for (key, mods) in [(Key::Quote, Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT), (Key::Escape, Modifiers::NONE)] {
            fixture.key(key, mods).settle();
            assert!(!ringed(&mut fixture, rect), "{name}: {key:?} rings nothing");
        }

        fixture.click_at(rect.center()).settle();
        assert!(fixture.focused_stop().is_some(), "{name}: the collection has the focus");
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert!(ringed(&mut fixture, rect), "{name}: the arrows ring the collection");

        // AltGr arrives as Ctrl+Alt with the character it types.
        let alt_gr = Modifiers::CTRL | Modifiers::ALT;
        let press = key_press(Key::Quote, alt_gr);
        for (order, events) in [("press first", vec![press.clone(), text("{")]), ("text first", vec![text("{"), press])] {
            fixture.click_at(rect.center()).settle();
            assert!(!ringed(&mut fixture, rect), "{name} ({order}): the pointer hides the ring");
            fixture.frame(events);
            fixture.frame(vec![key_release(Key::Quote, alt_gr)]).settle();
            assert!(ringed(&mut fixture, rect), "{name} ({order}): typing with AltGr rings the collection");
        }
    }
}

#[trial]
fn independent_text_after_a_command_rings_the_pointer_focused_collection() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::{key_press, text};

    for events in [
        vec![key_press(Key::V, Modifiers::NONE), key_release(Key::V, Modifiers::NONE), text("x")],
        vec![key_press(Key::V, Modifiers::NONE), text("v"), text("x")],
    ] {
        let mut fixture = story("swatch_table");
        let command = CommandDef::new("ringTrial.tool", "Tool", Scope::app()).with_default(Binding::parse("V").expect("the trial's chord parses"));
        let catalog = AppCatalog::new(vec![command], 1).expect("the trial's catalog is taken");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the collection"));
        fixture.click_at(rect.center()).settle();
        assert!(!ringed(&mut fixture, rect), "the pointer hides the ring");
        take_output(fixture.ctx());
        fixture.frame(events);
        assert!(!take_output(fixture.ctx()).fired.is_empty(), "the tool command runs");
        fixture.frame(vec![key_release(Key::V, Modifiers::NONE)]).settle();
        assert!(ringed(&mut fixture, rect), "independent text shows the ring");
    }
}

/// A letter a focused list reads as type-ahead rings the list, though the app binds the letter to a command.
#[trial]
fn type_ahead_rings_a_list_though_a_command_has_the_letter() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::{List, ListRow};
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};

    let mut fixture = Fixture::new(|ui| {
        let names = ["First file", "Second file"];
        let source = keyed(&names, |name: &&str| *name);
        List::new("Files").type_ahead(true).show_items(ui, &source, &mut |name, _| ListRow::new(*name));
    });
    let command = CommandDef::new("ringTrial.shade", "Shade", Scope::app()).with_default(Binding::parse("S").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![command], 1).expect("the trial's catalog is taken");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let list = fixture.by_label("Files").unwrap_or_else(|| panic!("the list"));
    let row = fixture.by_label("First file").unwrap_or_else(|| panic!("the first row"));
    fixture.click(&row).settle();
    assert!(!ringed(&mut fixture, list.rect), "the press rings nothing");
    fixture.type_key(Key::S, "s").settle();
    assert!(ringed(&mut fixture, list.rect), "the letter goes to the list");
    fixture.click(&row).settle();
    assert!(!ringed(&mut fixture, list.rect), "the pointer hides the ring again");
    fixture.frame(vec![craft_ui::testing::input::text("s")]).settle();
    assert!(ringed(&mut fixture, list.rect), "standalone text goes to the list");
}

#[trial]
fn independent_text_before_a_non_typing_key_shows_focus_in_its_own_pass() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::{List, ListRow};
    use craft_ui::testing::focus::focus_visible;
    use craft_ui::testing::input::{key_press, text};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    for key in [Key::Escape, Key::Tab] {
        let owner = Rc::new(Cell::new(None));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let recording = Rc::new(Cell::new(false));
        let (show_owner, show_seen, show_recording) = (owner.clone(), seen.clone(), recording.clone());
        let mut fixture = Fixture::new(move |ui| {
            let names = ["First file", "Second file"];
            let source = keyed(&names, |name: &&str| *name);
            List::new("Files").type_ahead(true).show_items(ui, &source, &mut |name, _| ListRow::new(*name));
            if show_recording.get() {
                show_seen.borrow_mut().push(focus_visible(ui.ctx(), show_owner.get().expect("the list's focused owner")));
            }
        });
        fixture.settle();
        let row = fixture.by_label("First file").unwrap_or_else(|| panic!("the first row"));
        fixture.click(&row).settle();
        let focused = fixture.focused_stop().expect("the list is focused").0;
        owner.set(Some(focused));
        assert!(!focus_visible(fixture.ctx(), focused), "the pointer hides the ring");
        recording.set(true);
        fixture.frame(vec![text("s"), key_press(key, Modifiers::NONE)]);
        assert_eq!(seen.borrow().first().copied(), Some(true), "text before {key:?} shows focus before a later key is replayed");
        fixture.settle();
    }
}

/// An app command's key rings the stop the command moves the focus to, though the pointer was used last before it.
#[trial]
fn a_command_key_that_moves_the_focus_rings_where_it_went() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui::runtime::focus::{FocusTarget, request};

    let mut fixture = Fixture::new(|ui| {
        Button::new("Here").id_salt("here").show(ui);
        Button::new("There").id_salt("there").show(ui);
    });
    fixture.settle();
    let mut stops = Vec::new();
    for _ in 0..2 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        stops.push(fixture.focused_stop().unwrap_or_else(|| panic!("Tab reaches a button")).0);
    }
    let there = fixture.by_label("There").unwrap_or_else(|| panic!("the second button"));
    let here = fixture.by_label("Here").unwrap_or_else(|| panic!("the first button"));
    request(fixture.ctx(), FocusTarget::Id(stops[0]));
    fixture.settle();
    fixture.click(&here).settle();
    fixture.key(Key::J, Modifiers::COMMAND).settle();
    assert!(!ringed(&mut fixture, here.rect) && !ringed(&mut fixture, there.rect), "the chord alone rings nothing");
    request(fixture.ctx(), FocusTarget::Id(stops[1]));
    fixture.settle();
    assert!(ringed(&mut fixture, there.rect), "the stop the command moved the focus to is ringed");
}

/// A focused collection whose arrows move its lead while it keeps the focus stays ringed around itself.
#[trial]
fn a_focused_collection_stays_ringed_with_a_lead() {
    let mut fixture = story("swatch_table");
    let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the swatch table"));
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let (_, part) = fixture.focused_stop().unwrap_or_else(|| panic!("the swatch table keeps the focus"));
    assert!(part.is_none(), "the arrows move the lead, not the focus stop");
    assert!(ringed(&mut fixture, rect), "the swatch table is ringed around itself with a lead");
}

/// The collections that rename in place.
#[derive(Clone, Copy, Debug)]
enum Renames {
    List,
    Table,
    Tiles,
}

/// The items a renaming collection shows.
const ITEMS: [&str; 3] = ["Item 1", "Item 2", "Item 3"];

/// The name the renaming collection shows itself under.
const HOLDER: &str = "Items";

fn holder_id() -> Id {
    Id::NULL.with("renaming items")
}

/// Each rename `events` committed, as the item's position and its new name.
fn commits<P>(events: &[CollectionEvent<usize, P>]) -> Vec<(usize, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some((after.key, after.name.clone())),
            _ => None,
        })
        .collect()
}

/// The renames a rig committed, each as the item's position and its new name.
type Committed = Rc<RefCell<Vec<(usize, String)>>>;

/// A collection of `ITEMS` whose items can be renamed, and the renames it committed.
fn renaming(which: Renames) -> (Fixture, Committed) {
    use craft_behavior::{ColumnKey, ColumnWidth, keyed};
    use craft_ui::contract::{ColumnSpec, ShowCollection as _};
    use craft_ui::list::{List, ListRow};
    use craft_ui::table::Table;
    use craft_ui::tile_grid::{Tile, TileGrid};
    const NAME: ColumnKey = ColumnKey::new("name");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| ITEMS[*key].into());
        let done = match which {
            Renames::List => {
                commits(&List::new(HOLDER).id(holder_id()).rename(true).show_items(ui, &source, &mut |key, _| ListRow::new(ITEMS[*key])).events)
            }
            Renames::Table => {
                let table = Table::new(HOLDER, vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))]).id(holder_id());
                let out =
                    table.rename(true).rename_column(NAME).show_items(ui, &source, &mut |key, icx| ListRow::new(ITEMS[*key]).cells(icx.cells()));
                commits(&out.events)
            }
            Renames::Tiles => {
                let tiles = TileGrid::new(HOLDER).id(holder_id()).rename(true);
                commits(&tiles.show_items(ui, &source, &mut |key, _| Tile::new(ITEMS[*key])).response.events)
            }
        };
        held.borrow_mut().extend(done);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    (fixture, seen)
}

/// Opens the rename of the item at `at` with the pointer: a double click on its name in the table, and in the others a
/// click on the item and the host's request, as a menu's Rename sends it.
#[track_caller]
fn rename_by_pointer(fixture: &mut Fixture, which: Renames, at: usize) {
    let item = fixture.by_label(ITEMS[at]).unwrap_or_else(|| panic!("{which:?}: item {at} shows"));
    fixture.click(&item);
    if matches!(which, Renames::Table) {
        fixture.click(&item);
    } else {
        request_rename(fixture.ctx(), holder_id(), &at);
    }
    fixture.settle();
    assert_renaming(fixture, which);
}

/// Opens the rename of the lead item with F2, after Tab moved the focus into the collection.
fn rename_by_keys(fixture: &mut Fixture, which: Renames) {
    tab_to(fixture, None).unwrap_or_else(|| panic!("{which:?}: Tab reaches the collection"));
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    assert_renaming(fixture, which);
}

/// The rename field, and not the collection, has the focus.
#[track_caller]
fn assert_renaming(fixture: &Fixture, which: Renames) {
    let owner = fixture.focused_stop().map(|(owner, _)| owner);
    assert!(owner.is_some_and(|owner| owner != holder_id()), "{which:?}: the rename field has the focus");
}

/// Whether the ring shows around the whole collection, which must have the focus back.
fn holder_ringed(fixture: &mut Fixture, what: &str) -> bool {
    assert_eq!(fixture.focused_stop().map(|(owner, _)| owner), Some(holder_id()), "{what}: the collection has the focus back");
    let rect = fixture.by_label(HOLDER).unwrap_or_else(|| panic!("{what}: the collection shows")).rect;
    ringed(fixture, rect)
}

/// A rename the pointer started leaves no ring around the collection, however its keys end it: Enter on a typed name or
/// on the name as it was, and Escape. The next arrow shows the ring.
#[trial]
fn a_rename_the_pointer_started_ends_without_a_ring() {
    for which in [Renames::List, Renames::Table, Renames::Tiles] {
        for (typed, end) in [(true, Key::Enter), (false, Key::Enter), (true, Key::Escape), (false, Key::Escape)] {
            let what = format!("{which:?}, typed {typed}, {end:?}");
            let (mut fixture, seen) = renaming(which);
            rename_by_pointer(&mut fixture, which, 1);
            if typed {
                fixture.type_text("Renamed").settle();
            }
            fixture.key(end, Modifiers::NONE).settle();
            let expected: &[(usize, String)] = if typed && end == Key::Enter { &[(1, "Renamed".into())] } else { &[] };
            assert_eq!(*seen.borrow(), expected, "{what}: the names committed");
            assert!(!holder_ringed(&mut fixture, &what), "{what}: the rename leaves no ring");
            fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            assert!(holder_ringed(&mut fixture, &what), "{what}: an arrow shows the ring");
        }
    }
}

/// A rename started from the keyboard, with the ring showing, gives the ring back with the focus.
#[trial]
fn a_rename_the_keyboard_started_keeps_the_ring() {
    for which in [Renames::List, Renames::Table, Renames::Tiles] {
        for end in [Key::Enter, Key::Escape] {
            let what = format!("{which:?}, {end:?}");
            let (mut fixture, _) = renaming(which);
            rename_by_keys(&mut fixture, which);
            fixture.type_text("Renamed").settle();
            fixture.key(end, Modifiers::NONE).settle();
            assert!(holder_ringed(&mut fixture, &what), "{what}: the ring shows again");
        }
    }
}

/// An app command's chord shows no ring by itself, but a rename it starts is the keyboard's: the ring shows where the
/// focus goes back to, as after any focus move a command's key makes.
#[trial]
fn a_rename_a_command_chord_started_ends_with_the_ring() {
    let which = Renames::List;
    let (mut fixture, _) = renaming(which);
    let item = fixture.by_label(ITEMS[0]).unwrap_or_else(|| panic!("the first item shows"));
    fixture.click(&item).settle();
    fixture.key(Key::J, Modifiers::COMMAND).settle();
    assert!(!holder_ringed(&mut fixture, "chord"), "the chord alone rings nothing");
    request_rename(fixture.ctx(), holder_id(), &0_usize);
    fixture.settle();
    assert_renaming(&fixture, which);
    fixture.type_text("Renamed").key(Key::Enter, Modifiers::NONE).settle();
    assert!(holder_ringed(&mut fixture, "rename"), "the rename the chord started ends with the ring");
}

/// Shift+Enter and Tab carry a rename on, in its own field and on the next item, and the ring at the end is the one the
/// first rename began with. The next rename, started on its own, does not follow it.
#[trial]
fn a_continued_rename_keeps_the_ring_it_began_with() {
    let last = ITEMS.len() - 1;
    let (mut fixture, seen) = renaming(Renames::List);
    rename_by_pointer(&mut fixture, Renames::List, last - 1);
    fixture.type_text("First").settle();
    fixture.key(Key::Enter, Modifiers::SHIFT).settle();
    assert_renaming(&fixture, Renames::List);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_renaming(&fixture, Renames::List);
    fixture.type_text("Second").settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*seen.borrow(), [(last - 1, "First".into()), (last, "Second".into())], "each step commits its name once");
    assert!(!holder_ringed(&mut fixture, "pointer"), "Tab past the last item leaves no ring after a rename the pointer started");

    fixture.key(Key::F2, Modifiers::NONE).settle();
    assert_renaming(&fixture, Renames::List);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(holder_ringed(&mut fixture, "F2 after it"), "a rename F2 then starts gives its own ring back");

    let (mut fixture, _) = renaming(Renames::List);
    rename_by_keys(&mut fixture, Renames::List);
    for _ in 0..ITEMS.len() {
        if fixture.focused_stop().is_some_and(|(owner, _)| owner != holder_id()) {
            fixture.type_text("Renamed").key(Key::Tab, Modifiers::NONE).settle();
        }
    }
    assert!(holder_ringed(&mut fixture, "keyboard"), "Tab past the last item gives the ring back after a rename the keyboard started");
}

/// A rename the pointer starts after one the keyboard started leaves no ring: the press between them hid it.
#[trial]
fn a_press_between_two_renames_hides_the_ring_of_the_second() {
    let (mut fixture, seen) = renaming(Renames::List);
    rename_by_keys(&mut fixture, Renames::List);
    fixture.type_text("Renamed").settle();
    rename_by_pointer(&mut fixture, Renames::List, 2);
    fixture.type_text("Other").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(seen.borrow().last(), Some(&(2, "Other".into())), "the second rename commits");
    assert!(!holder_ringed(&mut fixture, "second"), "the rename the pointer started leaves no ring");
}

/// A host's start that replaces an open rename continues it: the keys typed in the first field are no start from the
/// keyboard.
#[trial]
fn a_start_that_replaces_an_open_rename_keeps_its_ring() {
    for keyboard in [false, true] {
        let (mut fixture, seen) = renaming(Renames::List);
        if keyboard {
            rename_by_keys(&mut fixture, Renames::List);
        } else {
            rename_by_pointer(&mut fixture, Renames::List, 0);
        }
        fixture.type_text("Dropped").settle();
        request_rename(fixture.ctx(), holder_id(), &2_usize);
        fixture.settle();
        assert_renaming(&fixture, Renames::List);
        fixture.type_text("Kept").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(seen.borrow().last(), Some(&(2, "Kept".into())), "keyboard {keyboard}: the second rename commits");
        assert_eq!(holder_ringed(&mut fixture, "replaced"), keyboard, "keyboard {keyboard}: the ring of the first rename");
    }
}

/// A press in the field of a rename the keyboard started hides the ring, and the host's end leaves it hidden.
#[trial]
fn a_press_in_the_field_of_a_keyboard_rename_hides_its_ring() {
    let (mut fixture, _) = renaming(Renames::List);
    rename_by_keys(&mut fixture, Renames::List);
    let (owner, _) = fixture.focused_stop().expect("the field has the focus");
    let field = fixture.node_of(owner).expect("the field shows");
    fixture.click(&field).settle();
    assert_renaming(&fixture, Renames::List);
    commit_rename::<usize>(fixture.ctx(), holder_id());
    fixture.settle();
    assert!(!holder_ringed(&mut fixture, "pressed"), "the press hid the ring");
}

/// The host's own ends of a rename (`cancel_rename`, `commit_rename`) leave the ring as Escape and Enter do. A start the
/// host asks for with its commit opens the next field, which takes the typing, and ends without a ring too.
#[trial]
fn a_rename_the_host_ends_leaves_no_ring() {
    let which = Renames::List;
    let (mut fixture, seen) = renaming(which);
    rename_by_pointer(&mut fixture, which, 0);
    fixture.type_text("Dropped").settle();
    cancel_rename::<usize>(fixture.ctx(), holder_id());
    fixture.settle();
    assert!(seen.borrow().is_empty(), "a cancel commits no name");
    assert!(!holder_ringed(&mut fixture, "cancel"), "a host's cancel leaves no ring");

    rename_by_pointer(&mut fixture, which, 0);
    fixture.type_text("One").settle();
    commit_rename::<usize>(fixture.ctx(), holder_id());
    request_rename(fixture.ctx(), holder_id(), &1_usize);
    fixture.settle();
    assert_renaming(&fixture, which);
    fixture.type_text("Two").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*seen.borrow(), [(0, "One".into()), (1, "Two".into())], "the second field takes the typing");
    assert!(!holder_ringed(&mut fixture, "commit and start"), "the second rename leaves no ring");

    rename_by_pointer(&mut fixture, which, 0);
    fixture.type_text("Three").settle();
    commit_rename::<usize>(fixture.ctx(), holder_id());
    request_rename(fixture.ctx(), holder_id(), &ITEMS.len());
    fixture.settle();
    assert_eq!(seen.borrow().last(), Some(&(0, "Three".into())), "the commit stands though the start names no item");
    assert!(!holder_ringed(&mut fixture, "commit and a start without an item"), "the commit leaves no ring");
}

/// An item whose rename the host ended with a typed name still in the field can be renamed again: its field stays open
/// and takes the typing, though it still held the edit the host cut short.
#[trial]
fn an_item_can_be_renamed_again_after_the_host_ended_its_rename() {
    let ends: [fn(&egui::Context, Id); 2] = [cancel_rename::<usize>, commit_rename::<usize>];
    for (end, before) in ends.into_iter().zip([0, 1]) {
        let (mut fixture, seen) = renaming(Renames::List);
        rename_by_pointer(&mut fixture, Renames::List, 0);
        fixture.type_text("One").settle();
        end(fixture.ctx(), holder_id());
        fixture.settle();
        assert_eq!(seen.borrow().len(), before, "the names committed by the host's end");
        rename_by_pointer(&mut fixture, Renames::List, 0);
        fixture.type_text("Two").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(seen.borrow().last(), Some(&(0, "Two".into())), "the second rename commits its name");
    }
}

/// A host that commits a rename and starts one of the same item in one pass gets a new field over the name the app then
/// gives, selected whole: typing replaces it, and Enter with nothing typed commits nothing.
#[trial]
fn a_commit_and_a_start_of_the_same_item_open_a_new_field_over_the_committed_name() {
    use craft_behavior::{Mixed, keyed};
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::{List, ListRow};
    for typed in ["", "Two"] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let held = seen.clone();
        let mut name = String::from(ITEMS[0]);
        let mut fixture = Fixture::new(move |ui| {
            let shown = name.clone();
            let source = keyed(&[0_usize], |key: &usize| *key).with_text(|_| shown.clone().into());
            let out = List::new(HOLDER).id(holder_id()).rename(true).show_items(ui, &source, &mut |_, _| ListRow::new(shown.clone()));
            for event in out.events {
                match event {
                    CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(before), .. }) => {
                        held.borrow_mut().push(format!("begin {}", before.name));
                    }
                    CollectionEvent::Rename(EditEvent::Commit { before: Mixed::Same(before), after, .. }) => {
                        held.borrow_mut().push(format!("commit {} to {}", before.name, after.name));
                        name = after.name;
                    }
                    _ => {}
                }
            }
        });
        fixture.settle();
        rename_by_pointer(&mut fixture, Renames::List, 0);
        fixture.type_text("One").settle();
        commit_rename::<usize>(fixture.ctx(), holder_id());
        request_rename(fixture.ctx(), holder_id(), &0_usize);
        fixture.settle();
        assert_renaming(&fixture, Renames::List);
        fixture.type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        let mut expected = vec!["begin Item 1", "commit Item 1 to One", "begin One"];
        if !typed.is_empty() {
            expected.push("commit One to Two");
        }
        assert_eq!(*seen.borrow(), expected, "typed {typed:?} after the commit");
        assert!(!holder_ringed(&mut fixture, typed), "typed {typed:?}: the rename leaves no ring");
    }
}

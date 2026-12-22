//! The focus ring of focusable parts: Tab to each part of a story and the paint step rings it, as it rings a button.
//! A collection rings its focused parts, and rings itself while no part is active, empty or not.

use craft_behavior::PartKey;
use craft_ui::testing::{Fixture, Registry, trial};
use egui::{Key, Modifiers, Rect, Shape};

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

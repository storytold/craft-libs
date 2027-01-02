//! `HostedPresetManager` with its own row menu: a secondary click selects only the row it lands on and opens the
//! host's rows for it, and a chosen row reaches the host as a menu command on that preset.

use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, StackDialog as _};
use craft_ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetRow};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

type Manager = HostedPresetManager<u32>;

/// A host showing a manager over three presets whose row menu is New… (greyed), Rename…, Delete.
fn opened() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Brushes"), Entry::new(1, "Patterns")], 0);
    manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
    manager.row_items(vec![
        Entry::new(String::from("new"), "New Mark…").enabled(false),
        Entry::new(String::from("rename"), "Rename Mark…"),
        Entry::new(String::from("delete"), "Delete Mark"),
    ]);
    host.borrow_mut().open(manager);
    fixture.idle(6);
    (host, fixture)
}

/// A secondary press and release on the row labelled `label`.
fn secondary_click(fixture: &mut Fixture, label: &str) {
    let at = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).center();
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(at)]);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false)]);
    fixture.idle(2);
}

fn selected(host: &Rc<RefCell<DialogHost>>) -> Option<serde_json::Value> {
    host.borrow_mut().get_mut::<Manager>().and_then(|manager| manager.json_fields()).and_then(|fields| fields.get("selected").cloned())
}

/// A secondary click selects only the row it lands on, also over an earlier selection, and opens the host's rows,
/// with a greyed row shown greyed.
#[trial]
fn a_secondary_click_selects_only_its_row_and_opens_the_host_rows() {
    let (host, mut fixture) = opened();
    let first = fixture.by_label("Soft Round").expect("the first preset");
    fixture.click(&first).idle(4);
    assert_eq!(selected(&host), Some(serde_json::json!([0])), "a click selects its row");

    secondary_click(&mut fixture, "Chalk");
    assert_eq!(selected(&host), Some(serde_json::json!([1])), "a secondary click selects only the row it lands on");
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 3, "the menu holds the host's three rows and no standard row");
    assert!(fixture.by_label("Rename Mark…").is_some(), "the host's rows show");
    let new = fixture.by_label("New Mark…").expect("the greyed row shows");
    assert!(fixture.tree().is_disabled_key(new.node), "a greyed host row is disabled");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
}

/// A chosen row reaches the host as a menu command on the preset the menu was opened on.
#[trial]
fn a_chosen_row_reaches_the_host_as_a_command_on_its_preset() {
    let (host, mut fixture) = opened();
    secondary_click(&mut fixture, "Hard Edge");
    let rename = fixture.by_label("Rename Mark…").expect("the host's row");
    fixture.click(&rename).idle(4);
    let events = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.take().events).unwrap_or_default();
    assert!(
        events.iter().any(|event| matches!(event, PresetEvent::Menu { target: 2, command, .. } if command == "rename")),
        "the command names the preset it was chosen for: {events:?}"
    );
}

/// A command chosen for a preset is dropped when the preset becomes a group before the app takes it. A command chosen for
/// a row that was a group already stays.
#[trial]
fn a_command_on_a_preset_that_became_a_group_is_dropped() {
    let (host, mut fixture) = opened();
    let rows = |chalk: PresetRow<usize>| vec![PresetRow::item(0, "Soft Round", 0), chalk, PresetRow::group(2, "Hard Edge", 0)];
    let set = |rows| host.borrow_mut().get_mut::<Manager>().expect("the manager is open").rows(rows);
    set(rows(PresetRow::item(1, "Chalk", 0)));
    fixture.idle(2);
    for label in ["Soft Round", "Chalk", "Hard Edge"] {
        secondary_click(&mut fixture, label);
        let delete = fixture.by_label("Delete Mark").expect("the host's row");
        fixture.click(&delete).idle(4);
    }

    set(rows(PresetRow::group(1, "Chalk", 0)));
    let events = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.take().events).unwrap_or_default();
    let targets: Vec<usize> =
        events.iter().filter_map(|event| if let PresetEvent::Menu { target, .. } = event { Some(*target) } else { None }).collect();
    assert_eq!(targets, [0, 2], "only the command on Chalk is gone: {events:?}");
}

/// A selection made while the manager had its own rows does not come back when the host removes the rows and sets
/// them again.
#[trial]
fn removing_the_rows_drops_the_selection() {
    let (host, mut fixture) = opened();
    let second = fixture.by_label("Chalk").expect("the second preset");
    fixture.click(&second).idle(4);
    assert_eq!(selected(&host), Some(serde_json::json!([1])), "a click selects its row");

    let rows = vec![Entry::new(String::from("rename"), "Rename Mark…")];
    if let Some(manager) = host.borrow_mut().get_mut::<Manager>() {
        manager.row_items(Vec::new());
        manager.row_items(rows);
    }
    fixture.idle(2);
    assert_eq!(selected(&host), Some(serde_json::json!([])), "the rows set again start with no selection");
}

/// A batch of fields that is refused changes nothing: the selection, the kind and a kind pick the host has not taken
/// yet stay, also when an earlier field of the batch was accepted.
#[trial]
fn a_refused_batch_of_fields_keeps_the_selection() {
    let (host, mut fixture) = opened();
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.id()).expect("the manager is open");
    let earlier = [("kind".to_owned(), serde_json::json!(1))];
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &earlier).is_ok(), "a kind the manager shows is accepted");
    // The list selects again once the host has sent the new kind's names.
    if let Some(manager) = host.borrow_mut().get_mut::<Manager>() {
        manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
    }
    fixture.idle(4);
    let second = fixture.by_label("Chalk").expect("the second preset");
    fixture.click(&second).idle(4);
    let before = host.borrow_mut().get_mut::<Manager>().and_then(|manager| manager.json_fields());
    assert_eq!(selected(&host), Some(serde_json::json!([1])), "a click selects its row");

    let batch = [("kind".to_owned(), serde_json::json!(0)), ("unknown".to_owned(), serde_json::json!(true))];
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &batch).is_err(), "an unknown field refuses the batch");
    let after = host.borrow_mut().get_mut::<Manager>().and_then(|manager| manager.json_fields());
    assert_eq!(after, before, "a refused batch leaves every field as it was");
    let kind = host.borrow_mut().get_mut::<Manager>().and_then(|manager| manager.take().kind);
    assert_eq!(kind, Some(1), "and the kind pick queued before the batch is still reported");
}

/// A row menu closes when new names put another preset at the index it was opened on: its commands would name that
/// preset. The host's rows and the standard menu, with and without a preset selected before. Names that leave the
/// preset where it was keep the menu open.
#[trial]
fn new_names_under_an_open_row_menu_close_it() {
    let names = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    for standard in [false, true] {
        for select_first in [false, true] {
            let case = format!("standard {standard}, selected before {select_first}");
            let (host, mut fixture) = opened();
            let manager = |act: &mut dyn FnMut(&mut Manager)| act(host.borrow_mut().get_mut::<Manager>().expect("the manager is open"));
            if standard {
                manager(&mut |manager| manager.row_items(Vec::new()));
                fixture.idle(2);
            }
            if select_first {
                let first = fixture.by_label("Soft Round").expect("the first preset");
                fixture.click(&first).idle(4);
            }
            secondary_click(&mut fixture, "Chalk");
            let shown = fixture.by_role(Role::MENU_ITEM).len();
            assert!(shown > 0, "{case}: the row menu opens");

            manager(&mut |manager| manager.names(names(&["Soft Round", "Chalk", "Hard Edge", "Spatter"])));
            fixture.idle(4);
            assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), shown, "{case}: the menu stays open on the same preset");

            manager(&mut |manager| manager.names(names(&["Soft Round", "Hard Edge", "Spatter"])));
            fixture.idle(4);
            assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 0, "{case}: the menu closes, since its index names another preset");

            manager(&mut |manager| drop(manager.take()));
            secondary_click(&mut fixture, "Hard Edge");
            let delete = fixture.by_role(Role::MENU_ITEM).pop().expect("the menu opens again, with Delete last");
            fixture.click(&delete).idle(4);
            let mut events = Vec::new();
            manager(&mut |manager| events = manager.take().events);
            let named = |event: &PresetEvent<usize>| match event {
                PresetEvent::Delete(key) | PresetEvent::Menu { target: key, .. } => Some(*key),
                _ => None,
            };
            assert_eq!(events.iter().filter_map(named).collect::<Vec<_>>(), [1], "{case}: a menu opened again names the new preset");
        }
    }
}

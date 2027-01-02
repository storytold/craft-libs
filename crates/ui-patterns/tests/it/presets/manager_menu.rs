//! `HostedPresetManager` with its own row menu: a secondary click selects only the row it lands on and opens the
//! host's rows for it, and a chosen row reaches the host as a menu command on that preset.

use super::{press, with};
use craft_ui::contract::{Entry, Role};
use craft_ui::dialog::{DialogHost, StackDialog as _};
use craft_ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetFooterEvent, PresetRow};
use craft_ui::runtime::env::Label;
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

/// The manager of `opened` with a Load… button and a Save Set… button that acts on the selection, after the user chose
/// Delete Mark on Hard Edge and pressed the footer's Delete and New, Load… and Save Set…. The host has taken none of it.
fn opened_with_reports() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let (host, mut fixture) = opened();
    with(&host, |manager| {
        manager.actions(vec![(Label::from("Load…"), None), (Label::from("Save Set…"), None)]);
        manager.selection_actions(vec![1]);
    });
    fixture.idle(4);
    secondary_click(&mut fixture, "Hard Edge");
    for label in ["Delete Mark", "Delete", "New", "Load…", "Save Set…"] {
        press(&mut fixture, label);
    }
    (host, fixture)
}

/// The names `opened` sets.
fn names() -> Vec<String> {
    ["Soft Round", "Chalk", "Hard Edge"].map(String::from).to_vec()
}

/// Events and presses about the rows are dropped when the rows change before the host takes them, by other names or by
/// another kind, so no index is read against other presets. What is about no row stays.
#[trial]
fn other_rows_drop_the_reports_about_the_rows_before() {
    type Change = fn(&mut Manager, &egui::Context);
    let changes: [(&str, Change); 6] = [
        ("the same names with the selected preset as a group", |manager, _| {
            manager.rows(vec![PresetRow::item(0, "Soft Round", 0), PresetRow::item(1, "Chalk", 0), PresetRow::group(2, "Hard Edge", 0)]);
        }),
        ("the names in another order", |manager, _| manager.names(names().into_iter().rev().collect())),
        ("fewer names", |manager, _| manager.names(names().into_iter().skip(1).collect())),
        ("no names", |manager, _| manager.names(Vec::new())),
        ("rows with other names", |manager, _| {
            manager.rows(vec![PresetRow::item(0, "Chalk", 0), PresetRow::item(1, "Hard Edge", 0), PresetRow::item(2, "Soft Round", 0)]);
        }),
        ("another kind", |manager, ctx| manager.set_json_field(ctx, "kind", serde_json::json!(1)).expect("a kind the manager shows")),
    ];
    for (change, apply) in changes {
        let (host, fixture) = opened_with_reports();
        let taken = with(&host, |manager| {
            apply(manager, fixture.ctx());
            manager.take()
        });
        assert_eq!(taken.events, [PresetEvent::Footer(PresetFooterEvent::New)], "{change}: only the event about no row stays");
        assert_eq!(taken.actions, [0], "{change}: Load… stays, and the press of Save Set… for the old selection is gone");
    }
}

/// The reports stay while the rows do: under the same names, with the kind already shown, and after a batch of fields
/// that is refused once it changed the kind.
#[trial]
fn the_same_rows_keep_the_reports_about_them() {
    type Change = fn(&mut Manager, &egui::Context);
    let changes: [(&str, Change); 3] = [
        ("the same names", |manager, _| manager.names(names())),
        ("the kind already shown", |manager, ctx| manager.set_json_field(ctx, "kind", serde_json::json!(0)).expect("the kind shown")),
        ("a refused batch", |manager, ctx| {
            let batch = [("kind".to_owned(), serde_json::json!(1)), ("unknown".to_owned(), serde_json::json!(true))];
            manager.set_json_fields(ctx, &batch).expect_err("an unknown field refuses the batch");
        }),
    ];
    for (change, apply) in changes {
        let (host, fixture) = opened_with_reports();
        let taken = with(&host, |manager| {
            apply(manager, fixture.ctx());
            manager.take()
        });
        // The clicks on the row can report picks too.
        let commands: Vec<_> = taken.events.iter().filter(|event| matches!(event, PresetEvent::Menu { .. } | PresetEvent::Footer(_))).collect();
        assert!(
            matches!(
                commands.as_slice(),
                [
                    PresetEvent::Menu { target: 2, command, .. },
                    PresetEvent::Footer(PresetFooterEvent::Delete),
                    PresetEvent::Footer(PresetFooterEvent::New)
                ] if command == "delete"
            ),
            "{change}: every command stays, in order: {commands:?}"
        );
        assert_eq!(taken.actions, [0, 1], "{change}: both presses stay");
    }
}

/// After the user picks another kind, the list shows the rows of the kind before until the host sets the new names. An
/// event about one of those rows is not reported with the new kind, and a press about no row is.
#[trial]
fn a_row_of_the_kind_shown_before_reports_nothing() {
    let (host, mut fixture) = opened_with_reports();
    for label in ["Preset Type", "Patterns", "Chalk", "New", "Load…"] {
        press(&mut fixture, label);
    }
    let taken = with(&host, Manager::take);
    assert_eq!(taken.kind, Some(1), "the kind pick is reported");
    let new = PresetEvent::Footer(PresetFooterEvent::New);
    assert_eq!(taken.events, [new.clone(), new], "both presses of New stay, and no event names a row of the kind before");
    assert_eq!(taken.actions, [0, 0], "both presses of Load… stay; Save Set… was pressed for a preset of the kind before");

    with(&host, |manager| manager.names(names()));
    fixture.idle(4);
    press(&mut fixture, "Chalk");
    let events = with(&host, Manager::take).events;
    assert!(events.iter().any(|event| matches!(event, PresetEvent::Select { key: 1, .. })), "the new kind's row reports its pick: {events:?}");
}

/// While the list shows the rows of the kind before, every command of their row menu is greyed, in the app's own menu and
/// in the standard one. The commands take a pick again once the new names are set.
#[trial]
fn the_row_menu_is_greyed_until_the_new_kind_has_its_names() {
    for own_menu in [true, false] {
        let (host, mut fixture) = opened();
        if !own_menu {
            with(&host, |manager| manager.row_items(Vec::new()));
            fixture.idle(4);
        }
        press(&mut fixture, "Preset Type");
        press(&mut fixture, "Patterns");
        let enabled = |fixture: &mut Fixture| {
            secondary_click(fixture, "Chalk");
            let commands = fixture.by_role(Role::MENU_ITEM);
            assert!(!commands.is_empty(), "the row menu opens (the app's own: {own_menu})");
            let enabled = commands.iter().filter(|command| !fixture.tree().is_disabled_key(command.node)).count();
            fixture.key(Key::Escape, Modifiers::NONE).idle(4);
            enabled
        };
        assert_eq!(enabled(&mut fixture), 0, "no command acts on a row of the kind before (the app's own: {own_menu})");

        with(&host, |manager| manager.names(names()));
        fixture.idle(4);
        assert_eq!(enabled(&mut fixture), 2, "Rename and Delete act on the new kind's row (the app's own: {own_menu})");
    }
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

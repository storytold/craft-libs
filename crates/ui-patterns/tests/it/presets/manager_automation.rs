//! `HostedPresetManager`'s automation `selected` field: what it refuses, and a batch that sets it before another kind.

use craft_ui::contract::Entry;
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::presets::{HostedPresetManager, PresetRow};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

type Manager = HostedPresetManager<u32>;

/// A host showing a manager with its edit buttons over the given setup of its presets.
fn opened(setup: impl FnOnce(&mut Manager)) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Brushes"), Entry::new(1, "Patterns")], 0);
    manager.edit_buttons(true);
    setup(&mut manager);
    host.borrow_mut().open(manager);
    fixture.idle(6);
    (host, fixture)
}

fn three_names(manager: &mut Manager) {
    manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> serde_json::Value {
    host.borrow().get::<Manager>().and_then(StackDialog::json_fields).unwrap_or_default()
}

fn set_field(host: &Rc<RefCell<DialogHost>>, fixture: &Fixture, field: &str, value: serde_json::Value) -> Option<Result<(), String>> {
    host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(fixture.ctx(), field, value))
}

/// A `selected` before another kind is refused as the other order is, and the manager is left as it was.
#[trial]
fn a_selection_before_another_kind_refuses_the_batch() {
    let (host, fixture) = opened(three_names);
    assert_eq!(set_field(&host, &fixture, "selected", serde_json::json!([1])), Some(Ok(())));

    let batch = [("selected".to_owned(), serde_json::json!([0])), ("kind".to_owned(), serde_json::json!(1))];
    let refused = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_fields(fixture.ctx(), &batch));
    assert!(matches!(refused, Some(Err(_))), "a selection followed by another kind refuses the batch: {refused:?}");
    assert_eq!(fields(&host)["selected"], serde_json::json!([1]), "the selection is as it was before the batch");
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    assert_eq!(taken.kind, None, "a refused batch reports no kind pick");
    assert_eq!(set_field(&host, &fixture, "selected", serde_json::json!([0])), Some(Ok(())), "no names are awaited after the refusal");
}

/// Automation's `selected` takes what the list lets a user select: one preset, never a group row.
#[trial]
fn automation_cannot_select_several_rows_or_a_group() {
    let (host, fixture) = opened(three_names);
    let set = set_field(&host, &fixture, "selected", serde_json::json!([0, 2]));
    assert!(matches!(set, Some(Err(_))), "the list selects one row at a time: {set:?}");
    assert_eq!(fields(&host)["selected"], serde_json::json!([]), "a refused selection changes nothing");

    let (host, fixture) = opened(|manager| manager.rows(vec![PresetRow::group(0, "Round", 0), PresetRow::item(1, "Soft Round", 1)]));
    let set = set_field(&host, &fixture, "selected", serde_json::json!([0]));
    assert!(matches!(set, Some(Err(_))), "a group row can't be selected: {set:?}");
    assert_eq!(set_field(&host, &fixture, "selected", serde_json::json!([1])), Some(Ok(())), "a preset row can");
}

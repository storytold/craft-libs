//! `HostedPresetManager` with its edit buttons: Save Set…, Rename… and Delete stay greyed until a preset is selected,
//! a press of Rename… or Delete reports the selected preset, and nothing is selected after it.

use craft_ui::contract::{Entry, Role, SelectMode};
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::presets::{HostedPresetManager, PresetManagerEdit, PresetRow};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

type Manager = HostedPresetManager<u32>;

/// A host showing a manager with its edit buttons, Load… and Save Set…, over three presets.
fn opened() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Brushes"), Entry::new(1, "Patterns")], 0);
    manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
    manager.actions(vec![(Label::from("Load…"), None)]);
    manager.item_actions(vec![(Label::from("Save Set…"), None)]);
    manager.edit_buttons(true);
    host.borrow_mut().open(manager);
    fixture.idle(6);
    (host, fixture)
}

fn enabled(fixture: &Fixture, label: &str) -> bool {
    let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
    !fixture.tree().is_disabled_key(button.node)
}

fn press(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}

fn edits(host: &Rc<RefCell<DialogHost>>) -> Vec<PresetManagerEdit<usize>> {
    host.borrow_mut().get_mut::<Manager>().map(|manager| manager.take().edits).unwrap_or_default()
}

/// The buttons that act on the selection are greyed while nothing is selected and take a press once a preset is; the
/// host's other button takes one either way.
#[trial]
fn the_selection_buttons_are_greyed_until_a_preset_is_selected() {
    let (_host, mut fixture) = opened();
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(!enabled(&fixture, label), "{label} is greyed while nothing is selected");
    }
    assert!(enabled(&fixture, "Load…"), "Load… needs no selection");

    press(&mut fixture, "Chalk");
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(enabled(&fixture, label), "{label} takes a press once a preset is selected");
    }
}

/// Rename… and Delete report the selected preset to the host, keep the manager open, and leave nothing selected.
#[trial]
fn rename_and_delete_report_the_selected_preset_and_clear_the_selection() {
    let (host, mut fixture) = opened();
    press(&mut fixture, "Chalk");
    press(&mut fixture, "Rename…");
    assert_eq!(edits(&host), vec![PresetManagerEdit::Rename(vec![1])], "Rename… names the selected preset");
    assert!(host.borrow().is_open::<Manager>(), "Rename… keeps the manager open");
    assert!(!enabled(&fixture, "Rename…"), "nothing is selected after Rename…");

    press(&mut fixture, "Hard Edge");
    press(&mut fixture, "Delete");
    assert_eq!(edits(&host), vec![PresetManagerEdit::Delete(vec![2])], "Delete names the selected preset");
    assert!(host.borrow().is_open::<Manager>(), "Delete keeps the manager open");
    assert!(!enabled(&fixture, "Delete"), "nothing is selected after Delete");
}

/// A host showing a manager with Save Set… alone, without the edit buttons, over three presets.
fn opened_with_item_action() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Brushes")], 0);
    manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
    manager.item_actions(vec![(Label::from("Save Set…"), None)]);
    host.borrow_mut().open(manager);
    fixture.idle(6);
    (host, fixture)
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> serde_json::Value {
    host.borrow().get::<Manager>().and_then(StackDialog::json_fields).unwrap_or_default()
}

/// An item action needs no edit buttons: it takes a press once a preset is selected, and the press names that preset.
#[trial]
fn an_item_action_reports_the_selected_preset_without_the_edit_buttons() {
    let (host, mut fixture) = opened_with_item_action();
    assert!(!enabled(&fixture, "Save Set…"), "Save Set… is greyed while nothing is selected");
    press(&mut fixture, "Chalk");
    press(&mut fixture, "Save Set…");
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    let pressed: Vec<(usize, Vec<usize>)> = taken.item_presses.into_iter().map(|press| (press.action, press.keys)).collect();
    assert_eq!(pressed, vec![(0, vec![1])], "Save Set… names the selected preset");
    assert!(taken.actions.is_empty(), "an item action is not one of the host's plain actions");
    assert!(enabled(&fixture, "Save Set…"), "the preset stays selected after Save Set…");
}

/// A press the app has not taken yet names presets of the kind shown at the press: a kind change drops it, so its
/// indices are never read against the next kind's presets.
#[trial]
fn a_kind_change_drops_the_presses_about_the_kind_before() {
    let (host, mut fixture) = opened();
    press(&mut fixture, "Chalk");
    press(&mut fixture, "Delete");
    let set = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(fixture.ctx(), "kind", serde_json::json!(1)));
    assert_eq!(set, Some(Ok(())), "automation picks the other kind");
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    assert_eq!(taken.kind, Some(1), "the kind pick is reported");
    assert!(taken.edits.is_empty(), "the Delete of the kind before is dropped: {:?}", taken.edits);
}

/// A press the app has not taken yet no longer names a preset that the app's rows turn into a group of the same name,
/// and a press about that preset alone is dropped.
#[trial]
fn a_preset_replaced_by_a_group_leaves_the_presses_not_yet_taken() {
    let (host, mut fixture) = opened();
    if let Some(manager) = host.borrow_mut().get_mut::<Manager>() {
        manager.select(SelectMode::Multi);
    }
    fixture.idle(2);
    for button in ["Save Set…", "Delete"] {
        press(&mut fixture, "Chalk");
        fixture.hold(Modifiers::COMMAND);
        press(&mut fixture, "Hard Edge");
        fixture.hold(Modifiers::NONE);
        assert_eq!(fields(&host)["selected"], serde_json::json!([1, 2]), "both presets are selected before {button}");
        press(&mut fixture, button);
    }
    press(&mut fixture, "Chalk");
    press(&mut fixture, "Save Set…");
    press(&mut fixture, "Rename…");
    press(&mut fixture, "Chalk");
    assert!(enabled(&fixture, "Delete"), "Delete takes a press for the selected preset");

    let rows = vec![PresetRow::item(0, "Soft Round", 0), PresetRow::group(1, "Chalk", 0), PresetRow::item(2, "Hard Edge", 0)];
    if let Some(manager) = host.borrow_mut().get_mut::<Manager>() {
        manager.rows(rows);
    }
    fixture.idle(4);
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(!enabled(&fixture, label), "{label} is greyed: the group is not selected");
    }
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    let item_presses: Vec<(usize, Vec<usize>)> = taken.item_presses.into_iter().map(|press| (press.action, press.keys)).collect();
    assert_eq!(item_presses, vec![(0, vec![2])], "Save Set… names the preset that is left, and the press for Chalk alone is gone");
    assert_eq!(taken.edits, vec![PresetManagerEdit::Delete(vec![2])], "Delete names the preset that is left, and Rename… is gone");
}

#[trial]
fn picking_the_displayed_kind_keeps_the_selection_and_queued_press() {
    let (host, mut fixture) = opened();
    press(&mut fixture, "Chalk");
    press(&mut fixture, "Save Set…");
    press(&mut fixture, "Preset Type");
    press(&mut fixture, "Brushes");
    assert_eq!(fields(&host)["selected"], serde_json::json!([1]));
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    assert_eq!(taken.kind, Some(0));
    assert_eq!(taken.item_presses.len(), 1);
    assert_eq!(taken.item_presses[0].keys, vec![1]);
    let select =
        |ctx: &egui::Context| host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(ctx, "selected", serde_json::json!([0])));
    assert_eq!(select(fixture.ctx()), Some(Ok(())));

    press(&mut fixture, "Preset Type");
    press(&mut fixture, "Patterns");
    assert!(matches!(select(fixture.ctx()), Some(Err(_))));
}

/// From a kind pick until the app lists the picked kind's presets, the rows shown are those of the kind before: they
/// take no selection and no press, so a kind pick is never taken together with a press about the other kind's rows.
#[trial]
fn nothing_is_selected_or_pressed_until_the_picked_kinds_names_arrive() {
    let (host, mut fixture) = opened();
    let set = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(fixture.ctx(), "kind", serde_json::json!(1)));
    assert_eq!(set, Some(Ok(())), "automation picks the other kind");
    let set = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(fixture.ctx(), "selected", serde_json::json!([1])));
    assert!(matches!(set, Some(Err(_))), "automation can't select a row of the kind before: {set:?}");
    fixture.idle(4);
    press(&mut fixture, "Chalk");
    for label in ["Save Set…", "Rename…", "Delete"] {
        assert!(!enabled(&fixture, label), "{label} stays greyed over the rows of the kind before");
    }
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    assert_eq!(taken.kind, Some(1), "the kind pick is reported");
    assert!(taken.edits.is_empty() && taken.item_presses.is_empty(), "no press comes with the kind pick");

    // The same names again still answer the pick.
    if let Some(manager) = host.borrow_mut().get_mut::<Manager>() {
        manager.names(vec!["Soft Round".to_owned(), "Chalk".to_owned(), "Hard Edge".to_owned()]);
    }
    fixture.idle(4);
    press(&mut fixture, "Hard Edge");
    press(&mut fixture, "Delete");
    assert_eq!(edits(&host), vec![PresetManagerEdit::Delete(vec![2])], "Delete names a preset of the picked kind");

    // The kind shown again changes no rows, so a selection in the same batch is taken.
    let batch = [("kind".to_owned(), serde_json::json!(1)), ("selected".to_owned(), serde_json::json!([0]))];
    let same = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_fields(fixture.ctx(), &batch));
    assert_eq!(same, Some(Ok(())), "the kind shown waits for no names");
    assert_eq!(fields(&host)["selected"], serde_json::json!([0]), "the selection of that batch is kept");
}

/// Automation's `selected` holds each row once, and a refused batch leaves the manager as it was: the selection kept
/// and no kind pick reported.
#[trial]
fn automation_selects_each_row_once_and_a_refused_batch_changes_nothing() {
    let (host, mut fixture) = opened();
    let set = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_field(fixture.ctx(), "selected", serde_json::json!([2, 2])));
    assert_eq!(set, Some(Ok(())), "automation selects a row");
    assert_eq!(fields(&host)["selected"], serde_json::json!([2]), "a row named twice is selected once");

    press(&mut fixture, "Chalk");
    let batch = [("selected".to_owned(), serde_json::json!([0])), ("kind".to_owned(), serde_json::json!(7))];
    let refused = host.borrow_mut().get_mut::<Manager>().map(|manager| manager.set_json_fields(fixture.ctx(), &batch));
    assert!(matches!(refused, Some(Err(_))), "a kind the manager does not show refuses the batch");
    assert_eq!(fields(&host)["selected"], serde_json::json!([1]), "the selection is as it was before the batch");
    let taken = host.borrow_mut().get_mut::<Manager>().map(Manager::take).unwrap_or_default();
    assert_eq!(taken.kind, None, "a refused batch reports no kind pick");
}

/// A manager over more presets than its dialog can show, with its edit buttons.
fn open_long(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) {
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Brushes")], 0);
    manager.names((0..60).map(|at| format!("Preset {at}")).collect());
    manager.edit_buttons(true);
    host.borrow_mut().open(manager);
    fixture.idle(6);
}

#[track_caller]
fn only(fixture: &Fixture, role: Role, what: &str) -> Rect {
    match fixture.by_role(role).into_iter().next() {
        Some(target) => target.rect,
        None => panic!("{what} is shown"),
    }
}

/// A long list scrolls inside the dialog under the kind select instead of growing past it, follows the dialog when its
/// edge is dragged, and a manager opened later has the size the last one was left at.
#[trial]
fn the_list_fills_a_resized_dialog_that_reopens_at_its_size() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    open_long(&host, &mut fixture);
    let opened = only(&fixture, Role::DIALOG, "the dialog");
    let list = only(&fixture, Role::LIST, "the list");
    assert!(opened.contains_rect(list), "the list stays inside the dialog: {list:?} in {opened:?}");

    fixture.drag_at(opened.center_bottom() - Vec2::new(0.0, 1.0), Vec2::new(0.0, -120.0)).idle(4);
    let resized = only(&fixture, Role::DIALOG, "the dialog");
    let shorter = only(&fixture, Role::LIST, "the list");
    assert!(resized.height() < opened.height() - 1.0, "its bottom edge resizes the dialog: {opened:?} -> {resized:?}");
    assert!(shorter.height() < list.height() - 1.0, "the list follows the dialog's size: {list:?} -> {shorter:?}");
    assert!(resized.contains_rect(shorter), "the list stays inside the resized dialog: {shorter:?} in {resized:?}");

    press(&mut fixture, "Done");
    assert!(!host.borrow().is_open::<Manager>(), "Done closes the manager");
    open_long(&host, &mut fixture);
    let reopened = only(&fixture, Role::DIALOG, "the dialog");
    assert!((reopened.height() - resized.height()).abs() < 1.0, "it reopens at the size it was left at: {resized:?} -> {reopened:?}");
}

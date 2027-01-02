//! `HostedPresetManager`: the list keeps a selection the host reads, Shift and Cmd/Ctrl pick several presets under
//! `SelectMode::Multi`, and a button that acts on the selection is disabled while nothing is selected.

use craft_ui::contract::{Entry, SelectMode};
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetRow};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

type Manager = HostedPresetManager<u32>;

/// The four presets of the first kind.
fn names() -> Vec<String> {
    (1..=4).map(|at| format!("Preset {at}")).collect()
}

/// A hosted manager over two kinds, showing `names()` with Load… and Save Set…, Save Set… acting on the selection.
fn rig() -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Contours"), Entry::new(1, "Tools")], 0);
    manager.names(names());
    manager.actions(vec![(Label::from("Load…"), None), (Label::from("Save Set…"), None)]);
    manager.selection_actions(vec![1]);
    manager.select(SelectMode::Multi);
    host.borrow_mut().open(manager);
    fixture.room(vec2(640.0, 520.0)).idle(10);
    (fixture, host)
}

fn with<R>(host: &Rc<RefCell<DialogHost>>, f: impl FnOnce(&mut Manager) -> R) -> R {
    f(host.borrow_mut().get_mut::<Manager>().expect("the manager is open"))
}

fn save_set_enabled(fixture: &Fixture) -> bool {
    let button = fixture.by_label("Save Set…").expect("the Save Set… button");
    !fixture.tree().is_disabled_key(button.node)
}

fn click(fixture: &mut Fixture, label: &str, mods: Modifiers) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.hold(mods).click(&target);
    fixture.hold(Modifiers::NONE);
    fixture.settle();
}

#[trial]
fn the_hosted_manager_keeps_a_selection_and_gates_its_selection_actions() {
    let (mut fixture, host) = rig();
    assert!(with(&host, |manager| manager.selected()).is_empty(), "nothing is selected at first");
    assert!(!save_set_enabled(&fixture), "Save Set… is disabled without a selection");
    click(&mut fixture, "Save Set…", Modifiers::NONE);
    assert!(with(&host, |manager| manager.take().actions).is_empty(), "a disabled Save Set… reports no press");

    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    assert_eq!(with(&host, |manager| manager.selected()), [0, 2], "a plain click and a Cmd/Ctrl click select two presets");
    fixture.idle(2);
    assert!(save_set_enabled(&fixture), "Save Set… is enabled with a selection");
    let _ = with(&host, |manager| manager.take());
    click(&mut fixture, "Save Set…", Modifiers::NONE);
    assert_eq!(with(&host, |manager| manager.take().actions), [1], "Save Set… reports its press");
    assert_eq!(with(&host, |manager| manager.selected()), [0, 2], "the press keeps the selection");

    // The host replaces the rows (a delete): the old indices no longer name the same presets.
    with(&host, |manager| manager.names(names().into_iter().skip(1).collect()));
    fixture.idle(2);
    assert!(with(&host, |manager| manager.selected()).is_empty(), "new rows clear the selection");
    assert!(!save_set_enabled(&fixture), "Save Set… is disabled again");
}

/// The rows of `names()`, those at the indices in `groups` as groups.
fn rows_with_groups(groups: &[usize]) -> Vec<PresetRow<usize>> {
    let row = |(at, name)| if groups.contains(&at) { PresetRow::group(at, name, 0) } else { PresetRow::item(at, name, 0) };
    names().into_iter().enumerate().map(row).collect()
}

/// Rows under the same names keep the selected presets, except one whose row is now a group.
#[trial]
fn a_selected_preset_replaced_by_a_group_of_its_name_is_deselected() {
    let (mut fixture, host) = rig();
    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    click(&mut fixture, "Preset 4", Modifiers::COMMAND);
    for (groups, selected) in [(vec![], vec![0, 2, 3]), (vec![1], vec![0, 2, 3]), (vec![2], vec![0, 3]), (vec![0, 3], vec![])] {
        with(&host, |manager| manager.rows(rows_with_groups(&groups)));
        fixture.idle(2);
        assert_eq!(with(&host, |manager| manager.selected()), selected, "the rows at {groups:?} are groups");
        assert_eq!(save_set_enabled(&fixture), !selected.is_empty(), "Save Set… follows the selection with groups at {groups:?}");
    }
}

/// A Shift range starts at a preset that is still selected when the one it started at became a group.
#[trial]
fn a_shift_range_starts_at_a_selected_preset_after_its_start_became_a_group() {
    let (mut fixture, host) = rig();
    let ctx = fixture.ctx().clone();
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([0, 2]))).expect("two rows are taken");
    fixture.idle(2);
    with(&host, |manager| manager.rows(rows_with_groups(&[0])));
    fixture.idle(2);
    click(&mut fixture, "Preset 4", Modifiers::SHIFT);
    assert_eq!(with(&host, |manager| manager.selected()), [2, 3], "the range runs from Preset 3, not from the group");
}

/// The keyboard enters the list at a preset that is still selected when the last selected one became a group.
#[trial]
fn delete_targets_a_selected_preset_after_the_initial_lead_became_a_group() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let mut manager = Manager::new("Preset Manager", vec![Entry::new(0, "Contours"), Entry::new(1, "Tools")], 0);
    manager.names(names());
    manager.select(SelectMode::Multi);
    manager.set_json_field(fixture.ctx(), "selected", serde_json::json!([0, 2])).expect("two rows are taken");
    manager.rows(rows_with_groups(&[2]));
    host.borrow_mut().open(manager);

    fixture.room(vec2(640.0, 520.0)).settle();
    for _ in 0..4 {
        if fixture.focused_role().is_some_and(|role| role.deletes) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(fixture.focused_role().is_some_and(|role| role.deletes), "the preset list has keyboard focus");
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    let deletes: Vec<_> = with(&host, |manager| manager.take().events).into_iter().filter(|event| matches!(event, PresetEvent::Delete(_))).collect();
    assert_eq!(deletes, [PresetEvent::Delete(0)], "Delete names the selected preset, not the group");
}

#[trial]
fn the_selection_can_be_set_by_automation_and_a_kind_change_clears_it() {
    let (fixture, host) = rig();
    let ctx = fixture.ctx().clone();
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([3, 1]))).expect("two rows are taken");
    assert_eq!(with(&host, |manager| manager.selected()), [1, 3]);
    assert_eq!(with(&host, |manager| manager.json_fields()).and_then(|fields| fields.get("selected").cloned()), Some(serde_json::json!([1, 3])));
    assert!(with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([9]))).is_err(), "a row past the list is refused");
    assert_eq!(with(&host, |manager| manager.selected()), [1, 3], "a refused selection changes nothing");
    with(&host, |manager| manager.set_json_field(&ctx, "kind", serde_json::json!(0))).expect("the kind already shown");
    assert_eq!(with(&host, |manager| manager.selected()), [1, 3], "the kind already shown keeps its selection");
    with(&host, |manager| manager.set_json_field(&ctx, "kind", serde_json::json!(1))).expect("the other kind");
    assert!(with(&host, |manager| manager.selected()).is_empty(), "the other kind's rows start unselected");

    // Until the host sends the other kind's names, the rows are still the first kind's.
    let early = with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([1])));
    assert!(early.is_err(), "a selection is refused while the rows are the old kind's");
    with(&host, |manager| manager.names(vec![String::from("Tool 1"), String::from("Tool 2")]));
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([1]))).expect("the new kind's row");
    assert_eq!(with(&host, |manager| manager.selected()), [1]);
}

#[trial]
fn a_selection_set_by_automation_is_one_the_list_can_hold() {
    let (mut fixture, host) = rig();
    let ctx = fixture.ctx().clone();
    // A row named twice is selected once: one Cmd/Ctrl click deselects it.
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([1, 1, 2]))).expect("two rows are taken");
    fixture.idle(2);
    click(&mut fixture, "Preset 2", Modifiers::COMMAND);
    assert_eq!(with(&host, |manager| manager.selected()), [2], "one Cmd/Ctrl click deselects the row");

    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([3, 1]))).expect("two rows are taken");
    with(&host, |manager| manager.select(SelectMode::Single));
    assert_eq!(with(&host, |manager| manager.selected()).len(), 1, "a list that selects one preset keeps one");
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([2, 2]))).expect("one row named twice is one row");
    assert_eq!(with(&host, |manager| manager.selected()), [2]);

    with(&host, |manager| manager.select(SelectMode::None));
    assert!(with(&host, |manager| manager.selected()).is_empty(), "a list that selects nothing keeps nothing");
    assert!(with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([0]))).is_err(), "and takes no row");
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([]))).expect("no rows is what it holds");
}

#[trial]
fn a_pick_in_the_rows_of_the_kind_shown_before_selects_nothing() {
    let (mut fixture, host) = rig();
    let ctx = fixture.ctx().clone();
    with(&host, |manager| manager.set_json_field(&ctx, "kind", serde_json::json!(1))).expect("the other kind");
    fixture.idle(2);
    // The host has not sent the other kind's names: the list still shows the first kind's rows.
    click(&mut fixture, "Preset 2", Modifiers::NONE);
    fixture.idle(2);
    assert!(with(&host, |manager| manager.selected()).is_empty(), "a row of the kind shown before is not selected under the new kind");
    assert!(!save_set_enabled(&fixture), "Save Set… stays disabled");
    with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([]))).expect("the empty selection it reports is taken back");

    with(&host, |manager| manager.names(names()));
    fixture.idle(2);
    click(&mut fixture, "Preset 2", Modifiers::NONE);
    assert_eq!(with(&host, |manager| manager.selected()), [1], "a pick selects once the new kind's rows are there");
}

#[trial]
fn a_list_narrowed_to_one_preset_keeps_a_selected_one() {
    let (mut fixture, host) = rig();
    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    click(&mut fixture, "Preset 4", Modifiers::COMMAND);
    click(&mut fixture, "Preset 4", Modifiers::COMMAND);
    let selected = with(&host, |manager| manager.selected());
    assert_eq!(selected, [0, 2], "the second Cmd/Ctrl click deselects Preset 4");
    with(&host, |manager| manager.select(SelectMode::Single));
    let kept = with(&host, |manager| manager.selected());
    assert_eq!(kept.len(), 1, "one preset is kept");
    assert!(selected.contains(&kept[0]), "the kept preset {kept:?} was selected, not the one just deselected");
}

#[trial]
fn a_list_narrowed_to_one_preset_extends_from_the_kept_one() {
    let (mut fixture, host) = rig();
    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    assert_eq!(with(&host, |manager| manager.selected()), [0], "the second Cmd/Ctrl click deselects Preset 3");
    with(&host, |manager| manager.select(SelectMode::Single));
    with(&host, |manager| manager.select(SelectMode::Multi));
    fixture.idle(2);
    click(&mut fixture, "Preset 4", Modifiers::SHIFT);
    let extended = with(&host, |manager| manager.selected());
    assert!(extended.contains(&0), "a Shift click extends from the kept Preset 1, not from the deselected one: {extended:?}");
}

#[trial]
fn automation_can_set_every_selection_the_list_reports() {
    for mode in [SelectMode::Multi, SelectMode::Cells] {
        let (mut fixture, host) = rig();
        let ctx = fixture.ctx().clone();
        with(&host, |manager| manager.select(mode));
        fixture.idle(2);
        click(&mut fixture, "Preset 1", Modifiers::NONE);
        click(&mut fixture, "Preset 3", Modifiers::COMMAND);
        let reported = with(&host, |manager| manager.selected());
        assert!(reported.len() > 1, "Cmd/Ctrl picks a second preset under {mode:?}");
        with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!([])))
            .unwrap_or_else(|refusal| panic!("no rows are taken under {mode:?}: {refusal}"));
        with(&host, |manager| manager.set_json_field(&ctx, "selected", serde_json::json!(reported)))
            .unwrap_or_else(|refusal| panic!("the reported rows are taken back under {mode:?}: {refusal}"));
        assert_eq!(with(&host, |manager| manager.selected()), reported);
    }
}

/// The rows selected after a click on Preset 1, a Cmd/Ctrl click on Preset 3, `then`, and a Shift click on Preset 4.
fn shift_extended(then: impl FnOnce(&mut Manager, &egui::Context)) -> Vec<usize> {
    let (mut fixture, host) = rig();
    let ctx = fixture.ctx().clone();
    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    with(&host, |manager| then(manager, &ctx));
    fixture.idle(2);
    click(&mut fixture, "Preset 4", Modifiers::SHIFT);
    with(&host, |manager| manager.selected())
}

#[trial]
fn a_refused_batch_leaves_the_selection_and_the_kind_as_they_were() {
    let untouched = shift_extended(|_, _| {});
    let refused = shift_extended(|manager, ctx| {
        let batch = [(String::from("kind"), serde_json::json!(1)), (String::from("selected"), serde_json::json!([9]))];
        assert!(manager.set_json_fields(ctx, &batch).is_err(), "a row past the list refuses the batch");
        assert_eq!(manager.kind(), &0, "the kind is put back");
        assert_eq!(manager.selected(), [0, 2], "the selection is put back");
        assert!(manager.take().kind.is_none(), "no kind pick is left for the host");
    });
    assert_eq!(refused, untouched, "a Shift click extends from the same row as before the refused batch");
}

/// Picks `kind` from the Preset Type list.
fn pick_kind(fixture: &mut Fixture, kind: &str) {
    let list = fixture.by_label("Preset Type").expect("the Preset Type list");
    fixture.click(&list).idle(4);
    let entry = fixture.by_label(kind).unwrap_or_else(|| panic!("the Preset Type list offers {kind}"));
    fixture.click(&entry).idle(10);
}

#[trial]
fn a_pick_of_the_kind_already_shown_keeps_its_selection() {
    let (mut fixture, host) = rig();
    click(&mut fixture, "Preset 1", Modifiers::NONE);
    click(&mut fixture, "Preset 3", Modifiers::COMMAND);
    let selected = with(&host, |manager| manager.selected());
    let _ = with(&host, |manager| manager.take());

    // The rows are still this kind's: nothing waits for the host, and the indices name the same presets.
    pick_kind(&mut fixture, "Contours");
    assert_eq!(with(&host, |manager| manager.take().kind), Some(0), "the pick is reported");
    assert_eq!(with(&host, |manager| manager.selected()), selected, "the kind already shown keeps its selection");
    click(&mut fixture, "Preset 4", Modifiers::COMMAND);
    assert!(with(&host, |manager| manager.selected()).len() > selected.len(), "and its list still selects");

    pick_kind(&mut fixture, "Tools");
    assert!(with(&host, |manager| manager.selected()).is_empty(), "the other kind's rows start unselected");
}

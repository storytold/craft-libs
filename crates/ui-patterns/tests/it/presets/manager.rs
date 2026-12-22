//! `HostedPresetManager`'s reorder: off by default; turned on, a drag or the list's move shortcut reports a move by
//! the presets' indices, and the moved preset stays selected once the app applies the move.

use craft_behavior::EditEvent;
use craft_ui::contract::{Entry, ReorderMove};
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::presets::{HostedPresetManager, PresetEvent, PresetFooterEvent, PresetReorder};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2, vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

type Host = Rc<RefCell<DialogHost>>;

fn names() -> Vec<String> {
    vec![String::from("Preset 1"), String::from("Preset 2"), String::from("Preset 3")]
}

/// A host showing the manager over Preset 1 to 3, with reordering on when `reorder` is.
fn rig(reorder: bool) -> (Fixture, Host) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = HostedPresetManager::new("Preset Manager", vec![Entry::new(0u32, "Tools"), Entry::new(1u32, "Contours")], 0);
    manager.names(names());
    if reorder {
        manager.reorder(Some(PresetReorder::items()));
    }
    host.borrow_mut().open(manager);
    fixture.idle(6);
    (fixture, host)
}

/// The committed moves the manager reported since the last take.
fn moves(host: &Host) -> Vec<ReorderMove<usize>> {
    let taken = host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").take();
    taken
        .events
        .into_iter()
        .filter_map(|event| match event {
            PresetEvent::Reorder(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => Some(after),
            _ => None,
        })
        .collect()
}

/// The indices of the presets the manager has selected.
fn selected(host: &Host) -> Vec<usize> {
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").selection().items.clone()
}

/// Drags Preset 3 onto the top quarter of Preset 1's row.
fn drag_last_to_first(fixture: &mut Fixture) {
    let first = fixture.by_label("Preset 1").expect("the first preset");
    let from = fixture.by_label("Preset 3").expect("the last preset").center();
    let to = first.center() - vec2(0.0, first.rect.height() / 4.0);
    fixture.drag_at(from, to - from);
    fixture.idle(4);
}

/// Turned on, a drag reports the move of the dragged preset to the drop place; the app's new names keep it selected.
/// Off, as a new manager is, the same drag moves nothing.
#[trial]
fn a_drag_in_a_reordering_manager_moves_the_preset_and_keeps_it_selected() {
    let (mut fixture, host) = rig(false);
    drag_last_to_first(&mut fixture);
    assert!(moves(&host).is_empty(), "a manager without reorder reports no move");

    let (mut fixture, host) = rig(true);
    drag_last_to_first(&mut fixture);
    let reported = moves(&host);
    assert!(matches!(&reported[..], [mv] if mv.key == 2 && mv.keys == [2] && mv.to < 2), "Preset 3 moves above Preset 2: {reported:?}");
    // The app performs the move and gives the manager the new order.
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").names(vec![
        String::from("Preset 3"),
        String::from("Preset 1"),
        String::from("Preset 2"),
    ]);
    fixture.idle(4);
    let moved = fixture.by_label("Preset 3").expect("the moved preset");
    assert_eq!(fixture.tree().selected_of(moved.node), Some(true), "the dragged preset stays selected");
    let other = fixture.by_label("Preset 2").expect("the preset now last");
    assert_ne!(fixture.tree().selected_of(other.node), Some(true), "the preset now at its old place is not selected");
}

/// The list's move shortcut on the focused preset reports a move by one place. The selection follows a move when the
/// app's names do, and stays when they do not.
#[trial]
fn the_move_shortcut_moves_the_focused_preset() {
    let (mut fixture, host) = rig(true);
    let middle = fixture.by_label("Preset 2").expect("the middle preset");
    fixture.click(&middle);
    fixture.idle(2);
    let _ = moves(&host);
    fixture.key(Key::CloseBracket, Modifiers::COMMAND);
    fixture.idle(4);
    let reported = moves(&host);
    assert!(matches!(&reported[..], [mv] if mv.keys == [1] && mv.to < 1), "Preset 2 moves up one place: {reported:?}");
    // Until the app sets the names, the selection names the preset where the list still shows it.
    fixture.idle(2);
    assert!(selected(&host).contains(&1), "the selection waits for the names: {:?}", selected(&host));
    let waiting = fixture.by_label("Preset 1").expect("the preset still first");
    assert_ne!(fixture.tree().selected_of(waiting.node), Some(true), "the preset at the destination is not selected yet");

    // The app performs the move; the next shortcut moves the same preset, now first, back down.
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").names(vec![
        String::from("Preset 2"),
        String::from("Preset 1"),
        String::from("Preset 3"),
    ]);
    fixture.idle(4);
    fixture.key(Key::OpenBracket, Modifiers::COMMAND);
    fixture.idle(4);
    let reported = moves(&host);
    assert!(matches!(&reported[..], [mv] if mv.keys == [0] && mv.to == mv.keys[0] + 1), "the moved preset moves one place down: {reported:?}");

    // The app does not perform this move and sets the names it has: the selection stays on the preset.
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").names(vec![
        String::from("Preset 2"),
        String::from("Preset 1"),
        String::from("Preset 3"),
    ]);
    fixture.idle(4);
    assert!(selected(&host).contains(&0), "a move the app did not perform leaves the selection: {:?}", selected(&host));
}

/// The footer's Delete names no preset: the selection stays for the app to read which one, and once the app sets the
/// names without it, the preset now at its index is not selected, so a second Delete has nothing to delete.
#[trial]
fn the_selection_does_not_pass_to_the_next_preset_after_a_footer_delete() {
    let (mut fixture, host) = rig(false);
    let first = fixture.by_label("Preset 1").expect("the first preset");
    fixture.click(&first);
    fixture.idle(2);
    let delete = fixture.by_label("Delete").expect("the footer's Delete");
    fixture.click(&delete);
    fixture.idle(2);
    {
        let mut host = host.borrow_mut();
        let manager = host.get_mut::<HostedPresetManager<u32>>().expect("the manager is open");
        let events = manager.take().events;
        assert!(events.iter().any(|event| matches!(event, PresetEvent::Footer(PresetFooterEvent::Delete))), "Delete is reported: {events:?}");
        assert!(manager.selection().items.contains(&0), "the app can read which preset to delete: {:?}", manager.selection());
        // The app deletes Preset 1.
        manager.names(names().split_off(1));
        assert!(manager.selection().items.is_empty(), "nothing is selected after the delete: {:?}", manager.selection());
    }
    fixture.idle(4);
    let next = fixture.by_label("Preset 2").expect("the preset now first");
    assert_ne!(fixture.tree().selected_of(next.node), Some(true), "the next preset is not selected");
}

/// An automation set that leaves the manager on its kind leaves the selection: setting the kind already shown, and a
/// batch refused after it set another kind. A set that changes the kind drops it.
#[trial]
fn an_automation_set_that_keeps_the_kind_keeps_the_selection() {
    let (mut fixture, host) = rig(false);
    let first = fixture.by_label("Preset 1").expect("the first preset");
    fixture.click(&first);
    fixture.idle(2);
    let ctx = fixture.ctx().clone();
    let mut host = host.borrow_mut();
    let manager = host.get_mut::<HostedPresetManager<u32>>().expect("the manager is open");
    let picked = manager.selection().clone();
    assert!(!picked.items.is_empty(), "the clicked preset is selected");

    manager.set_json_field(&ctx, "kind", json!(0)).expect("the kind shown is a kind");
    assert_eq!(manager.selection(), &picked, "the same kind keeps the selection");

    let batch = [(String::from("kind"), json!(1)), (String::from("unknown"), json!(true))];
    manager.set_json_fields(&ctx, &batch).expect_err("an unknown field is refused");
    assert_eq!(manager.kind(), &0, "the refused batch leaves the kind");
    assert_eq!(manager.selection(), &picked, "the refused batch leaves the selection");
    assert_eq!(manager.take().kind, Some(0), "the refused batch leaves the kind pick the app takes");

    manager.set_json_field(&ctx, "kind", json!(1)).expect("the other kind");
    assert!(manager.selection().items.is_empty(), "another kind drops the selection: {:?}", manager.selection());
}

//! The Tabs dialog: its focus (it opens on the default interval, Set moves into the new stop's row), staged edits, Set and
//! Clear, a refused list of fields, and a held OK.

use craft_behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft_text::ui::ruler::{TabAlign, TabLeader, TabStop};
use craft_text::ui::tabs_dialog::{TabStopsDialog, TabStopsResult};
use craft_ui::dialog::{DialogResult, DialogStack, StackDialog as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// Which of `labels` holds the focus.
fn focused<'a>(fixture: &Fixture, labels: &[&'a str]) -> Option<&'a str> {
    let focused = craft_ui::testing::access::focused_key(fixture.tree());
    labels.iter().copied().find(|label| fixture.by_label(label).is_some_and(|target| target.node == focused))
}

/// A fixture showing `dialog`, and where the result of a closing OK lands.
type Shown = (Fixture, Rc<RefCell<TabStopsDialog>>, Rc<RefCell<Option<TabStopsResult>>>);

fn shown(dialog: TabStopsDialog) -> Shown {
    let dialog = Rc::new(RefCell::new(dialog));
    let result = Rc::new(RefCell::new(None));
    let (shown, landed) = (dialog.clone(), result.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(DialogResult::Ok(answer)) = shown.borrow_mut().show(ui, &DialogStack::default()) {
            *landed.borrow_mut() = Some(answer);
        }
    });
    fixture.idle(30);
    (fixture, dialog, result)
}

fn press(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}

fn stop(position: f32, align: TabAlign, leader: TabLeader) -> TabStop {
    TabStop { position, align, leader }
}

/// Types `text` into the first row's position field and leaves the field, which ends the edit.
fn retype_first_position(fixture: &mut Fixture, text: &str) {
    press(fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).idle(4);
}

/// Escape puts back the position from before the edit. An edit that ends because something else moved the stop leaves it
/// where that change put it.
#[trial]
fn a_position_edit_ended_by_another_change_keeps_that_change() {
    let (gesture, held) = (GestureId::new(1), Mixed::Same(Some(36.0)));
    for (reason, before, left) in [(CancelReason::Escape, Some(held), 36.0), (CancelReason::HostChanged, None, 50.0)] {
        let left_tab = |position| stop(position, TabAlign::Left, TabLeader::None);
        let mut dialog = TabStopsDialog::new(vec![left_tab(36.0), left_tab(72.0)], 36.0);
        dialog.apply_position(0, EditEvent::begin(gesture, held, "Tab stop position:".into(), None));
        dialog.apply_position(0, EditEvent::update(gesture, Some(60.0)));
        dialog.edit_position(0, 50.0);
        dialog.apply_position(0, EditEvent::cancel(gesture, reason, before));
        assert_eq!(dialog.result().stops, [left_tab(left), left_tab(72.0)], "{reason:?}");
    }
}

#[trial]
fn the_dialog_opens_on_the_default_interval_and_set_moves_into_the_new_stop() {
    let dialog = Rc::new(RefCell::new(TabStopsDialog::new(Vec::new(), 36.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(30);
    let labels = ["Default tab stops:", "Tab stop position:", "Set"];
    assert_eq!(focused(&fixture, &labels), Some("Default tab stops:"), "the dialog opens on its first field");
    let set = fixture.by_label("Set").expect("Set is shown");
    fixture.click(&set).idle(4);
    assert_eq!(focused(&fixture, &labels), Some("Tab stop position:"), "Set moves the focus into the new stop's position");
    let set = fixture.by_label("Set").expect("Set is shown");
    fixture.click(&set).idle(4);
    let key = craft_ui::testing::access::focused_key(fixture.tree());
    assert_eq!(fixture.tree().name_of(key), Some("Tab stop position:"), "a second Set moves into a position field too");
    let value = fixture.tree().value_of(key).unwrap_or_default();
    assert!(value.contains("72"), "the focus is in the new row's field, at 72 pt: {value:?}");
}

#[trial]
fn editing_a_stop_position_stages_a_clear_and_a_set_and_the_selection_follows_it() {
    let stops = vec![stop(72.0, TabAlign::Right, TabLeader::Dot), stop(144.0, TabAlign::Left, TabLeader::None)];

    let (mut fixture, _, result) = shown(TabStopsDialog::new(stops.clone(), 36.0));
    retype_first_position(&mut fixture, "108");
    press(&mut fixture, "OK");
    let moved = result.borrow().clone().expect("OK answered");
    assert_eq!(
        moved.stops,
        vec![stop(108.0, TabAlign::Right, TabLeader::Dot), stop(144.0, TabAlign::Left, TabLeader::None)],
        "the moved stop keeps its alignment and leader"
    );
    assert_eq!(moved.cleared, vec![72.0], "the old position is cleared");

    let (mut fixture, _, result) = shown(TabStopsDialog::new(stops, 36.0));
    retype_first_position(&mut fixture, "144");
    press(&mut fixture, "OK");
    let merged = result.borrow().clone().expect("OK answered");
    assert_eq!(merged.stops, vec![stop(144.0, TabAlign::Right, TabLeader::Dot)], "two stops on one position merge, the edited one winning");
    assert_eq!(merged.cleared, vec![72.0]);
}

/// Assistive technology changes two rows in one frame, and the first row moves onto the second. Both changes reach their
/// own rows before the two stops merge, and the moved stop wins.
#[trial]
fn changes_of_two_rows_in_one_frame_reach_their_own_rows_when_stops_merge() {
    let left = |position| stop(position, TabAlign::Left, TabLeader::None);
    let stops = vec![left(72.0), stop(144.0, TabAlign::Right, TabLeader::None), left(216.0)];
    // The place of Center in the Alignment list, and a position.
    let changes = [("Alignment", 1.0, stop(216.0, TabAlign::Center, TabLeader::None)), ("Tab stop position:", 300.0, left(300.0))];
    for (label, value, changed) in changes {
        let (mut fixture, dialog, _) = shown(TabStopsDialog::new(stops.clone(), 36.0));
        let role = if label == "Alignment" { Role::COMBO_BOX } else { Role::SPIN_BUTTON };
        let third = fixture.by_role(role).into_iter().filter(|field| fixture.tree().name_of(field.node) == Some(label)).nth(2);
        let third = third.expect("the field of the third row");
        let first = fixture.by_label("Tab stop position:").expect("the position of the first row");
        let requests = [(144.0, &first), (value, &third)];
        fixture.frame(requests.map(|(value, field)| access_request_on(AccessActionKind::SetValue(value), field)).to_vec()).idle(4);
        assert_eq!(dialog.borrow_mut().result().stops, [left(144.0), changed], "{label}");
    }
}

/// Assistive technology sets the first position while the third is typed and stands on the second stop. No stop merges
/// before the typing ends, and Escape puts the third one back.
#[trial]
fn a_position_set_while_another_is_typed_merges_no_stop() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(vec![at(72.0), at(144.0), at(216.0)], 36.0));
    let positions = fixture.by_role(Role::SPIN_BUTTON).into_iter();
    let mut positions = positions.filter(|field| fixture.tree().name_of(field.node) == Some("Tab stop position:"));
    let first = positions.next().expect("the position of the first row");
    let third = positions.nth(1).expect("the position of the third row");
    drop(positions);
    fixture.click(&third).key(Key::A, Modifiers::COMMAND).type_text("144").idle(4);
    // The focus returns to the third row in the same frame, so the typing stays open.
    let set = access_request_on(AccessActionKind::SetValue(73.0), &first);
    fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &third)]).idle(4);
    let fields = dialog.borrow().json_fields().expect("the dialog lists its fields");
    assert_eq!(fields["stops"], json!([at(73.0), at(144.0), at(144.0)]), "the typed number stands on the second stop");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(dialog.borrow_mut().result().stops, [at(73.0), at(144.0), at(216.0)]);
}

/// Clear takes away a row above the one whose position is being edited, or that row itself. Another edit then sorts and
/// merges the stops at once.
#[trial]
fn a_cleared_row_ends_the_position_edit_of_the_rows_from_it_on() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    let (gesture, held) = (GestureId::new(1), Mixed::Same(Some(144.0)));
    for cleared in [0, 1] {
        let mut dialog = TabStopsDialog::new(vec![at(72.0), at(144.0), at(216.0), at(288.0)], 36.0);
        dialog.apply_position(1, EditEvent::begin(gesture, held, "Tab stop position:".into(), None));
        dialog.select(Some(cleared));
        dialog.clear();
        dialog.apply_position(0, EditEvent::set(Mixed::Mixed, Some(288.0), "Tab stop position:".into(), None));
        let fields = dialog.json_fields().expect("the dialog lists its fields");
        assert_eq!(fields["stops"], json!([at(216.0), at(288.0)]), "row {cleared} is cleared");
    }
}

/// A row is cleared after a stop above or below it moved past the last one. The result is still in order.
#[trial]
fn a_cleared_row_leaves_the_moved_stops_to_be_sorted() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    for (moved, cleared, positions) in [(0, 1, [216.0, 360.0]), (1, 0, [216.0, 360.0]), (1, 1, [72.0, 216.0])] {
        let mut dialog = TabStopsDialog::new(vec![at(72.0), at(144.0), at(216.0)], 36.0);
        dialog.edit_position(moved, 360.0);
        dialog.select(Some(cleared));
        dialog.clear();
        assert_eq!(dialog.result().stops, positions.map(at), "row {moved} moved, row {cleared} cleared");
    }
}

/// Three stops move onto a fourth, each within the distance that merges two stops of the one moved last. That one stays
/// alone.
#[trial]
fn the_stop_moved_last_replaces_every_stop_that_it_meets() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    let last = |position: f32| stop(position, TabAlign::Decimal, TabLeader::Dot);
    let mut dialog = TabStopsDialog::new(vec![at(72.0), at(144.0), at(216.0), last(288.0)], 36.0);
    for (row, position) in [(0, 143.75), (2, 144.25), (3, 144.0)] {
        dialog.edit_position(row, position);
    }
    assert_eq!(dialog.result().stops, [last(144.0)]);
}

/// Assistive technology moves the first stop past the second and selects the second in one frame. The selection is on the
/// second stop, which is now the first row.
#[trial]
fn a_row_selected_in_the_frame_of_a_move_stays_selected_in_its_new_place() {
    let stops = [72.0, 144.0, 216.0].map(|at| stop(at, TabAlign::Left, TabLeader::None));
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(stops.to_vec(), 36.0));
    let first = fixture.by_label("Tab stop position:").expect("the position of the first row");
    let second = fixture.by_label("144 pt").expect("the second row");
    let requests = [(AccessActionKind::SetValue(180.0), &first), (AccessActionKind::Click, &second)];
    fixture.frame(requests.map(|(action, target)| access_request_on(action, target)).to_vec()).idle(4);
    let positions: Vec<f32> = dialog.borrow_mut().result().stops.iter().map(|stop| stop.position).collect();
    assert_eq!(positions, [144.0, 180.0, 216.0], "the first stop moved past the second");
    let fields = dialog.borrow().json_fields().expect("the dialog lists its fields");
    assert_eq!(fields["selected"], json!(0), "the stop at 144 pt is selected");
}

/// A position that is cleared stays cleared when a typed number only passes it: a longer number follows, or Escape ends
/// the edit. An edit that ends on the position sets a stop there again.
#[trial]
fn a_typed_number_that_passes_a_cleared_position_keeps_it_cleared() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    for (ending, stops, cleared) in
        [("a longer number", vec![at(360.0)], vec![36.0, 72.0]), ("Escape", vec![at(72.0)], vec![36.0]), ("Enter", vec![at(36.0)], vec![72.0])]
    {
        let mut dialog = TabStopsDialog::new(vec![at(36.0), at(72.0)], 36.0);
        dialog.select(Some(0));
        dialog.clear();
        let (mut fixture, dialog, _) = shown(dialog);
        press(&mut fixture, "Tab stop position:");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("36").idle(4);
        match ending {
            "Escape" => fixture.key(Key::Escape, Modifiers::NONE),
            "Enter" => fixture.key(Key::Enter, Modifiers::NONE),
            _ => fixture.type_text("0").key(Key::Tab, Modifiers::NONE),
        };
        fixture.idle(4);
        let result = dialog.borrow_mut().result();
        assert_eq!((result.stops, result.cleared), (stops, cleared), "{ending}");
    }
}

/// Several position edits before the result: a cleared position that any stop ends on is set again, and one that a stop
/// only passes stays cleared.
#[trial]
fn a_cleared_position_is_set_again_by_any_of_several_edits() {
    let at = |position: f32| stop(position, TabAlign::Left, TabLeader::None);
    for (edits, stops, cleared) in [
        ([(0, 36.0), (1, 200.0)], [at(36.0), at(200.0)], vec![72.0, 108.0]),
        ([(0, 200.0), (1, 36.0)], [at(36.0), at(200.0)], vec![72.0, 108.0]),
        ([(0, 36.0), (0, 90.0)], [at(90.0), at(108.0)], vec![36.0, 72.0]),
    ] {
        let mut dialog = TabStopsDialog::new(vec![at(36.0), at(72.0), at(108.0)], 36.0);
        dialog.select(Some(0));
        dialog.clear();
        for (row, position) in edits {
            dialog.edit_position(row, position);
        }
        let result = dialog.result();
        assert_eq!((result.stops, result.cleared), (stops.to_vec(), cleared), "{edits:?}");
    }
}

#[trial]
fn set_adds_the_next_free_multiple_and_clear_keeps_the_position_cleared() {
    let stops = vec![stop(72.0, TabAlign::Right, TabLeader::None), stop(144.0, TabAlign::Left, TabLeader::None)];
    let (mut fixture, _, result) = shown(TabStopsDialog::new(stops, 36.0));
    press(&mut fixture, "Set");
    press(&mut fixture, "Clear");
    press(&mut fixture, "Set");
    press(&mut fixture, "OK");
    let answer = result.borrow().clone().expect("OK answered");
    let positions: Vec<f32> = answer.stops.iter().map(|stop| stop.position).collect();
    assert_eq!(positions, vec![72.0, 144.0, 216.0], "Set steps past the last stop, and past a position that was cleared");
    assert_eq!(answer.cleared, vec![180.0], "Clear keeps the position to be cleared");
}

/// A list that sets one stop, at `position`, another interval and its row, then a field the dialog refuses.
fn refused_list(position: f32) -> [(String, Value); 4] {
    [
        ("stops", json!([stop(position, TabAlign::Left, TabLeader::None)])),
        ("default_interval", json!(10.0)),
        ("selected", json!(0)),
        ("noSuchField", json!(1)),
    ]
    .map(|(field, value)| (field.to_owned(), value))
}

/// A list whose last field is refused leaves the stops, the selected one, the interval, the positions to be cleared and
/// a shown refusal of OK as they were; the same list without that field applies and ends the refusal.
#[trial]
fn a_refused_list_leaves_the_stops_the_selection_and_the_refusal() {
    let stops = [72.0, 144.0, 216.0].map(|at| stop(at, TabAlign::Left, TabLeader::None));
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(stops.to_vec(), 36.0).held_ok());
    let ctx = fixture.ctx().clone();
    dialog.borrow_mut().select(Some(2));
    dialog.borrow_mut().clear();
    dialog.borrow_mut().select(Some(1));
    fixture.idle(4);
    press(&mut fixture, "OK");
    let filed = dialog.borrow_mut().take_ok().expect("OK filed a result");
    assert_eq!(filed.cleared, vec![216.0]);
    dialog.borrow_mut().answer_ok(Err("Not allowed".into()));
    fixture.idle(4);
    let before = dialog.borrow().json_fields();

    let list = refused_list(216.0);
    assert!(dialog.borrow_mut().set_json_fields(&ctx, &list).is_err(), "the unknown field refuses the list");
    assert_eq!(dialog.borrow().json_fields(), before, "the stops, the interval and the second stop's selection are back");
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is still shown");
    assert_eq!(dialog.borrow_mut().result(), filed, "the cleared position is still to be cleared");

    assert_eq!(dialog.borrow_mut().set_json_fields(&ctx, &list[..3]), Ok(()), "every other field is taken");
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_none(), "the taken list ends the refusal");
    let taken = dialog.borrow_mut().result();
    assert_eq!((taken.stops.len(), taken.default_interval), (1, 10.0));
    assert_eq!(taken.cleared, vec![72.0, 144.0], "a stop holds 216 pt again, and none holds the other two");
}

/// Escape still takes back the position being typed after a refused list, and Set's new stop still takes the focus.
#[trial]
fn a_refused_list_keeps_a_running_position_edit() {
    let stops = vec![stop(72.0, TabAlign::Left, TabLeader::None), stop(144.0, TabAlign::Left, TabLeader::None)];
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(stops.clone(), 36.0));
    let ctx = fixture.ctx().clone();
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("200").idle(4);
    assert!(dialog.borrow_mut().set_json_fields(&ctx, &refused_list(36.0)).is_err());
    fixture.idle(4);
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(dialog.borrow_mut().result().stops, stops, "Escape restores the position the edit began from");

    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0));
    dialog.borrow_mut().new_stop();
    assert!(dialog.borrow_mut().set_json_fields(&ctx, &refused_list(36.0)).is_err());
    fixture.idle(4);
    let labels = ["Default tab stops:", "Tab stop position:"];
    assert_eq!(focused(&fixture, &labels), Some("Tab stop position:"), "the new stop's position takes the focus");
}

#[trial]
fn a_held_ok_stays_open_until_answered_and_a_refusal_shows_until_a_value_changes() {
    let (mut fixture, dialog, result) = shown(TabStopsDialog::new(Vec::new(), 36.0).held_ok());
    press(&mut fixture, "OK");
    assert!(result.borrow().is_none(), "a held OK does not close the dialog");
    let ok = fixture.by_label("OK").expect("OK is shown");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled for the answer");
    assert!(dialog.borrow_mut().take_ok().is_some(), "the filed result reaches the app once");
    assert!(dialog.borrow_mut().take_ok().is_none());

    dialog.borrow_mut().answer_ok(Err("Not allowed".into()));
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is shown");
    let ok = fixture.by_label("OK").expect("OK is shown");
    assert!(!fixture.tree().is_disabled_key(ok.node), "a refusal enables OK again");

    press(&mut fixture, "Set");
    assert!(fixture.by_label("Not allowed").is_none(), "an edit ends the refusal");

    press(&mut fixture, "OK");
    assert!(dialog.borrow_mut().take_ok().is_some());
    dialog.borrow_mut().answer_ok(Ok(()));
    fixture.idle(4);
    let answer = result.borrow().clone().expect("the accepted answer closes the dialog");
    assert_eq!(answer.stops.len(), 1, "the dialog closes with the answer it filed");
}

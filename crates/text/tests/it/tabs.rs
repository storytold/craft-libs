//! The Tabs dialog: its focus (it opens on the default interval, Set moves into the new stop's row), staged edits, Set and
//! Clear, a refused list of fields, and a held OK.

use craft_text::ui::ruler::{TabAlign, TabLeader, TabStop};
use craft_text::ui::tabs_dialog::{TabStopsDialog, TabStopsResult};
use craft_ui::dialog::{DialogResult, DialogStack, StackDialog as _};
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

/// Drawn bare, for a window of its own that has the title and close button, the dialog shows its stops and its Cancel
/// and OK without its own close box, and OK still answers.
#[trial]
fn a_bare_tabs_dialog_has_no_close_box_of_its_own_and_ok_answers() {
    let (framed, _, _) = shown(TabStopsDialog::new(vec![stop(72.0, TabAlign::Left, TabLeader::None)], 36.0));
    assert!(framed.by_label("Close").is_some(), "the dialog over a window has its own close box");

    let (mut fixture, _, result) = shown(TabStopsDialog::new(vec![stop(72.0, TabAlign::Left, TabLeader::None)], 36.0).bare(true));
    assert!(fixture.by_label("Close").is_none(), "the bare dialog leaves the close box to its window");
    assert!(fixture.by_label("Cancel").is_some(), "Cancel is shown");
    press(&mut fixture, "OK");
    assert!(result.borrow().is_some(), "OK answered");
}

/// In the bare dialog the Enter or Escape that ends a stop's position edit ends only the edit: the dialog stays open, an
/// Enter keeps the typed position and an Escape the one the edit began from.
#[trial]
fn a_key_that_ends_a_position_edit_in_the_bare_dialog_does_not_settle_it() {
    let stops = vec![stop(72.0, TabAlign::Left, TabLeader::None)];
    let (mut fixture, _, result) = shown(TabStopsDialog::new(stops.clone(), 36.0).bare(true));
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("108").key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(result.borrow().is_none(), "the Enter that ends the edit does not answer");
    press(&mut fixture, "OK");
    let answer = result.borrow().clone().expect("OK answered");
    assert_eq!(answer.stops, vec![stop(108.0, TabAlign::Left, TabLeader::None)], "the edit kept the typed position");

    let cancelled = Rc::new(RefCell::new(false));
    let dialog = Rc::new(RefCell::new(TabStopsDialog::new(stops, 36.0).bare(true)));
    let (shown, seen) = (dialog.clone(), cancelled.clone());
    let mut fixture = Fixture::new(move |ui| {
        if let Some(DialogResult::Cancel) = shown.borrow_mut().show(ui, &DialogStack::default()) {
            *seen.borrow_mut() = true;
        }
    });
    fixture.idle(30);
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("108").key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(!*cancelled.borrow(), "the Escape that ends the edit does not cancel the dialog");
    assert_eq!(dialog.borrow_mut().result().stops, vec![stop(72.0, TabAlign::Left, TabLeader::None)], "Escape restored the position");
}

/// A bare dialog's refused answer shows its reason, as the framed dialog does, until a value changes.
#[trial]
fn a_bare_dialog_shows_a_refusal_until_a_value_changes() {
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).held_ok().bare(true));
    press(&mut fixture, "OK");
    assert!(dialog.borrow_mut().take_ok().is_some(), "OK filed its result");
    dialog.borrow_mut().answer_ok(Err("Not allowed".into()));
    fixture.idle(4);
    assert!(fixture.by_label("Not allowed").is_some(), "the refusal is shown");
    press(&mut fixture, "Set");
    assert!(fixture.by_label("Not allowed").is_none(), "an edit ends the refusal");
}

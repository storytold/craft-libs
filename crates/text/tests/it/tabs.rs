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

/// The node named `label`: for "Position", the first stop row's position field, not the column header of that name.
fn labelled(fixture: &Fixture, label: &str) -> Option<craft_ui::testing::Target> {
    if label != "Position" {
        return fixture.by_label(label);
    }
    let field = fixture.by_label("Default tab stops:")?;
    let role = fixture.tree().role_of(field.node)?;
    fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label))
}

/// Which of `labels` holds the focus.
fn focused<'a>(fixture: &Fixture, labels: &[&'a str]) -> Option<&'a str> {
    let focused = craft_ui::testing::access::focused_key(fixture.tree());
    labels.iter().copied().find(|label| labelled(fixture, label).is_some_and(|target| target.node == focused))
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
    let target = labelled(fixture, label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}

fn stop(position: f32, align: TabAlign, leader: TabLeader) -> TabStop {
    TabStop { position, align, leader }
}

/// Types `text` into the first row's position field and leaves the field, which ends the edit.
fn retype_first_position(fixture: &mut Fixture, text: &str) {
    press(fixture, "Position");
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
    let labels = ["Default tab stops:", "Position", "Set"];
    assert_eq!(focused(&fixture, &labels), Some("Default tab stops:"), "the dialog opens on its first field");
    let set = fixture.by_label("Set").expect("Set is shown");
    fixture.click(&set).idle(4);
    assert_eq!(focused(&fixture, &labels), Some("Position"), "Set moves the focus into the new stop's position");
    let set = fixture.by_label("Set").expect("Set is shown");
    fixture.click(&set).idle(4);
    let key = craft_ui::testing::access::focused_key(fixture.tree());
    assert_eq!(fixture.tree().name_of(key), Some("Position"), "a second Set moves into a position field too");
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
    press(&mut fixture, "Position");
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
    press(&mut fixture, "Position");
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

/// In the bare dialog, the Enter that ends typing in the default interval's field takes the value and only that: the
/// dialog stays open, and the next Enter is OK again.
#[trial]
fn enter_in_the_default_interval_takes_the_value_and_the_next_enter_answers() {
    let (mut fixture, _, result) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    press(&mut fixture, "Default tab stops:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("50").key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(result.borrow().is_none(), "the Enter that ends the edit does not answer");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    let answer = result.borrow().clone().expect("the next Enter is OK");
    assert!((answer.default_interval - 36.0).abs() > 1.0, "the typed interval was taken: {}", answer.default_interval);
}

/// The Tab stop position box, as in Word: in the bare dialog, Enter there sets a stop at the typed position and leaves
/// the dialog open, and the next Enter is OK; Set does the same with the typed position.
#[trial]
fn enter_in_the_tab_stop_position_box_sets_a_stop_there_and_the_next_enter_answers() {
    let (mut fixture, dialog, result) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("100 pt").key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(result.borrow().is_none(), "the Enter that sets the stop does not answer");
    assert_eq!(dialog.borrow_mut().result().stops, [stop(100.0, TabAlign::Left, TabLeader::None)], "Enter set a stop at the typed position");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    let answer = result.borrow().clone().expect("the next Enter is OK");
    assert_eq!(answer.stops, [stop(100.0, TabAlign::Left, TabLeader::None)]);

    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("90 pt");
    press(&mut fixture, "Set");
    assert_eq!(dialog.borrow_mut().result().stops, [stop(90.0, TabAlign::Left, TabLeader::None)], "Set put the stop at the typed position");
}

/// Which button is the default in the bare dialog: OK when it opens (focus on its first field is not the user's), Set
/// from a click or Tab into the Tab stop position box until Enter there, and neither while another number field holds
/// Enter.
#[trial]
fn the_default_button_follows_the_field_that_holds_enter() {
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    let default = |dialog: &Rc<RefCell<TabStopsDialog>>| {
        let dialog = dialog.borrow();
        (dialog.ok_is_default(), dialog.set_is_default())
    };
    assert_eq!(default(&dialog), (true, false), "OK is the default when the dialog opens");
    press(&mut fixture, "Tab stop position:");
    assert_eq!(default(&dialog), (false, true), "a click into the box makes Set the default");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("100 pt").key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(default(&dialog), (true, false), "after Enter in the box, OK is the default again");
    press(&mut fixture, "Default tab stops:");
    assert_eq!(default(&dialog), (false, false), "a click into Default tab stops: Enter takes the interval");
    fixture.key(Key::Tab, Modifiers::NONE).idle(4);
    assert_eq!(default(&dialog), (false, true), "Tab into the box makes Set the default");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("200 pt").key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(default(&dialog), (true, false), "Escape abandoning a typed position gives the keys back");
    press(&mut fixture, "Position");
    assert_eq!(default(&dialog), (false, false), "a click into a stop's position: Enter takes the position");
}

/// The Tab stop position box shows the next free step until a position is typed (the default interval with no stops),
/// and moves on after Set; selecting a stop does not change it.
#[trial]
fn the_tab_stop_position_box_shows_the_next_free_step() {
    let stops = vec![stop(72.0, TabAlign::Left, TabLeader::None), stop(144.0, TabAlign::Left, TabLeader::None)];
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(stops, 36.0).bare(true));
    let shown_in_box = |fixture: &Fixture| {
        let target = fixture.by_label("Tab stop position:").expect("the box is shown");
        fixture.tree().value_of(target.node).unwrap_or_default().to_owned()
    };
    assert!(shown_in_box(&fixture).contains("180"), "the box opens on the next free step: {:?}", shown_in_box(&fixture));
    let (empty, _, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    assert!(shown_in_box(&empty).starts_with("36"), "with no stops, the default interval: {:?}", shown_in_box(&empty));
    // Set adds a stop where the box shows, and the box moves on to the next free step.
    press(&mut fixture, "Set");
    assert!(shown_in_box(&fixture).contains("216"), "after Set, the next free step: {:?}", shown_in_box(&fixture));
    dialog.borrow_mut().select(Some(1));
    fixture.idle(4);
    assert!(shown_in_box(&fixture).contains("216"), "selecting a stop leaves the box alone: {:?}", shown_in_box(&fixture));
    press(&mut fixture, "Clear");
    // Stops at 72 and 180, 144 cleared: the next free step is 216.
    assert!(shown_in_box(&fixture).contains("216"), "after Clear, the next free step: {:?}", shown_in_box(&fixture));
    // Leaving the box does not take the step it shows as typed: Set adds that step.
    press(&mut fixture, "Tab stop position:");
    press(&mut fixture, "Set");
    let positions: Vec<f32> = dialog.borrow_mut().result().stops.iter().map(|stop| stop.position).collect();
    assert_eq!(positions, vec![72.0, 180.0, 216.0], "Set put a stop at the step the box showed");
}

/// What the Tab stop position box holds when the user changes their mind: Escape restores the box, an emptied box is
/// the next free step again, and Enter on a position a stop holds adds the next free step, as Set does.
#[trial]
fn escape_or_an_emptied_box_leaves_no_position_typed_and_enter_on_a_held_position_adds_the_next_step() {
    let positions = |dialog: &Rc<RefCell<TabStopsDialog>>| dialog.borrow_mut().result().stops.iter().map(|stop| stop.position).collect::<Vec<f32>>();
    let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("90 pt").key(Key::Escape, Modifiers::NONE).idle(4);
    press(&mut fixture, "Set");
    assert_eq!(positions(&dialog), vec![36.0], "Escape dropped the typed position");

    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("90 pt").key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).idle(4);
    press(&mut fixture, "Set");
    assert_eq!(positions(&dialog), vec![36.0, 72.0], "an emptied box is the next free step");

    press(&mut fixture, "Tab stop position:");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("36 pt").key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(positions(&dialog), vec![36.0, 72.0, 108.0], "Enter on a held position adds the next free step, as Set");
}

/// An interval too small to move past a stop (an imported one is not clamped) does not hang the next-step search.
#[trial]
fn a_tiny_default_interval_still_finds_a_next_step() {
    let (fixture, _, _) = shown(TabStopsDialog::new(vec![stop(72.0, TabAlign::Left, TabLeader::None)], 1.0e-7).bare(true));
    assert!(fixture.by_label("Tab stop position:").is_some(), "the dialog drew");
}

/// The field still has focus after Set, but OK has become the default again.
#[trial]
fn typing_another_position_and_enter_together_sets_the_second_stop() {
    use craft_ui::testing::{
        focus::key_release,
        input::{key_press, text},
    };

    for bare in [true, false] {
        let (mut fixture, dialog, result) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(bare));
        press(&mut fixture, "Tab stop position:");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50 pt").key(Key::Enter, Modifiers::NONE).idle(4);
        assert!(dialog.borrow().ok_is_default());
        assert_eq!(focused(&fixture, &["Tab stop position:"]), Some("Tab stop position:"));
        fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), text("100"), key_press(Key::Enter, Modifiers::NONE)]);
        fixture.frame(vec![key_release(Key::A, Modifiers::COMMAND), key_release(Key::Enter, Modifiers::NONE)]).idle(3);
        assert!(result.borrow().is_none(), "Enter belongs to the edit");
        assert_eq!(dialog.borrow_mut().result().stops, [stop(50.0, TabAlign::Left, TabLeader::None), stop(100.0, TabAlign::Left, TabLeader::None)]);
        fixture.key(Key::Enter, Modifiers::NONE).idle(3);
        assert!(result.borrow().is_some(), "a fresh Enter presses OK");
    }
}

/// A fresh edit and Enter can arrive together before the field has held the keys for a pass.
#[trial]
fn position_enter_sets_once_on_a_rerun() {
    use craft_ui::testing::{
        focus::key_release,
        input::{key_press, text},
        pointer,
    };
    for bare in [true, false] {
        let dialog = Rc::new(RefCell::new(TabStopsDialog::new(Vec::new(), 36.0).bare(bare).held_ok()));
        let shown = dialog.clone();
        let discard = Rc::new(std::cell::Cell::new(false));
        let again = discard.clone();
        let mut fixture = Fixture::new(move |ui| {
            if again.take() {
                ui.ctx().request_discard("the frame runs twice");
            }
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.idle(30);
        assert!(dialog.borrow().ok_is_default());
        if !bare {
            assert_eq!(focused(&fixture, &["Default tab stops:"]), Some("Default tab stops:"));
        }
        let pos = fixture.by_label("Tab stop position:").unwrap().center();
        fixture.frame(vec![pointer::moved(pos)]);
        discard.set(true);
        fixture.frame(vec![
            pointer::press(pos),
            pointer::release(pos),
            key_press(Key::A, Modifiers::COMMAND),
            text("100"),
            key_press(Key::Enter, Modifiers::NONE),
        ]);
        assert!(fixture.passes() > 1);
        assert!(dialog.borrow_mut().take_ok().is_none(), "Set must not accept the dialog, bare = {bare}");
        // The click takes the first frame. Rerun the frame that receives the held keys too.
        discard.set(true);
        fixture.frame(Vec::new());
        assert!(fixture.passes() > 1);
        assert!(dialog.borrow_mut().take_ok().is_none(), "the edit must not press OK, bare = {bare}");
        assert_eq!(dialog.borrow_mut().result().stops, [stop(100.0, TabAlign::Left, TabLeader::None)]);
        fixture.frame(vec![key_release(Key::A, Modifiers::COMMAND), key_release(Key::Enter, Modifiers::NONE)]).idle(3);
        assert!(dialog.borrow_mut().take_ok().is_none());
        fixture.key(Key::Enter, Modifiers::NONE);
        assert!(dialog.borrow_mut().take_ok().is_some(), "a fresh Enter accepts, bare = {bare}");
    }
}

#[trial]
fn typing_the_suggested_position_keeps_it_when_the_interval_changes() {
    for typed in [true, false] {
        let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).bare(true));
        press(&mut fixture, "Tab stop position:");
        if typed {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("36");
        }
        press(&mut fixture, "Default tab stops:");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("72").key(Key::Enter, Modifiers::NONE);
        press(&mut fixture, "Set");
        let answer = dialog.borrow_mut().result();
        assert_eq!(answer.default_interval, 72.0);
        assert_eq!(answer.stops[0].position, if typed { 36.0 } else { 72.0 });
    }
}

#[trial]
fn both_position_inputs_respect_the_basic_rulers_lower_limit() {
    use craft_text::ui::tabs_dialog::TabStopsParts;
    for parts in [TabStopsParts::Basic, TabStopsParts::All] {
        let mut dialog = TabStopsDialog::new(Vec::new(), 36.0).parts(parts);
        dialog.set_at(-36.0);
        let expected = if matches!(parts, TabStopsParts::Basic) { 0.0 } else { -36.0 };
        assert_eq!(dialog.result().stops[0].position, expected);
        let (mut fixture, dialog, _) = shown(TabStopsDialog::new(Vec::new(), 36.0).parts(parts).bare(true));
        press(&mut fixture, "Tab stop position:");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("-36").key(Key::Enter, Modifiers::NONE);
        assert_eq!(dialog.borrow_mut().result().stops[0].position, expected);
    }
}

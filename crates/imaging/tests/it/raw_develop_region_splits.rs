//! RAW Develop's three region splits in the control column: each runs in its own range, and a split that is moved
//! pushes its neighbours so that they stay 10 apart, as one edit (photocraft#27255).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::edit_history::Step;
use craft_behavior::{EditEvents, EditHistory};
use craft_host::{AppInfo, Host};
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::ui::raw_develop::RawDevelopPanel;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, vec2};

/// A host whose numbers read as the region `en-US` writes them, so an announced value ("90") does not depend on the
/// machine's own region.
fn host() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// The control column over settings with the region splits `splits`, its Curve section open, and the settings it
/// edits. `record` gets the edit events of each pass, as a host of the column does.
///
/// A trial on it takes over a second in a debug build: each of its passes lays out the whole control column with the
/// curve editor open.
fn panel_recording(
    splits: [f32; 3],
    mut record: impl FnMut(&EditEvents<RawDevelopSettings>) + 'static,
) -> (Fixture, Rc<RefCell<RawDevelopSettings>>) {
    let settings = Rc::new(RefCell::new(RawDevelopSettings { curve_splits: splits, ..Default::default() }));
    let held = Rc::clone(&settings);
    let mut fixture = Fixture::new(move |ui| {
        let shown = RawDevelopPanel::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
        record(&shown.edit.events);
    });
    // A pointer reaches only a row it sees. The room is about twice as high as the column is with the Light and the
    // Curve section open, so the split rows stay in view when the Curve section above them grows.
    fixture.host(host()).room(vec2(420.0, 2600.0)).settle();
    let tree = fixture.tree();
    let section = fixture.by_role(Role::BUTTON).into_iter().find(|part| tree.name_of(part.node) == Some("Curve")).expect("the Curve section");
    fixture.click(&section).settle();
    (fixture, settings)
}

/// [`panel_recording`] for a trial that reads only the settings.
fn panel(splits: [f32; 3]) -> (Fixture, Rc<RefCell<RawDevelopSettings>>) {
    panel_recording(splits, |_| ())
}

/// The slider of the split row named `row`. The row's number field carries the same name, so the lookup is by role.
fn slider(fixture: &Fixture, row: &str) -> Target {
    let tree = fixture.tree();
    let found = fixture.by_role(Role::SLIDER).into_iter().find(|target| tree.name_of(target.node) == Some(row));
    found.unwrap_or_else(|| panic!("no {row} slider"))
}

/// `key` pressed with the focus on the slider of the split row `row`.
fn press(fixture: &mut Fixture, row: &str, key: Key) {
    let slider = slider(fixture, row);
    fixture.access(AccessActionKind::Focus, &slider).key(key, Modifiers::NONE).settle();
}

/// The reference application's handles as storytold/photocraft#27255 measured them: the first one dragged to the
/// right end gives 70 / 80 / 90, the last one dragged to the left end 10 / 20 / 30.
#[trial]
fn a_split_dragged_to_the_end_of_its_range_takes_its_neighbours_along() {
    let (mut fixture, settings) = panel([25.0, 50.0, 75.0]);
    // From the middle of a track by its whole length: past its end.
    let shadow = slider(&fixture, "Shadow Split");
    fixture.drag(&shadow, vec2(shadow.rect.width(), 0.0)).settle();
    assert_eq!(settings.borrow().curve_splits, [70.0, 80.0, 90.0], "the shadow split ends at 70 with the other two pushed ahead of it");

    let highlight = slider(&fixture, "Highlight Split");
    fixture.drag(&highlight, vec2(-highlight.rect.width(), 0.0)).settle();
    assert_eq!(settings.borrow().curve_splits, [10.0, 20.0, 30.0], "the highlight split ends at 30 with the other two pushed ahead of it");
}

#[trial]
fn a_moved_split_changes_a_neighbour_only_as_far_as_ten_apart_needs() {
    let (mut fixture, settings) = panel([25.0, 50.0, 75.0]);
    press(&mut fixture, "Midtone Split", Key::ArrowRight);
    let [shadow, midtone, highlight] = settings.borrow().curve_splits;
    assert!(midtone > 50.0, "the key moves the midtone split: {midtone}");
    assert_eq!([shadow, highlight], [25.0, 75.0], "neighbours more than ten away stay where they are");

    // Home: the low end of the midtone split's range, nearer than ten to the shadow split.
    press(&mut fixture, "Midtone Split", Key::Home);
    let [shadow, midtone, highlight] = settings.borrow().curve_splits;
    assert_eq!(shadow, midtone - 10.0, "the shadow split is pushed to ten below the midtone split, no further");
    assert_eq!(highlight, 75.0, "the highlight split, on the other side, stays");

    press(&mut fixture, "Midtone Split", Key::End);
    let [left, midtone, highlight] = settings.borrow().curve_splits;
    assert_eq!(highlight, midtone + 10.0, "the highlight split is pushed to ten above the midtone split, no further");
    assert_eq!(left, shadow, "the shadow split stays where it was pushed to: it does not follow the midtone split back");
}

/// Settings made before the ranges, in a window of 0 to 100 or by a command, may hold a split outside its range. Its
/// row shows the nearest end of the range; the value itself changes only with its own row or when it is pushed.
#[trial]
fn a_move_leaves_a_split_stored_outside_its_range_as_it_is() {
    let (mut fixture, settings) = panel([5.0, 50.0, 95.0]);
    press(&mut fixture, "Midtone Split", Key::ArrowRight);
    let [shadow, midtone, highlight] = settings.borrow().curve_splits;
    assert!(midtone > 50.0, "the key moves the midtone split: {midtone}");
    assert_eq!([shadow, highlight], [5.0, 95.0], "the two splits outside their ranges are as they were stored");
}

/// A command may store splits that have passed each other: storytold/photocraft#27255 keeps [70, 50, 75] as given.
/// The window keeps them too until a split moves: a key that leaves a split where it is, at the end of its range,
/// pushes nothing.
#[trial]
fn a_split_that_stays_where_it_is_pushes_no_neighbour() {
    let stored = [70.0, 50.0, 75.0];
    let (mut fixture, settings) = panel(stored);
    press(&mut fixture, "Shadow Split", Key::ArrowRight);
    assert_eq!(settings.borrow().curve_splits, stored, "a step past the end of the shadow split's range moves no split");
}

/// A double click is a click and then the reset. A click that set the split where the pointer is would push the
/// neighbours, and the reset would leave them there.
#[trial]
fn a_double_click_on_a_split_row_resets_its_split_and_moves_no_neighbour() {
    let (mut fixture, settings) = panel([40.0, 50.0, 75.0]);
    // On the track near its high end: nearer than ten to where the midtone split is, and past it.
    let shadow = slider(&fixture, "Shadow Split");
    let at = shadow.center() + vec2(shadow.rect.width() * 0.4, 0.0);
    fixture.frame(vec![pointer::moved(at)]);
    for _ in 0..2 {
        fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    }
    fixture.settle();
    assert_eq!(settings.borrow().curve_splits, [25.0, 50.0, 75.0], "the shadow split is at its default and the other two are where they were");
}

/// The texts announced since the last call.
fn announced(fixture: &Fixture) -> Vec<String> {
    take_output(fixture.ctx()).announcements
}

#[trial]
fn a_split_pushed_away_from_the_focus_is_announced_with_its_new_value_when_the_edit_ends() {
    let (mut fixture, settings) = panel([25.0, 50.0, 75.0]);
    let names = |text: &String, row: &str, value: &str| text.contains(row) && text.contains(value);

    // A key is one edit: End takes the midtone split to 80 and pushes the highlight split to 90.
    let midtone = slider(&fixture, "Midtone Split");
    fixture.access(AccessActionKind::Focus, &midtone).settle();
    let _ = announced(&fixture);
    fixture.key(Key::End, Modifiers::NONE).settle();
    let said = announced(&fixture);
    assert!(said.iter().any(|text| names(text, "Highlight Split", "90")), "the pushed split is announced with its value: {said:?}");
    assert!(!said.iter().any(|text| text.contains("Shadow Split")), "a split that kept its value is not: {said:?}");

    // A drag is one edit too: nothing is announced while it runs, and its end announces the values it leaves.
    let highlight = slider(&fixture, "Highlight Split");
    let (from, by) = (highlight.center(), vec2(-highlight.rect.width(), 0.0));
    fixture.drag_hold_at(from, by);
    assert_eq!(settings.borrow().curve_splits, [10.0, 20.0, 30.0], "the drag pushes both other splits");
    let said = announced(&fixture);
    assert!(!said.iter().any(|text| text.contains("Split")), "a running drag announces no split: {said:?}");
    fixture.release_at(from + by).settle();
    let said = announced(&fixture);
    for (row, value) in [("Shadow Split", "10"), ("Midtone Split", "20")] {
        assert!(said.iter().any(|text| names(text, row, value)), "{row} is announced at {value} when the drag ends: {said:?}");
    }
}

/// A split and the neighbours it pushed are one edit: what takes the split back takes the neighbours back too, to
/// exactly what the settings held. The shadow split is stored below its range here, as settings from before the
/// ranges may hold it. The history is the one a host keeps of the column's edit events, as the RAW Develop workspace
/// does.
#[trial]
fn a_split_drag_is_one_edit_that_escape_and_one_undo_take_back_with_the_pushed_neighbours() {
    let start = [5.0, 50.0, 75.0];
    let history = Rc::new(RefCell::new(EditHistory::new(&RawDevelopSettings { curve_splits: start, ..Default::default() })));
    let recorded = Rc::clone(&history);
    let (mut fixture, settings) = panel_recording(start, move |events| events.iter().for_each(|event| recorded.borrow_mut().record(event)));
    let shadow = slider(&fixture, "Shadow Split");
    let (from, by) = (shadow.center(), vec2(shadow.rect.width(), 0.0));

    fixture.drag_hold_at(from, by);
    let [_, midtone, highlight] = settings.borrow().curve_splits;
    assert!(midtone > start[1] && highlight > start[2], "the drag pushes both neighbours: {:?}", settings.borrow().curve_splits);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(settings.borrow().curve_splits, start, "Escape during the drag puts all three splits back");
    fixture.release_at(from + by).settle();
    assert!(!history.borrow().can_undo(), "and the drag it ended is no step of the history");

    fixture.drag_at(from, by).settle();
    let [_, midtone, highlight] = settings.borrow().curve_splits;
    assert!(midtone > start[1] && highlight > start[2], "a finished drag leaves both neighbours pushed: {:?}", settings.borrow().curve_splits);
    assert!(history.borrow_mut().step(&mut settings.borrow_mut(), Step::Undo), "the finished drag is a step of the history");
    assert_eq!(settings.borrow().curve_splits, start, "one undo puts all three splits back");
    assert!(!history.borrow().can_undo(), "and the drag was one step, not more");
}

/// A drag counts from the splits it began with, but not over a change from elsewhere: a key on another split's row,
/// or a command, while the drag runs. The drag goes on from that split's new place, and so does what ends it.
#[trial]
fn a_split_changed_from_elsewhere_during_a_drag_keeps_that_change() {
    let (mut fixture, settings) = panel([25.0, 50.0, 75.0]);
    let shadow = slider(&fixture, "Shadow Split");
    // A short way right of the track's middle: the shadow split comes nearer than ten to the midtone split, and the
    // midtone split it pushes stays more than ten from the highlight split.
    let (from, by) = (shadow.center(), vec2(shadow.rect.width() * 0.15, 0.0));
    fixture.drag_hold_at(from, by);
    let [held, midtone, highlight] = settings.borrow().curve_splits;
    assert!(midtone > 50.0 && highlight == 75.0, "the drag pushes the midtone split alone: {:?}", settings.borrow().curve_splits);

    settings.borrow_mut().curve_splits[2] = 85.0;
    fixture.frame(vec![pointer::moved(from + by * 1.4)]);
    let [shadow_now, midtone, highlight] = settings.borrow().curve_splits;
    assert!(shadow_now > held, "the drag goes on: the shadow split moves from {held} to {shadow_now}");
    assert_eq!(highlight, 85.0, "the next step of the drag keeps the highlight split where it was put meanwhile");
    assert_eq!(midtone, shadow_now + 10.0, "and still pushes the midtone split");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(settings.borrow().curve_splits, [25.0, 50.0, 85.0], "Escape takes back the drag and what it pushed, not the change from elsewhere");
    fixture.release_at(from + by * 1.4).settle();
}

//! An edit that writes a state the component shows in another form: what each value sets, and what a cancel puts back.

use craft_behavior::{Applied, CancelReason, EditEvent, EditEvents, GestureId, Mixed, newer_or_start};
use craft_ui::contract::{EditResponse, apply_edit};
use craft_ui::testing::{Fixture, trial};
use egui::Id;
use std::cell::RefCell;
use std::rc::Rc;

/// A chosen name and the size that the name sets. The user can also set the size alone.
type State = (u32, u32);

/// The state at the start: its size is not the one that its name sets.
const START: State = (1, 7);

/// One pass: the state that the app sets before it, and the events of the component.
type Pass = (Option<State>, Vec<EditEvent<u32>>);

fn begin(n: u64, name: u32) -> EditEvent<u32> {
    EditEvent::begin(GestureId::new(n), Mixed::Same(name), "Name".into(), None)
}

fn update(name: u32) -> EditEvent<u32> {
    EditEvent::update(GestureId::new(1), name)
}

fn commit(name: u32) -> EditEvent<u32> {
    EditEvent::commit(GestureId::new(1), Mixed::Same(1), name)
}

fn cancel(reason: CancelReason, before: Option<Mixed<u32>>) -> EditEvent<u32> {
    EditEvent::cancel(GestureId::new(1), reason, before)
}

/// The value to store after a pass is the one of its last event that decides it. A cancel to a mixed value takes back a
/// value set before it in the pass, and a cancel after a change by the app leaves that value.
#[trial]
fn the_landed_value_of_a_pass_follows_its_last_cancel() {
    let set = || EditEvent::set(Mixed::Mixed, 5, "Name".into(), None);
    let cases = [
        ("a cancel to a mixed value", vec![begin(1, 1), set(), cancel(CancelReason::Escape, Some(Mixed::Mixed))], None),
        ("a cancel after a change by the app", vec![begin(1, 1), set(), cancel(CancelReason::HostChanged, None)], Some(5)),
        ("a cancel after a change by the app alone", vec![begin(1, 1), cancel(CancelReason::HostChanged, None)], None),
        ("a cancel to a value", vec![begin(1, 1), set(), cancel(CancelReason::Escape, Some(Mixed::Same(1)))], Some(1)),
        ("a value set after the cancel", vec![begin(1, 1), cancel(CancelReason::Escape, Some(Mixed::Mixed)), set()], Some(5)),
        ("a begin alone", vec![begin(1, 1)], None),
    ];
    for (case, events, landed) in cases {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let response = ui.allocate_response(egui::vec2(20.0, 20.0), egui::Sense::hover());
            let edit = EditResponse::lifted(response, events.iter().cloned().collect::<EditEvents<u32>>(), None);
            log.borrow_mut().push(edit.landed().copied());
        });
        fixture.settle();
        assert_eq!(seen.borrow().last(), Some(&landed), "{case}");
    }
}

/// What a cancel puts back of a state from before the edit, the state that the edit left and the current one.
type Merged = fn(&State, &State, &State) -> State;

/// Runs `passes` over [`START`], one in a frame with an idle frame after each. Returns the state they leave and what the
/// last of them reported.
fn run(passes: Vec<Pass>, merged: Merged) -> (State, Applied) {
    let state = Rc::new(RefCell::new((START, Applied::Unchanged)));
    let queued = Rc::new(RefCell::new(None::<Pass>));
    let (shown, next) = (state.clone(), queued.clone());
    let mut fixture = Fixture::new(move |ui| {
        let Some((set, events)) = next.borrow_mut().take() else { return };
        let mut held = shown.borrow_mut();
        let (state, applied) = &mut *held;
        if let Some(set) = set {
            *state = set;
        }
        let events: EditEvents<u32> = events.into_iter().collect();
        *applied = apply_edit(ui.ctx(), Id::unique("name"), &events, state, merged, |state, name| *state = (*name, name * 10));
    });
    for pass in passes {
        *queued.borrow_mut() = Some(pass);
        fixture.idle(2);
        assert!(queued.borrow().is_none(), "the pass ran");
    }
    *state.borrow()
}

#[trial]
fn a_cancel_puts_back_the_whole_state_from_before_the_edit() {
    let escape = || cancel(CancelReason::Escape, Some(Mixed::Same(1)));
    let moved = || cancel(CancelReason::HostChanged, None);
    let cases: Vec<(&str, Vec<Pass>, State, Applied)> = vec![
        ("an update sets both fields", vec![(None, vec![begin(1, 1)]), (None, vec![update(2)])], (2, 20), Applied::Changed),
        ("Escape", vec![(None, vec![begin(1, 1), update(2)]), (None, vec![update(3)]), (None, vec![escape()])], START, Applied::Restored),
        ("Escape with no update", vec![(None, vec![begin(1, 1)]), (None, vec![escape()])], START, Applied::Unchanged),
        (
            "Escape over a mixed value",
            vec![(None, vec![begin(1, 1), update(2)]), (None, vec![cancel(CancelReason::Escape, Some(Mixed::Mixed))])],
            START,
            Applied::Restored,
        ),
        ("a commit", vec![(None, vec![begin(1, 1), update(2)]), (None, vec![commit(3)])], (3, 30), Applied::Changed),
        ("a set in one step", vec![(None, vec![EditEvent::set(Mixed::Same(1), 4, "Name".into(), None)])], (4, 40), Applied::Changed),
        (
            "the app changes the state and the cancel has no value from before",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((5, 5)), vec![moved()])],
            (5, 5),
            Applied::Unchanged,
        ),
        (
            "the app changes the state and Escape has the value from before",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((5, 5)), vec![escape()])],
            (5, 5),
            Applied::Unchanged,
        ),
        (
            "the app changes the size alone and Escape has the value from before",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((2, 5)), vec![escape()])],
            (2, 5),
            Applied::Unchanged,
        ),
        (
            "the app changes the state between two updates",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((5, 5)), vec![update(3)]), (None, vec![escape()])],
            (5, 5),
            Applied::Restored,
        ),
        (
            "an app that applies only commits",
            vec![(None, vec![begin(1, 1), update(2)]), (Some(START), vec![update(3)]), (Some(START), vec![escape()])],
            START,
            Applied::Unchanged,
        ),
        (
            "a second gesture after a commit in the same pass",
            vec![
                (None, vec![begin(1, 1), update(2)]),
                (None, vec![commit(2), begin(2, 2), update(3)]),
                (None, vec![EditEvent::cancel(GestureId::new(2), CancelReason::Escape, Some(Mixed::Same(2)))]),
            ],
            (2, 20),
            Applied::Restored,
        ),
        (
            "a cancel of the first gesture while a second one runs",
            vec![(None, vec![begin(1, 1), update(2)]), (None, vec![commit(2), begin(2, 2), update(3)]), (None, vec![escape()])],
            (3, 30),
            Applied::Unchanged,
        ),
        (
            "a commit of the first gesture while a second one runs",
            vec![(None, vec![begin(1, 1), update(2)]), (None, vec![commit(2), begin(2, 2), update(3)]), (None, vec![commit(4)])],
            (3, 30),
            Applied::Unchanged,
        ),
        (
            "a cancel of the first gesture after the app changed the state during the second one",
            vec![(None, vec![begin(1, 1), commit(2), begin(2, 2), update(3)]), (Some((5, 5)), vec![escape()])],
            (5, 5),
            Applied::Unchanged,
        ),
        (
            "a set in one step during the gesture, then Escape",
            vec![(None, vec![begin(1, 1), update(2)]), (None, vec![EditEvent::set(Mixed::Same(2), 4, "Name".into(), None)]), (None, vec![escape()])],
            START,
            Applied::Restored,
        ),
    ];
    for (case, passes, state, applied) in cases {
        assert_eq!(run(passes, newer_or_start), (state, applied), "{case}");
    }
}

/// With a state whose values come back on their own, a cancel keeps the value that the app changed and puts the other one
/// back.
#[trial]
fn a_cancel_keeps_the_value_that_the_app_changed_and_puts_the_other_back() {
    let each: Merged = |start, left, now| (newer_or_start(&start.0, &left.0, &now.0), newer_or_start(&start.1, &left.1, &now.1));
    let escape = || cancel(CancelReason::Escape, Some(Mixed::Same(1)));
    let cases: Vec<(&str, Vec<Pass>, State)> = vec![
        ("no change by the app", vec![(None, vec![begin(1, 1), update(2)]), (None, vec![escape()])], START),
        ("the size", vec![(None, vec![begin(1, 1), update(2)]), (Some((2, 5)), vec![escape()])], (1, 5)),
        (
            "the size before another update",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((2, 5)), vec![update(3)]), (None, vec![escape()])],
            (1, 5),
        ),
        ("the name", vec![(None, vec![begin(1, 1), update(2)]), (Some((5, 20)), vec![escape()])], (5, 7)),
        (
            "the size, and then the one that the edit had left",
            vec![(None, vec![begin(1, 1), update(2)]), (Some((2, 5)), vec![]), (Some((2, 20)), vec![]), (None, vec![escape()])],
            (1, 20),
        ),
    ];
    for (case, passes, state) in cases {
        assert_eq!(run(passes, each), (state, Applied::Restored), "{case}");
    }
}

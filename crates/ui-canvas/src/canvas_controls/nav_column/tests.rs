//! The trial of `NavColumn`: a press anywhere on the column stays off the canvas's tool, and a drag on a button reports
//! its phases from each pass's own input.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

// The trials compile only with the suite (`#[trial]` is gated on it), so the names only they use are imported under
// the same gate: a `testing` build without the suite has no use for them.
use super::NavDrag;
#[cfg(any(test, feature = "suite"))]
use super::{NavColumn, NavColumnButton};
#[cfg(any(test, feature = "suite"))]
use crate::canvas::testing::tool_fixture::ToolFixture;
#[cfg(any(test, feature = "suite"))]
use crate::canvas::tool_pass;
use crate::canvas::{CanvasTool, ToolAction, ToolContext, ToolPath, ToolPointer};
#[cfg(any(test, feature = "suite"))]
use crate::contract::Show as _;
use crate::primitives::Draw;
#[cfg(any(test, feature = "suite"))]
use crate::testing::pointer::{middle, moved, press, release, secondary};
use crate::testing::{Fixture, Target, trial};
use craft_behavior::{CancelReason, GesturePhase, PointerButton};
#[cfg(any(test, feature = "suite"))]
use craft_behavior::{IconId, Proposal};
use craft_keymap::Mods;
use egui::Vec2;
#[cfg(any(test, feature = "suite"))]
use egui::{Key, Modifiers, Pos2, Rect};
#[cfg(any(test, feature = "suite"))]
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

/// The column's distance from the canvas's top and end edges, in points.
const INSET: f32 = 16.0;

/// A tool that only counts the presses that reach it, of every button: one that takes the secondary button (a 3D
/// view's right-drag orbit) would act on a secondary press the column let through.
#[derive(Default)]
struct Recorder {
    presses: usize,
}

impl CanvasTool for Recorder {
    fn takes(&self, _: PointerButton, _: Mods) -> bool {
        true
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the trial's tool only counts the presses that reach it")
    }
}

/// The drags the column reported, each with the index of the pass of its frame that reported it.
type Seen = Rc<RefCell<Vec<(usize, NavDrag)>>>;

fn node(fixture: &Fixture, name: &str) -> Target {
    fixture.by_label(name).unwrap_or_else(|| panic!("the column reports a {name} button"))
}

fn phases(seen: &[(usize, NavDrag)]) -> Vec<GesturePhase> {
    seen.iter().map(|(_, drag)| drag.phase).collect()
}

/// The movement the `Begin` and `Update`s of `seen` carry, summed.
fn travel(seen: &[(usize, NavDrag)]) -> Vec2 {
    seen.iter()
        .filter(|(_, drag)| matches!(drag.phase, GesturePhase::Begin | GesturePhase::Update))
        .map(|(_, drag)| drag.delta)
        .fold(Vec2::ZERO, |sum, delta| sum + delta)
}

/// Clicks and a drag at `gap`, between two buttons, and clicks at `padding`, with the primary and secondary buttons.
#[cfg(any(test, feature = "suite"))]
fn press_off_the_buttons(shown: &mut ToolFixture<Recorder>, gap: Pos2, padding: Pos2) {
    for at in [gap, padding] {
        shown.fixture().frame(vec![moved(at)]).frame(vec![press(at)]).frame(vec![release(at)]).idle(1);
    }
    shown.fixture().frame(vec![moved(gap)]).frame(vec![press(gap)]).frame(vec![moved(gap + Vec2::new(0.0, 40.0))]);
    shown.fixture().frame(vec![release(gap + Vec2::new(0.0, 40.0))]).idle(1);
    for at in [gap, padding] {
        shown.fixture().frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(1);
    }
}

/// The drag's phases run Begin once, then Updates, then Commit.
#[cfg(any(test, feature = "suite"))]
fn assert_begin_updates_commit(drag: &[(usize, NavDrag)]) {
    let order = phases(drag);
    assert_eq!(order.first(), Some(&GesturePhase::Begin), "the drag begins first: {order:?}");
    assert_eq!(order.last(), Some(&GesturePhase::Commit), "the drag commits last: {order:?}");
    assert_eq!(order.iter().filter(|phase| **phase == GesturePhase::Begin).count(), 1, "the drag begins once: {order:?}");
    assert!(order[1..order.len() - 1].iter().all(|phase| *phase == GesturePhase::Update), "updates run between: {order:?}");
}

/// A primary click, a secondary click, and secondary and middle drags of 40 points down, all from `start`.
#[cfg(any(test, feature = "suite"))]
fn click_and_side_drags(shown: &mut ToolFixture<Recorder>, start: Pos2) {
    shown.fixture().frame(vec![moved(start)]).frame(vec![press(start)]).frame(vec![release(start)]).idle(1);
    shown.fixture().frame(vec![secondary(start, true)]).frame(vec![secondary(start, false)]).idle(1);
    shown.fixture().frame(vec![moved(start)]).frame(vec![secondary(start, true)]).frame(vec![moved(start + Vec2::new(0.0, 40.0))]);
    shown.fixture().frame(vec![secondary(start + Vec2::new(0.0, 40.0), false)]).idle(1);
    shown.fixture().frame(vec![moved(start)]).frame(vec![middle(start, true)]).frame(vec![moved(start + Vec2::new(0.0, 40.0))]);
    shown.fixture().frame(vec![middle(start + Vec2::new(0.0, 40.0), false)]).idle(1);
}

#[trial]
fn a_press_anywhere_in_the_column_reaches_no_tool_and_a_drag_reports_its_phases() {
    let seen = Seen::default();
    let column = Rc::new(Cell::new(Rect::NOTHING));
    let rerun = Rc::new(Cell::new(false));
    let (shown_seen, shown_column, shown_rerun) = (Rc::clone(&seen), Rc::clone(&column), Rc::clone(&rerun));
    let buttons = vec![
        NavColumnButton::new(IconId::new("rotate_cw"), "Orbit"),
        NavColumnButton::new(IconId::new("hand"), "Pan"),
        NavColumnButton::new(IconId::new("zoom_in"), "Zoom"),
    ];
    let mut shown = ToolFixture::with_body("Viewport", Recorder::default(), move |ui, body| {
        // The body runs once to measure and once to draw; only the drawing run shows the column for real.
        let drawn = tool_pass(&body.env).is_some();
        let mut nav = NavColumn::new("Navigation", buttons.as_slice());
        let size = nav.measure_in(ui, Proposal::Ideal);
        let at = Rect::from_min_size(Pos2::new(body.rect.right() - INSET - size.x, body.rect.top() + INSET), size);
        let output = nav.show_at(ui, at);
        if !drawn {
            return;
        }
        shown_column.set(at);
        let pass = ui.ctx().current_pass_index();
        if let Some(drag) = output.drag {
            shown_seen.borrow_mut().push((pass, drag));
        }
        if shown_rerun.get() && pass == 0 {
            ui.ctx().request_discard("the trial runs the frame's pass twice");
        }
    });
    let take = || std::mem::take(&mut *seen.borrow_mut());
    shown.fixture().idle(2);
    let (orbit, pan) = (node(shown.fixture(), "Orbit").rect, node(shown.fixture(), "Pan").rect);
    let area = column.get();
    assert!(pan.top() > orbit.bottom(), "a gap stands between the buttons: {orbit:?} {pan:?}");
    assert!(orbit.top() > area.top(), "padding stands above the first button: {area:?} {orbit:?}");

    // The recording tool counts a press away from the column, so its silence below means something.
    let away = shown.canvas().rect.left_bottom() + Vec2::new(INSET, -INSET);
    shown.fixture().frame(vec![moved(away)]).frame(vec![press(away)]).frame(vec![release(away)]).idle(1);
    assert_eq!(shown.tool().presses, 1, "a press away from the column reaches the tool");
    shown.fixture().frame(vec![secondary(away, true)]).frame(vec![secondary(away, false)]).idle(1);
    let reached = shown.tool().presses;
    assert!(reached > 1, "a secondary press away from the column reaches the tool too");
    shown.forget();

    // A click and a drag in the gap between two buttons, and a click in the padding, stay with the column.
    let gap = Pos2::new(orbit.center().x, (orbit.bottom() + pan.top()) / 2.0);
    let padding = Pos2::new(area.center().x, (area.top() + orbit.top()) / 2.0);
    press_off_the_buttons(&mut shown, gap, padding);
    assert_eq!(shown.tool().presses, reached, "no press in the column's gaps or padding reaches the tool");
    assert!(take().is_empty(), "a press off the buttons drags no button");

    // A click on a button, with no drag, reports nothing; neither does a click or a drag with the secondary or middle
    // button, and none of them reaches the tool.
    let start = orbit.center();
    click_and_side_drags(&mut shown, start);
    assert!(take().is_empty(), "a click and a secondary or middle press on a button report no drag");
    assert_eq!(shown.tool().presses, reached, "a secondary or middle press on a button reaches no tool");

    // A drag on a button: Begin where it passes slop, Commit at the release, and the Begin and Updates between add up
    // to the whole travel from the press, so the button turns the view as far as the pointer moved.
    let began = start + Vec2::new(0.0, 20.0);
    let path = [began, start + Vec2::new(0.0, 35.0), start + Vec2::new(6.0, 60.0)];
    shown.fixture().frame(vec![moved(start)]).frame(vec![press(start)]);
    for at in path {
        shown.fixture().frame(vec![moved(at)]);
    }
    shown.fixture().frame(vec![release(path[2])]).idle(1);
    let drag = take();
    assert_begin_updates_commit(&drag);
    assert!(drag.iter().all(|(_, drag)| drag.button == 0), "every phase names the pressed button: {drag:?}");
    let begin = drag.first().map_or(Vec2::ZERO, |(_, drag)| drag.delta);
    assert!((begin - (began - start)).length() < 0.5, "the Begin carries the movement past slop: {begin:?} {:?}", began - start);
    assert!((travel(&drag) - (path[2] - start)).length() < 0.5, "the drag adds up to the travel from the press: {:?} {drag:?}", path[2] - start);
    assert_eq!(shown.tool().presses, reached, "a drag on a button never reaches the tool");
    assert!(shown.gestures().is_empty(), "the tool runs no gesture: {:?}", shown.gestures());

    // A button held still reports nothing; Escape cancels the drag once, and nothing follows it.
    let start = pan.center();
    shown.fixture().frame(vec![moved(start)]).frame(vec![press(start)]).frame(vec![moved(start + Vec2::new(0.0, 20.0))]);
    assert_eq!(phases(&take()), vec![GesturePhase::Begin], "passing slop begins the drag");
    shown.fixture().idle(3);
    assert!(take().is_empty(), "a held button that does not move reports nothing");
    shown.fixture().key(Key::Escape, Modifiers::NONE);
    shown.fixture().frame(vec![moved(start + Vec2::new(0.0, 50.0))]).frame(vec![release(start + Vec2::new(0.0, 50.0))]).idle(1);
    shown.fixture().key(Key::Escape, Modifiers::NONE);
    let after = take();
    assert_eq!(phases(&after), vec![GesturePhase::Cancel], "Escape cancels the drag once and the release commits nothing: {after:?}");
    assert!(after.iter().all(|(_, drag)| drag.button == 1 && drag.delta == Vec2::ZERO), "the cancel names its button and moves nothing: {after:?}");

    // A frame of two passes: only its first pass has the frame's input, so the drag begins once and moves once.
    let start = orbit.center();
    shown.fixture().frame(vec![moved(start)]).frame(vec![press(start)]);
    rerun.set(true);
    shown.fixture().frame(vec![moved(start + Vec2::new(0.0, 20.0))]);
    assert_eq!(shown.fixture().passes(), 2, "the frame that passes slop runs two passes");
    let begun = take();
    assert_eq!(phases(&begun), vec![GesturePhase::Begin], "the press begins its drag in one pass only: {begun:?}");
    assert_eq!(begun.first().map(|(pass, _)| *pass), Some(0), "the Begin comes from the pass that had the input");
    let step = Vec2::new(0.0, 15.0);
    shown.fixture().frame(vec![moved(start + Vec2::new(0.0, 20.0) + step)]);
    assert_eq!(shown.fixture().passes(), 2, "the moving frame runs two passes");
    let moved_once = take();
    assert!(moved_once.iter().all(|(pass, _)| *pass == 0), "the second pass reports nothing: {moved_once:?}");
    assert!((travel(&moved_once) - step).length() < 0.5, "the frame's movement counts once: {moved_once:?}");
    rerun.set(false);
    shown.fixture().frame(vec![release(start + Vec2::new(0.0, 20.0) + step)]).idle(1);
    assert_eq!(phases(&take()), vec![GesturePhase::Commit], "the release commits");
    assert_eq!(shown.tool().presses, reached, "no press on the column reached the tool");
}

/// The dragged button paints the on look but reports no checked or pressed state, as a drag is no value; and a drag
/// whose button leaves the column's buttons ends with a `Cancel` naming it, so the host's gesture does not stay open.
#[trial]
fn a_dragged_button_reports_no_toggle_and_its_removal_cancels_the_drag() {
    let seen = Seen::default();
    let buttons = Rc::new(RefCell::new(vec![
        NavColumnButton::new(IconId::new("rotate_cw"), "Orbit"),
        NavColumnButton::new(IconId::new("hand"), "Pan"),
        NavColumnButton::new(IconId::new("zoom_in"), "Zoom"),
    ]));
    let (shown_seen, shown_buttons) = (Rc::clone(&seen), Rc::clone(&buttons));
    let mut shown = ToolFixture::with_body("Viewport", Recorder::default(), move |ui, body| {
        let drawn = tool_pass(&body.env).is_some();
        let buttons = shown_buttons.borrow();
        let mut nav = NavColumn::new("Navigation", buttons.as_slice());
        let size = nav.measure_in(ui, Proposal::Ideal);
        let at = Rect::from_min_size(Pos2::new(body.rect.right() - INSET - size.x, body.rect.top() + INSET), size);
        let output = nav.show_at(ui, at);
        if drawn && let Some(drag) = output.drag {
            shown_seen.borrow_mut().push((0, drag));
        }
    });
    let take = || std::mem::take(&mut *seen.borrow_mut());
    shown.fixture().idle(2);
    let zoom = node(shown.fixture(), "Zoom");
    let start = zoom.rect.center();
    shown.fixture().frame(vec![moved(start)]).frame(vec![press(start)]).frame(vec![moved(start + Vec2::new(0.0, 20.0))]);
    assert_eq!(phases(&take()), vec![GesturePhase::Begin], "passing slop begins the drag");
    let dragged = node(shown.fixture(), "Zoom");
    assert_eq!(shown.fixture().tree().toggled_of(dragged.node), None, "the dragged push button reports no toggle state");

    buttons.borrow_mut().pop();
    shown.fixture().frame(vec![moved(start + Vec2::new(0.0, 30.0))]);
    let ended = take();
    assert_eq!(phases(&ended), vec![GesturePhase::Cancel], "the removed button's drag cancels: {ended:?}");
    assert!(ended.iter().all(|(_, drag)| drag.button == 2), "the cancel names the removed button: {ended:?}");
    shown.fixture().frame(vec![release(start + Vec2::new(0.0, 30.0))]).idle(1);
    assert!(take().is_empty(), "the release after the cancel reports nothing");
}

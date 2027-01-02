//! `TransformSession`: results, gestures, undo, presets, the warp phase, the mode menu and the settings.

use craft_behavior::geometry::quad::{BoxState, TransformMode};
use craft_behavior::kurbo::{Point, Rect, Vec2};
use craft_behavior::{Anchor9, CancelReason, EditEvent, GestureId, Mixed};
use craft_draw::ui::transform::{TransformEdit, TransformPreset, TransformRow, TransformSession, TransformWarp};
use craft_ui::testing::trial;
use std::sync::Arc;

fn begin<T>(id: GestureId) -> EditEvent<T> {
    EditEvent::begin(id, Mixed::Mixed, Arc::from(""), None)
}

fn update<T>(id: GestureId, value: T) -> EditEvent<T> {
    EditEvent::update(id, value)
}

fn commit<T>(id: GestureId, value: T) -> EditEvent<T> {
    EditEvent::commit(id, Mixed::Mixed, value)
}

fn set<T>(value: T) -> EditEvent<T> {
    EditEvent::set(Mixed::Mixed, value, Arc::from(""), None)
}

#[derive(Clone, Debug, PartialEq)]
struct Warp(bool);

impl TransformWarp for Warp {
    fn is_identity(&self) -> bool {
        self.0
    }
}

const FRAME: Rect = Rect::new(0.0, 0.0, 200.0, 100.0);

fn session() -> TransformSession<Warp> {
    TransformSession::new(FRAME)
}

/// A document displacement.
fn doc(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn moved(by: Vec2) -> BoxState {
    BoxState::from_rect(FRAME).moved(by)
}

/// A whole drag to `state`, settled.
fn drag(s: &mut TransformSession<Warp>, state: BoxState, now: f64) {
    let id = GestureId::new(1);
    s.apply(TransformEdit::Box(begin(id)), now);
    s.apply(TransformEdit::Box(update(id, state)), now);
    s.apply(TransformEdit::Box(commit(id, state)), now);
    s.settle(now, false);
}

fn nudge(s: &mut TransformSession<Warp>, state: BoxState, now: f64) {
    s.apply(TransformEdit::Box(set(state)), now);
    s.settle(now, false);
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

/// A canceled gesture leaves the box only when the app changed it since. An Undo that ends the gesture, which gives no
/// value from before either, puts back the box that the gesture began on.
#[trial]
fn a_canceled_gesture_keeps_the_box_only_after_a_change_by_the_app() {
    let (start, dragged) = (BoxState::from_rect(FRAME), moved(doc(15.0, 5.0)));
    let cases = [
        (CancelReason::HostChanged, None, dragged),
        (CancelReason::UndoDuringGesture, None, start),
        (CancelReason::Escape, Some(Mixed::Same(start)), start),
    ];
    for (reason, before, left) in cases {
        let case = format!("{reason:?}");
        let (mut s, id) = (session(), GestureId::new(1));
        s.apply(TransformEdit::Box(begin(id)), 0.0);
        s.apply(TransformEdit::Box(update(id, dragged)), 0.1);
        assert_eq!(s.state(), &dragged, "{case}: the drag moves the box");
        s.apply(TransformEdit::Box(EditEvent::cancel(id, reason, before)), 0.2);
        assert_eq!(s.state(), &left, "{case}");
    }
}

/// A row of the fields with the box `state`, as the fields report a typed number.
fn row(state: BoxState) -> TransformRow {
    TransformRow::new(state, 0.0)
}

/// A session in which a width of 400 is being typed, and the gesture of the typing.
fn typing_a_width() -> (TransformSession<Warp>, GestureId) {
    let (mut s, id) = (session(), GestureId::new(1));
    s.apply(TransformEdit::Fields(Box::new(begin(id))), 0.0);
    s.apply(TransformEdit::Fields(Box::new(update(id, row(BoxState::from_rect(FRAME).scaled_about_pivot(2.0, 1.0))))), 0.1);
    assert!((s.quad()[1] - s.quad()[0]).hypot() > 399.0, "the typed width applies");
    (s, id)
}

/// A preset or a reference point that the app sets while a number is typed stays after Escape, and after an Undo that
/// ends the typing. The cancel takes back only the typed number. The Undo then takes back what the app set.
#[trial]
fn a_cancel_keeps_a_preset_or_a_reference_point_set_during_the_typing() {
    let edits: [fn() -> TransformEdit<Warp>; 3] = [
        || TransformEdit::Preset(TransformPreset::Rotate90Clockwise),
        || TransformEdit::Preset(TransformPreset::FlipHorizontal),
        || TransformEdit::Pivot(Anchor9::TopLeft),
    ];
    for edit in edits {
        let case = format!("{:?}", edit());
        let mut alone = session();
        alone.apply(edit(), 0.0);
        let start = BoxState::from_rect(FRAME);
        assert_ne!(alone.state(), &start, "{case}: the edit changes the box");
        for reason in [CancelReason::Escape, CancelReason::UndoDuringGesture] {
            let (mut s, id) = typing_a_width();
            s.apply(edit(), 0.2);
            assert_eq!(s.applied_state(), alone.state(), "{case}, {reason:?}: the box without the typing has the edit");
            let before = (reason == CancelReason::Escape).then(|| Mixed::Same(row(start)));
            s.apply(TransformEdit::Fields(Box::new(EditEvent::cancel(id, reason, before))), 0.3);
            assert_eq!(s.state(), alone.state(), "{case}, {reason:?}: only the typed number is taken back");
            s.settle(0.4, false);
            assert!(s.undo(), "{case}, {reason:?}: the edit is a step of its own");
            assert_eq!(s.state(), &start, "{case}, {reason:?}: Undo takes it back");
            assert!(!s.can_undo(), "{case}, {reason:?}: the typing left no step");
        }
    }
}

/// A preset or a reference point that the app sets while a number is typed stays when the typing goes on and when Enter
/// commits the number. The box is the one that the typed number and then the edit make. Each value of the typing is made
/// from the box it began on, so the edit applies once. Undo takes back the number and the edit together.
#[trial]
fn typing_on_keeps_a_preset_or_a_reference_point_set_during_the_typing() {
    let edits: [fn() -> TransformEdit<Warp>; 3] = [
        || TransformEdit::Preset(TransformPreset::Rotate90Clockwise),
        || TransformEdit::Preset(TransformPreset::FlipHorizontal),
        || TransformEdit::Pivot(Anchor9::TopLeft),
    ];
    let start = BoxState::from_rect(FRAME);
    let typed = |scale: f64| row(start.scaled_about_pivot(scale, 1.0));
    for edit in edits {
        // The width typed first and the edit after it, each once.
        let in_turn = |scale: f64| {
            let mut s = session();
            s.apply(TransformEdit::Fields(Box::new(set(typed(scale)))), 0.0);
            s.apply(edit(), 0.1);
            *s.state()
        };
        let case = format!("{:?}", edit());
        assert_ne!(in_turn(3.0), typed(3.0).state, "{case}: the edit changes the box");

        let (mut s, id) = typing_a_width();
        s.apply(edit(), 0.2);
        assert_eq!(*s.state(), in_turn(2.0), "{case}: the edit applies to the typed box");
        for scale in [2.5, 3.0] {
            s.apply(TransformEdit::Fields(Box::new(update(id, typed(scale)))), 0.3);
            assert_eq!(*s.state(), in_turn(scale), "{case}: the next typed width has the edit");
        }
        s.apply(TransformEdit::Fields(Box::new(commit(id, typed(3.0)))), 0.4);
        assert_eq!(*s.state(), in_turn(3.0), "{case}: so has the committed one");
        s.settle(0.5, false);
        assert!(s.undo(), "{case}: the typing and the edit are a step");
        assert_eq!((*s.state(), s.can_undo()), (start, false), "{case}: one step");

        let (mut s, id) = typing_a_width();
        s.apply(edit(), 0.2);
        s.apply(TransformEdit::Fields(Box::new(update(id, typed(3.0)))), 0.3);
        s.apply(TransformEdit::Fields(Box::new(EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(row(start)))))), 0.4);
        let mut alone = session();
        alone.apply(edit(), 0.0);
        assert_eq!(s.state(), alone.state(), "{case}: Escape after more typing takes back the number alone");
        // The next typing starts afresh.
        let (from, id) = (*s.state(), GestureId::new(2));
        s.apply(TransformEdit::Fields(Box::new(begin(id))), 0.5);
        s.apply(TransformEdit::Fields(Box::new(update(id, row(from.moved(doc(5.0, 0.0)))))), 0.6);
        assert_eq!(*s.state(), from.moved(doc(5.0, 0.0)), "{case}: the edit of the typing before is not made again");
    }
}

/// A reference point picked in the fields while a number is typed stays at its point of the box when the typing goes on,
/// after Enter and after Escape. The fields report the pick as a row with the same corners and another pivot.
#[trial]
fn a_point_picked_in_the_fields_during_the_typing_stays() {
    let start = BoxState::from_rect(FRAME);
    let anchor = Anchor9::TopLeft;
    let start_point = start.point_at(anchor);
    assert_ne!(start_point, start.pivot);

    let pick_during_typing = || {
        let (mut s, id) = typing_a_width();
        let typed = *s.state();
        let picked = row(BoxState::new(typed.quad, typed.point_at(anchor)));
        s.apply(TransformEdit::Fields(Box::new(set(picked))), 0.2);
        (s, id)
    };

    let (mut s, id) = pick_during_typing();
    let updated = start.scaled_about_pivot(2.5, 1.0);
    s.apply(TransformEdit::Fields(Box::new(update(id, row(updated)))), 0.3);
    assert_eq!(s.state().pivot, updated.point_at(anchor));
    let committed = start.scaled_about_pivot(3.0, 1.0);
    s.apply(TransformEdit::Fields(Box::new(commit(id, row(committed)))), 0.4);
    assert_eq!(s.state().quad, committed.quad);
    assert_eq!(s.state().pivot, committed.point_at(anchor));

    let (mut s, id) = pick_during_typing();
    let cancel = EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(row(start))));
    s.apply(TransformEdit::Fields(Box::new(cancel)), 0.3);
    assert_eq!(s.state().quad, start.quad);
    assert_eq!(s.state().pivot, start_point);
}

/// A reference point picked in the fields follows the box changed by a preset in the same pass and stays after Escape cancels typing.
#[trial]
fn a_point_picked_in_the_fields_keeps_a_box_the_app_changed_in_the_same_pass() {
    let anchor = Anchor9::TopLeft;
    let preset = TransformPreset::Rotate90Clockwise;
    let pick_after_preset = |s: &mut TransformSession<Warp>| {
        let typed = *s.state();
        let picked = row(BoxState::new(typed.quad, typed.point_at(anchor)));
        let event = EditEvent::set(Mixed::Same(row(typed)), picked, Arc::from(""), None);
        s.apply(TransformEdit::Preset(preset), 0.2);
        let rotated = *s.state();
        s.apply(TransformEdit::Fields(Box::new(event)), 0.2);
        assert!(s.quad().into_iter().zip(rotated.quad).all(|(actual, expected)| near(actual, expected)));
        assert!(near(s.state().pivot, rotated.point_at(anchor)));
    };

    let (mut s, id) = typing_a_width();
    pick_after_preset(&mut s);
    let start = BoxState::from_rect(FRAME);
    let cancel = EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(row(start))));
    s.apply(TransformEdit::Fields(Box::new(cancel)), 0.3);
    let (_, _, angle) = preset.scale_and_turn();
    let rotated = start.turned_about_pivot(angle);
    assert!(s.quad().into_iter().zip(rotated.quad).all(|(actual, expected)| near(actual, expected)));
    assert!(near(s.state().pivot, rotated.point_at(anchor)));

    pick_after_preset(&mut session());
}

/// A warp that the app sets while a number is typed ends the typing: the box under the warp stays as it is, a cancel of
/// the typing takes nothing back, and Undo works.
#[trial]
fn a_warp_set_during_the_typing_ends_it() {
    let (mut s, id) = typing_a_width();
    let typed = *s.state();
    s.apply(TransformEdit::Warp(Warp(false)), 0.2);
    assert!(!s.dragging(), "the typing has ended");
    s.apply(TransformEdit::Fields(Box::new(EditEvent::cancel(id, CancelReason::Removed, None))), 0.3);
    assert_eq!((s.warp(), s.state()), (Some(&Warp(false)), &typed), "the warp and its box stay");
    s.settle(0.4, false);
    assert!(s.undo(), "the warp and the typed width are a step");
    assert_eq!((s.warp(), s.state()), (None, &BoxState::from_rect(FRAME)));
}

// A new session has no result and commits as CloseUntouched; a moved box gives Apply with the
// frame, the box and the interpolation; a mode or interpolation change alone stays untouched.

// Discard during a running gesture puts back the box the gesture began on.

#[trial]
fn applied_box_advances_only_when_a_gesture_finishes() {
    let mut s = session();
    let start = *s.state();
    let first = moved(doc(15.0, 5.0));
    let second = moved(doc(30.0, 15.0));
    let first_drag = GestureId::new(1);
    let second_drag = GestureId::new(2);

    s.apply(TransformEdit::Box(begin(first_drag)), 0.0);
    s.apply(TransformEdit::Box(update(first_drag, first)), 0.1);
    assert_eq!(s.state(), &first);
    assert_eq!(s.applied_state(), &start);
    s.apply(TransformEdit::Box(commit(first_drag, first)), 0.2);
    assert_eq!(s.applied_state(), &first);

    // The caller has not settled history. The applied box still follows the actual drag boundary.
    s.apply(TransformEdit::Box(begin(second_drag)), 0.3);
    s.apply(TransformEdit::Box(update(second_drag, second)), 0.4);
    assert_eq!(s.state(), &second);
    assert_eq!(s.applied_state(), &first);
    s.discard();
    assert_eq!(s.state(), &first);
    assert_eq!(s.applied_state(), &first);

    s.apply(TransformEdit::Box(set(second)), 0.5);
    assert_eq!(s.applied_state(), &second);
}

// WarpRequested answers NeedWarp with the current frame and box; Warp(w) enters the Warp phase;
// one undo goes back to the Box phase with the box as it was.

// LeaveWarp drops the warp and returns to the Box phase with the box unchanged.

// The menu lists Free Transform, Scale, Rotate, Skew, Distort, Perspective, Warp, separator, the
// three rotations, separator, the two flips; the current mode is checked; Distort and Perspective
// are disabled when the content refuses distort; every pick applies as its edit.

// ReferencePoint(false) keeps the pivot where it is: a later preset and the box rules still turn
// and scale about it.

// `box_rules` with `legacy` gives ScaleRule::Free, without it Proportional; the aspect link and
// the session's mode and allow carry over; the rotate step is 15.

// Two nudges within the pause share one step; a drag between them breaks the run; with no pause
// every nudge is its own step.
#[trial]
fn nudges_within_the_pause_fold_into_one_step() {
    let step = |dx: f64| moved(doc(dx, 0.0));
    let steps = |s: &mut TransformSession<Warp>| {
        let mut n = 0;
        while s.undo() {
            n += 1;
        }
        n
    };

    let mut folded = session().nudge_pause(Some(1.0));
    nudge(&mut folded, step(1.0), 0.0);
    nudge(&mut folded, step(2.0), 0.5);
    folded.settle(5.0, false);
    assert_eq!(steps(&mut folded), 1);

    let mut broken = session().nudge_pause(Some(1.0));
    nudge(&mut broken, step(1.0), 0.0);
    drag(&mut broken, step(30.0), 0.2);
    nudge(&mut broken, step(31.0), 0.4);
    broken.settle(5.0, false);
    assert_eq!(steps(&mut broken), 3);

    let mut plain = session();
    nudge(&mut plain, step(1.0), 0.0);
    nudge(&mut plain, step(2.0), 0.1);
    assert_eq!(steps(&mut plain), 2);
}

// Undo or Redo inside the nudge pause ends the run first: the nudges are a step of their own, which drops what was
// undone before them.
#[trial]
fn undo_or_redo_inside_the_nudge_pause_keeps_the_nudges_as_their_own_step() {
    let at = |s: &TransformSession<Warp>| s.quad()[0];
    let mut s = session().nudge_pause(Some(1.0));
    drag(&mut s, moved(doc(30.0, 0.0)), 0.0);
    drag(&mut s, moved(doc(60.0, 0.0)), 0.1);
    assert!(s.undo());
    nudge(&mut s, moved(doc(31.0, 0.0)), 0.2);
    assert!(!s.redo(), "the nudge dropped the undone drag");
    assert!(near(at(&s), Point::new(31.0, 0.0)), "{:?}", at(&s));
    assert!(s.undo(), "the nudge is a step");
    assert!(near(at(&s), Point::new(30.0, 0.0)), "{:?}", at(&s));
}

// Between a Box Begin and its Commit, undo and redo return false and change nothing.

// `homography` maps the frame's corners onto the box's corners and its centre into the box; a box
// with three corners on a line gives None.
#[trial]
fn the_homography_maps_the_frame_onto_the_box() {
    let mut s = TransformSession::<()>::new(Rect::new(10.0, 20.0, 210.0, 120.0));
    let target =
        BoxState::new([Point::new(0.0, 0.0), Point::new(300.0, 10.0), Point::new(280.0, 200.0), Point::new(-20.0, 150.0)], Point::new(100.0, 80.0));
    s.apply(TransformEdit::Box(set(target)), 0.0);
    let h = s.homography().expect("a box");
    let corners = [Point::new(10.0, 20.0), Point::new(210.0, 20.0), Point::new(210.0, 120.0), Point::new(10.0, 120.0)];
    for (corner, expected) in corners.into_iter().zip(target.quad) {
        assert!(near(h.apply(corner), expected), "{corner:?}");
    }
    assert!(target.contains(h.apply(Point::new(110.0, 70.0))));

    let line = BoxState::new([Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(20.0, 0.0), Point::new(30.0, 0.0)], Point::ZERO);
    s.apply(TransformEdit::Box(set(line)), 0.0);
    assert!(s.homography().is_none());
}

#[derive(Clone, Debug, PartialEq)]
struct Framed(Rect);

impl TransformWarp for Framed {
    fn is_identity(&self) -> bool {
        false
    }

    fn frame(&self) -> Option<Rect> {
        Some(self.0)
    }
}

/// A warp with its own frame takes the session's frame and box in the step that enters it; leaving the warp, Undo and
/// Redo give the frame and the box back in step with the warp.
#[trial]
fn a_warp_with_its_own_frame_takes_the_frame_and_gives_it_back() {
    let inner = Rect::new(20.0, 10.0, 120.0, 60.0);
    let mut s = TransformSession::<Framed>::new(FRAME);
    s.apply(TransformEdit::Warp(Framed(inner)), 0.0);
    s.settle(0.0, false);
    assert_eq!((s.rect(), s.state().quad), (inner, BoxState::from_rect(inner).quad));
    assert!(!s.is_untouched());
    assert!(s.undo());
    assert_eq!((s.rect(), s.state().quad), (FRAME, BoxState::from_rect(FRAME).quad), "undo restores frame and box with the warp");
    assert!(s.redo());
    assert_eq!(s.rect(), inner);
    s.apply(TransformEdit::LeaveWarp, 1.0);
    assert_eq!((s.rect(), s.state().quad), (FRAME, BoxState::from_rect(FRAME).quad));
}

// The revision moves with every change to what Undo, Redo and the Warp phase report, and stays through a drag's moves
// and the view-like edits, so an app keys its Edit menu on it.
#[trial]
fn the_revision_follows_the_undo_steps_and_the_warp_phase() {
    let mut s = session();
    let start = s.revision();
    let id = GestureId::new(1);
    s.apply(TransformEdit::Box(begin(id)), 0.0);
    s.apply(TransformEdit::Box(update(id, moved(doc(5.0, 0.0)))), 0.0);
    s.apply(TransformEdit::Box(update(id, moved(doc(9.0, 0.0)))), 0.0);
    assert_eq!(s.revision(), start, "a drag's moves record no step");
    s.apply(TransformEdit::Box(commit(id, moved(doc(9.0, 0.0)))), 0.0);
    s.settle(0.0, false);
    let recorded = s.revision();
    assert!(recorded != start && s.can_undo());
    assert!(s.undo());
    let undone = s.revision();
    assert!(undone != recorded && s.can_redo());
    s.apply(TransformEdit::Warp(Warp(false)), 0.0);
    let warped = s.revision();
    assert!(warped != undone && s.warp().is_some());
    s.apply(TransformEdit::Warp(Warp(true)), 0.0);
    assert_eq!(s.revision(), warped, "a warp edit inside the phase opens no phase");
    s.apply(TransformEdit::LeaveWarp, 0.0);
    assert!(s.revision() != warped && s.warp().is_none());
}

#[trial]
fn grouped_presets_settle_as_one_undo_and_redo_across_idle_passes() {
    let mut s = session();
    let start = *s.state();
    let mut ordinary = s.clone();
    for (time, preset) in [(0.0, TransformPreset::Rotate90Clockwise), (2.0, TransformPreset::FlipHorizontal), (4.0, TransformPreset::Rotate180)] {
        let revision = s.revision();
        s.apply_grouped_preset(preset);
        assert!(s.can_undo() && !s.can_redo());
        assert!(s.revision() > revision, "Undo can observe each applied preset before settle");
        s.settle(time, false);
        s.settle(time + 1.0, false);
        ordinary.apply(TransformEdit::Preset(preset), time);
        ordinary.settle(time, false);
        assert_eq!(s.state(), ordinary.state(), "grouping preserves the ordinary geometry");
    }
    let combined = *s.state();
    assert!(ordinary.undo() && ordinary.undo() && ordinary.undo());
    assert!(!ordinary.can_undo(), "ordinary presets still have three steps");
    assert!(s.undo());
    assert_eq!(*s.state(), start);
    assert!(!s.can_undo());
    assert!(s.can_redo() && s.redo());
    assert_eq!(*s.state(), combined);
    assert!(!s.can_redo(), "Redo applies the full run");

    s.apply_grouped_preset(TransformPreset::FlipVertical);
    s.settle(8.0, false);
    assert!(s.undo());
    assert_eq!(*s.state(), combined, "a preset after Redo starts a new run");
    assert!(s.undo());
    assert_eq!(*s.state(), start);

    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    assert!(!s.can_redo(), "a pending run invalidates the old redo branch");
    assert!(!s.redo());
    assert!(s.undo() && s.redo());
    assert!(!s.can_redo(), "the new run is the sole redo step");
}

#[trial]
fn ordinary_preset_typed_drag_and_nudge_each_interrupt_a_grouped_preset_run() {
    let ordinary = |s: &mut TransformSession<Warp>| {
        s.apply(TransformEdit::Preset(TransformPreset::Rotate180), 1.0);
    };
    let typed = |s: &mut TransformSession<Warp>| {
        s.apply(TransformEdit::Fields(Box::new(set(TransformRow::new(s.state().moved(doc(30.0, 10.0)), 4.0)))), 1.0);
    };
    let dragged = |s: &mut TransformSession<Warp>| {
        let state = s.state().moved(doc(25.0, 5.0));
        drag(s, state, 1.0);
    };
    let nudged = |s: &mut TransformSession<Warp>| {
        let state = s.state().moved(doc(1.0, 0.0));
        nudge(s, state, 1.0);
    };
    let edits: [fn(&mut TransformSession<Warp>); 4] = [ordinary, typed, dragged, nudged];
    for interrupt in edits {
        let mut s = session().nudge_pause(Some(0.5));
        let start = s.clone();
        s.apply_grouped_preset(TransformPreset::FlipHorizontal);
        s.settle(0.0, false);
        let first = s.clone();
        interrupt(&mut s);
        let interrupted = s.clone();
        assert_ne!(interrupted.state(), first.state());
        // Apply before the interrupt's next quiet pass, including within the nudge pause.
        s.apply_grouped_preset(TransformPreset::FlipVertical);
        s.settle(1.1, false);
        assert!(s.undo());
        assert_eq!((s.state(), s.skew_v()), (interrupted.state(), interrupted.skew_v()));
        assert!(s.undo());
        assert_eq!((s.state(), s.skew_v()), (first.state(), first.skew_v()));
        assert!(s.undo());
        assert_eq!((s.state(), s.skew_v()), (start.state(), start.skew_v()));
        assert!(!s.can_undo());
    }
}

#[trial]
fn mode_and_warp_close_a_run_and_ignore_grouped_presets_during_warp_or_drag() {
    let mut s = session();
    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    let first = *s.state();
    s.apply(TransformEdit::Mode(TransformMode::Rotate), 1.0);
    s.apply_grouped_preset(TransformPreset::FlipVertical);
    let second = *s.state();

    s.apply(TransformEdit::Warp(Warp(false)), 2.0);
    s.settle(2.0, false);
    let revision = s.revision();
    s.apply_grouped_preset(TransformPreset::Rotate180);
    assert_eq!((s.state(), s.revision()), (&second, revision));
    assert!(s.warp().is_some() && s.undo());
    assert!(s.warp().is_none());
    assert_eq!(*s.state(), second);
    assert!(s.undo());
    assert_eq!(*s.state(), first, "the mode edit separated the runs without adding its own step");
    assert_eq!(s.current_mode(), TransformMode::Rotate);

    let id = GestureId::new(5);
    s.apply(TransformEdit::Box(begin(id)), 3.0);
    let update_state = first.moved(doc(5.0, 0.0));
    s.apply(TransformEdit::Box(update(id, update_state)), 3.1);
    let revision = s.revision();
    s.apply_grouped_preset(TransformPreset::Rotate180);
    assert_eq!((s.state(), s.revision()), (&update_state, revision));
    assert!(!s.undo());
    s.apply(TransformEdit::Box(commit(id, update_state)), 3.2);
    s.settle(3.2, false);
    assert!(s.undo());
    assert_eq!(*s.state(), first);
}

#[trial]
fn a_grouped_preset_run_returning_to_its_start_creates_no_step() {
    let mut s = TransformSession::<()>::new(Rect::new(0.0, 0.0, 128.0, 64.0));
    let start = *s.state();
    s.apply(TransformEdit::Box(set(start.moved(doc(8.0, 0.0)))), 0.0);
    s.settle(0.0, false);
    assert!(s.undo() && s.can_redo());
    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    s.settle(1.0, false);
    assert!(s.can_undo() && !s.can_redo());
    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    s.settle(2.0, false);
    assert_eq!(*s.state(), start);
    assert!(!s.can_undo() && s.can_redo());
    assert!(s.redo());
    assert_eq!(*s.state(), start.moved(doc(8.0, 0.0)));
}

/// The rounding of two flips of a straight line, whose corners then differ from the start's in the last digit, is no
/// change either.
#[trial]
fn a_straight_line_flipped_back_creates_no_step() {
    let mut s = TransformSession::<()>::new(Rect::new(67.2, 229.1, 323.0, 229.1));
    let start = *s.state();
    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    assert_ne!(*s.state(), start, "the flip swaps the ends");
    let flipped = s.state().scaled_about_pivot(-1.0, 1.0);
    assert_ne!(flipped, start, "this line's flips round");
    s.apply_grouped_preset(TransformPreset::FlipHorizontal);
    s.settle(1.0, false);
    assert_eq!(*s.state(), start);
    assert!(s.is_untouched() && !s.can_undo());
}

#[trial]
fn four_grouped_quarter_turns_restore_the_exact_box_and_keep_the_redo_branch() {
    let mut s = TransformSession::<()>::new(Rect::new(0.0, 0.0, 200.0, 100.0));
    let start = *s.state();
    let moved = start.moved(doc(8.0, 0.0));
    s.apply(TransformEdit::Box(set(moved)), 0.0);
    s.settle(0.0, false);
    assert!(s.undo() && s.can_redo());

    for time in [1.0, 2.0, 3.0] {
        s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
        s.settle(time, false);
        assert_ne!(*s.state(), start);
        assert!(s.can_undo() && !s.can_redo());
    }
    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    s.settle(4.0, false);

    assert_eq!(*s.state(), start);
    assert!(!s.can_undo() && s.can_redo());
    assert!(s.redo());
    assert_eq!(*s.state(), moved);
}

#[trial]
fn grouped_turns_restore_a_thin_translated_box_and_preserve_redo() {
    use TransformPreset::{Rotate90Clockwise as Clockwise, Rotate90CounterClockwise as CounterClockwise};

    let frame = Rect::new(0.0, 1e6, 0.001, 1_001_000.0);
    for presets in [[Clockwise; 4], [Clockwise, Clockwise, CounterClockwise, CounterClockwise]] {
        let mut s = TransformSession::<()>::new(frame);
        let start = *s.state();
        let moved = start.moved(doc(8.0, 0.0));
        s.apply(TransformEdit::Box(set(moved)), 0.0);
        s.settle(0.0, false);
        assert!(s.undo() && s.can_redo());

        let [first, second, third, last] = presets;
        for (time, preset) in [(1.0, first), (2.0, second), (3.0, third)] {
            s.apply_grouped_preset(preset);
            s.settle(time, false);
            assert_ne!(*s.state(), start);
            assert!(s.can_undo() && !s.can_redo());
        }
        s.apply_grouped_preset(last);
        s.settle(4.0, false);

        assert_eq!(*s.state(), start, "{presets:?}");
        assert!(!s.can_undo() && s.can_redo());
        assert!(s.redo());
        assert_eq!(*s.state(), moved);
    }
}

#[trial]
fn an_ordinary_edit_and_history_steps_reset_grouped_rotation() {
    let mut s = TransformSession::<()>::new(Rect::new(0.0, 1e6, 0.001, 1_001_000.0));
    let start = *s.state();
    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    let turned = *s.state();

    s.apply(TransformEdit::Mode(TransformMode::Rotate), 1.0);
    s.apply_grouped_preset(TransformPreset::Rotate90CounterClockwise);
    assert_ne!(*s.state(), turned);
    assert!(s.undo());
    assert_eq!(*s.state(), turned);
    assert!(s.undo());
    assert_eq!(*s.state(), start);

    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    assert!(s.undo() && s.redo());
    assert_eq!(*s.state(), turned);
    s.apply_grouped_preset(TransformPreset::Rotate90CounterClockwise);
    assert_ne!(*s.state(), turned);
    assert!(s.undo());
    assert_eq!(*s.state(), turned);
}

#[trial]
fn grouped_quarter_turn_keeps_a_real_change_on_a_small_translated_box() {
    let x = 1e15;
    let mut s = TransformSession::<()>::new(Rect::new(x, 0.0, x + 0.5, 1.0));
    let start = *s.state();
    s.apply_grouped_preset(TransformPreset::Rotate90Clockwise);
    s.settle(1.0, false);

    assert_ne!(*s.state(), start);
    assert!(s.can_undo() && s.undo());
    assert_eq!(*s.state(), start);
}

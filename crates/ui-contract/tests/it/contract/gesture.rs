//! The gesture record a component reads: the value its running gesture began with.

use craft_behavior::{CancelReason, EditEvent, EditPolicy, GestureId, Mixed};
use craft_ui::contract::{Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MemoProps, MemoView, Props as _, Role, Show as _};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::measured_block;
use craft_ui::testing::{Frames, last_pass_runs, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Ui, Vec2};
use std::sync::Arc;

/// What a [`Dragger`] does in one pass.
#[derive(Clone, Copy)]
enum Step {
    Idle,
    CheckParts(bool),
    Begin,
    Propose(u8),
    ProposeNoted(u8, &'static str),
    Commit,
    Cancel,
}

/// A leaf over a `u8` binding that proposes, commits or does nothing as `step` says, and reports its gesture's start.
#[derive(Component)]
struct Dragger<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
    step: Step,
    before: &'a mut Option<Mixed<u8>>,
}

impl Component for Dragger<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: DraggerStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(10.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn parts(&mut self, _: egui::Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        if let Step::CheckParts(running) = self.step {
            assert_eq!(cx.gesture_running(), running, "parts see the gesture left by the previous pass");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        match self.step {
            Step::Idle | Step::CheckParts(_) => {}
            Step::Begin => cx.begin(),
            Step::Propose(to) => cx.propose(to),
            Step::ProposeNoted(to, note) => cx.propose_with(to, note),
            Step::Commit => cx.commit(),
            Step::Cancel => cx.cancel(CancelReason::Escape),
        }
        *self.before = cx.gesture_before();
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// The start a running gesture reads stays the value at its begin while the bound value follows each proposal, and
/// there is none before or after the gesture.
#[trial]
fn a_gesture_reads_the_value_it_began_with_until_it_ends() {
    let mut frames = Frames::new();
    let mut value = 4u8;
    let mut show = |step: Step, value: &mut u8| {
        let mut before = None;
        frames.frame(vec![], |ui| {
            Dragger { common: Common::new(), value: Bind::bound(&mut *value), step, before: &mut before }.id_salt("dragger").show(ui);
        });
        before
    };
    assert_eq!(show(Step::Idle, &mut value), None, "no gesture yet");
    assert_eq!(show(Step::Propose(5), &mut value), Some(Mixed::Same(4)), "the begin pass reads the value at the press");
    assert_eq!(show(Step::Propose(9), &mut value), Some(Mixed::Same(4)), "an update reads the same start");
    assert_eq!(value, 9, "the binding follows the proposals");
    assert_eq!(show(Step::Idle, &mut value), Some(Mixed::Same(4)), "a pass with no proposal still reads it");
    assert_eq!(show(Step::Commit, &mut value), None, "the pass that commits has none");
    assert_eq!(show(Step::Idle, &mut value), None, "none after the gesture");
}

/// Canceling a running gesture reports the value it began with, shows that value again in the same pass and puts it
/// back in the binding, while a cancel with no gesture running reports nothing.
#[trial]
fn a_canceled_gesture_shows_and_binds_the_value_it_began_with() {
    let mut frames = Frames::new();
    let mut value = 4u8;
    let mut show = |step: Step, value: &mut u8| {
        let mut before = None;
        let mut out = None;
        frames.frame(vec![], |ui| {
            out = Some(Dragger { common: Common::new(), value: Bind::bound(&mut *value), step, before: &mut before }.id_salt("dragger").show(ui));
        });
        out.unwrap()
    };
    show(Step::Propose(5), &mut value);
    show(Step::Propose(9), &mut value);
    assert_eq!(value, 9, "the binding follows the proposals");
    let canceled = show(Step::Cancel, &mut value);
    assert!(
        matches!(canceled.events.last(), Some(EditEvent::Cancel { reason: CancelReason::Escape, before: Some(Mixed::Same(4)), .. })),
        "the cancel carries the value the gesture began with"
    );
    assert_eq!(canceled.shown, Some(Mixed::Same(Arc::new(4))), "the cancel pass shows it");
    assert_eq!(value, 4, "the binding takes it back");
    assert!(show(Step::Cancel, &mut value).events.is_empty(), "a cancel with no gesture reports nothing");
}

/// Shows one [`Dragger`] over `bind` for a frame and returns its events.
fn drag_pass(frames: &mut Frames, step: Step, mut bind: Bind<'_, u8>) -> Vec<EditEvent<u8>> {
    let mut before = None;
    let mut events = Vec::new();
    frames.frame(vec![], |ui| {
        let out = Dragger { common: Common::new(), value: bind.reborrowed(), step, before: &mut before }.id_salt("dragger").show(ui);
        events.extend(out.events.iter().cloned());
    });
    events
}

/// The one event is a host cancel, which carries no value to restore, since the app's own change stands.
fn canceled_by_host(events: &[EditEvent<u8>]) -> bool {
    matches!(events, [EditEvent::Cancel { reason: CancelReason::HostChanged, before: None, .. }])
}

/// A host that changes a written-through field between a single value and a mixed one ends the running gesture and keeps
/// its change, whether or not the gesture had written a value.
#[trial]
fn a_host_change_to_or_from_mixed_cancels_a_write_through_gesture() {
    let through = EditPolicy::WriteThrough;
    for (start, first, policy, host) in [
        (Mixed::Same(4), Step::Propose(5), through, Mixed::Mixed),
        (Mixed::Mixed, Step::Propose(5), through, Mixed::Mixed),
        (Mixed::Same(4), Step::Begin, through, Mixed::Mixed),
        (Mixed::Mixed, Step::Begin, through, Mixed::Same(7)),
        // The proposal was not written yet, so an equal value in the field is the host's.
        (Mixed::Mixed, Step::Propose(5), EditPolicy::OnCommit, Mixed::Same(5)),
    ] {
        let mut frames = Frames::new();
        let mut field = start;
        drag_pass(&mut frames, first, Bind::bound_mixed(&mut field).policy(policy));
        let kept = drag_pass(&mut frames, Step::Idle, Bind::bound_mixed(&mut field).policy(policy));
        assert!(kept.is_empty(), "{start:?}: the gesture runs on while the host changes nothing: {kept:?}");
        field = host;
        let events = drag_pass(&mut frames, Step::Idle, Bind::bound_mixed(&mut field).policy(policy));
        assert!(canceled_by_host(&events), "{start:?} to {host:?}: {events:?}");
        assert_eq!(field, host, "{start:?} to {host:?}: the host's change stands");
    }
}

/// A given binding ends the gesture when the app changes the value between a single and a mixed one, also after it
/// applied a proposal and before the gesture proposed one.
#[trial]
fn a_host_change_to_or_from_mixed_cancels_a_given_gesture() {
    for (start, first, applied, host) in [
        (Mixed::Same(4), Step::Propose(5), Some(Mixed::Same(4)), Mixed::Mixed),
        (Mixed::Mixed, Step::Propose(5), Some(Mixed::Same(5)), Mixed::Mixed),
        (Mixed::Mixed, Step::Propose(5), Some(Mixed::Mixed), Mixed::Same(7)),
        (Mixed::Mixed, Step::Begin, None, Mixed::Same(7)),
    ] {
        let mut frames = Frames::new();
        drag_pass(&mut frames, first, Bind::given(start));
        if let Some(applied) = applied {
            let kept = drag_pass(&mut frames, Step::Idle, Bind::given(applied));
            assert!(kept.is_empty(), "{start:?} then {applied:?}: the gesture runs on: {kept:?}");
        }
        let events = drag_pass(&mut frames, Step::Idle, Bind::given(host));
        assert!(canceled_by_host(&events), "{start:?}, {applied:?}, then {host:?}: {events:?}");
    }
}

/// A mixed value that stays mixed because the app takes only the commit is no host change, for a given binding and for a
/// field written on commit.
#[trial]
fn a_value_that_stays_mixed_until_the_commit_keeps_the_gesture() {
    for given in [true, false] {
        let mut frames = Frames::new();
        let mut field = Mixed::Mixed;
        for step in [Step::Propose(5), Step::Propose(6), Step::Idle, Step::Commit] {
            assert_eq!(field, Mixed::Mixed, "given {given}: nothing is written before the commit");
            let bind = if given { Bind::given(field) } else { Bind::bound_mixed(&mut field).policy(EditPolicy::OnCommit) };
            let events = drag_pass(&mut frames, step, bind);
            assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "given {given}: no cancel: {events:?}");
            if matches!(step, Step::Commit) {
                assert!(
                    matches!(events.as_slice(), [EditEvent::Commit { before: Mixed::Mixed, after: 6, .. }]),
                    "given {given}: the last proposal is committed over the mixed value: {events:?}"
                );
            }
        }
    }
}

/// A gesture that changes nothing is still a gesture: `begin` reports its `Begin`, and its commit carries the value it
/// began with on both sides, so an undo merge can tell it opened no step (L-125) while other readers still see that
/// the user acted.
#[trial]
fn an_unchanged_gesture_begins_and_commits_its_start_value() {
    let mut frames = Frames::new();
    let mut value = 4u8;
    let mut show = |step: Step, value: &mut u8| {
        let mut before = None;
        let mut out = None;
        frames.frame(vec![], |ui| {
            out = Some(Dragger { common: Common::new(), value: Bind::bound(&mut *value), step, before: &mut before }.id_salt("dragger").show(ui));
        });
        out.unwrap().events.iter().cloned().collect::<Vec<EditEvent<u8>>>()
    };
    let began = show(Step::Begin, &mut value);
    assert!(matches!(began.as_slice(), [EditEvent::Begin { before: Mixed::Same(4), .. }]), "begin reports the gesture: {began:?}");
    let ended = show(Step::Commit, &mut value);
    assert!(
        matches!(ended.as_slice(), [EditEvent::Commit { before: Mixed::Same(4), after: 4, .. }]),
        "an unchanged gesture commits its start value on both sides: {ended:?}"
    );
    assert_eq!(value, 4, "the binding keeps its value");
}

/// The note a gesture sets is readable outside the pass while the gesture runs, a refused proposal leaves the last
/// note as it was, and the note goes when the gesture ends.
#[trial]
fn a_gesture_note_is_set_by_accepted_proposals_and_ends_with_the_gesture() {
    let mut frames = Frames::new();
    let mut value = 4u8;
    let mut show = |step: Step, enabled: bool, value: &mut u8| {
        let mut before = None;
        let mut id = None;
        frames.frame(vec![], |ui| {
            id = Some(
                Dragger { common: Common::new(), value: Bind::bound(&mut *value), step, before: &mut before }
                    .enabled(enabled)
                    .id_salt("dragger")
                    .show(ui)
                    .response
                    .id,
            );
        });
        (frames.ctx.clone(), id.unwrap())
    };
    let (ctx, id) = show(Step::ProposeNoted(5, "first"), true, &mut value);
    assert_eq!(craft_ui::runtime::edit::gesture_note::<u8, &'static str>(&ctx, id), Some("first"));
    show(Step::ProposeNoted(6, "refused"), false, &mut value);
    assert_eq!(craft_ui::runtime::edit::gesture_note::<u8, &'static str>(&ctx, id), Some("first"), "a refused proposal sets no note");
    show(Step::ProposeNoted(7, "second"), true, &mut value);
    assert_eq!(craft_ui::runtime::edit::gesture_note::<u8, &'static str>(&ctx, id), Some("second"));
    show(Step::Commit, true, &mut value);
    assert_eq!(craft_ui::runtime::edit::gesture_note::<u8, &'static str>(&ctx, id), None, "no note after the gesture");
}

/// The gestures the app is told have lost their component since the last call.
fn removed(frames: &Frames) -> Vec<GestureId> {
    take_output(&frames.ctx).removed_gestures
}

/// Starts a gesture of the [`Dragger`] over `value` and returns its id.
fn begun(frames: &mut Frames, value: &mut u8) -> GestureId {
    let to = *value + 1;
    let events = drag_pass(frames, Step::Propose(to), Bind::bound(value));
    events.first().and_then(EditEvent::id).expect("the gesture began")
}

/// A component that stops showing while its gesture runs is reported in the first pass without it, and only once: also
/// when its memory goes later. A gesture that ended before its component went is not reported.
#[trial]
fn a_gesture_is_reported_once_in_the_first_pass_without_its_component() {
    let (mut frames, mut value) = (Frames::new(), 4u8);
    let gesture = begun(&mut frames, &mut value);
    drag_pass(&mut frames, Step::Idle, Bind::bound(&mut value));
    assert_eq!(removed(&frames), [], "the component shows");
    frames.frame(vec![], |_| {});
    assert_eq!(removed(&frames), [gesture], "the first pass without the component ends its gesture");
    frames.advance(1.0);
    frames.idle(5, |_| {});
    assert_eq!(removed(&frames), [], "the end of its memory reports nothing more");

    begun(&mut frames, &mut value);
    drag_pass(&mut frames, Step::Commit, Bind::bound(&mut value));
    frames.frame(vec![], |_| {});
    frames.advance(1.0);
    frames.idle(5, |_| {});
    assert_eq!(removed(&frames), [], "a committed gesture is over");
}

/// A component back in the pass after its gesture was reported cancels that gesture, and its next proposal begins
/// another one, which is reported in its turn.
#[trial]
fn a_component_back_after_a_pass_starts_another_gesture() {
    let (mut frames, mut value) = (Frames::new(), 4u8);
    let first = begun(&mut frames, &mut value);
    frames.frame(vec![], |_| {});
    assert_eq!(removed(&frames), [first]);
    let back = drag_pass(&mut frames, Step::Idle, Bind::bound(&mut value));
    assert!(matches!(back.as_slice(), [EditEvent::Cancel { id, reason: CancelReason::Removed, .. }] if *id == first), "{back:?}");
    let second = begun(&mut frames, &mut value);
    assert_ne!(second, first);
    assert_eq!(removed(&frames), [], "the canceled gesture is not reported again");
    frames.frame(vec![], |_| {});
    assert_eq!(removed(&frames), [second]);
}

/// A pass that egui runs again reports nothing for the component it leaves out: the component cancels the gesture
/// itself when the next pass of the frame shows it. A frame whose last pass leaves it out reports it once. The app or a
/// block that changed its size asks for the second pass.
#[trial]
fn a_pass_that_runs_again_reports_no_gesture() {
    for (by_layout, shown_at_last) in [(false, true), (false, false), (true, true), (true, false)] {
        let (mut frames, mut value) = (Frames::new(), 4u8);
        let gesture = begun(&mut frames, &mut value);
        let (mut passes, mut events) = (0, Vec::new());
        frames.frame(vec![], |ui| {
            passes += 1;
            if passes == 1 && by_layout {
                measured_block(ui, "new block", Vec2::splat(20.0));
                assert!(!ui.ctx().will_discard(), "premise: egui learns of the second pass at the end of this one");
            } else if passes == 1 {
                ui.ctx().request_discard("the trial reruns the pass");
            } else if shown_at_last {
                let mut before = None;
                let bind = Bind::bound(&mut value);
                let out = Dragger { common: Common::new(), value: bind, step: Step::Idle, before: &mut before }.id_salt("dragger").show(ui);
                events.extend(out.events.iter().filter_map(EditEvent::id));
            }
        });
        assert!(passes > 1, "premise: the pass ran again");
        if shown_at_last {
            assert_eq!(events, [gesture], "the component cancels its gesture");
            assert_eq!(removed(&frames), [], "so the frame reports none");
        } else {
            assert_eq!(removed(&frames), [gesture], "the last pass left the component out");
        }
    }
}

/// What the memoized view around a [`Dragger`] shows: it proposes `to`, and does nothing at 0.
#[derive(MemoProps)]
struct Viewed<'a> {
    value: Bind<'a, u8>,
    to: u8,
}

fn viewed(props: &mut Viewed<'_>, ui: &mut Ui) {
    let step = if props.to == 0 { Step::Idle } else { Step::Propose(props.to) };
    Dragger { common: Common::new(), value: props.value.reborrowed(), step, before: &mut None }.id_salt("dragger").show(ui);
}

/// A memoized view that comes back after its component's gesture was reported runs instead of replaying, so the
/// component ends that gesture and its next proposal begins another one.
#[trial]
fn a_view_back_after_a_pass_does_not_go_on_with_a_reported_gesture() {
    let (mut frames, mut value) = (Frames::new(), 4u8);
    let mut show = |to: Option<u8>| {
        frames.frame(vec![], |ui| {
            if let Some(to) = to {
                MemoView::new("view", Viewed { value: Bind::bound(&mut value), to }, viewed).show(ui);
            }
        });
        (removed(&frames), last_pass_runs(&frames.ctx).is_empty())
    };
    show(Some(5));
    for _ in 0..5 {
        assert_eq!(show(Some(0)).0, [], "the component shows");
    }
    assert!(show(Some(0)).1, "premise: the view replays while the gesture runs");
    let first = show(None).0;
    assert_eq!(first.len(), 1, "the pass without the view ends the gesture");
    assert_eq!(show(Some(0)), (vec![], false), "the view runs when it is back");
    show(Some(7));
    let second = show(None).0;
    assert_eq!(second.len(), 1, "the proposal began a gesture, which ends with the view");
    assert_ne!(second, first, "the reported gesture did not go on");
}

/// A pass of another window says nothing of a component the main window shows.
#[trial]
fn a_pass_of_another_window_leaves_a_gesture_running() {
    let (mut frames, mut value) = (Frames::new(), 4u8);
    let gesture = begun(&mut frames, &mut value);
    frames.frame_in_viewport(egui::ViewportId::from_hash_of("other window"), vec![], |_| {});
    assert_eq!(removed(&frames), [], "the main window had no pass");
    let update = drag_pass(&mut frames, Step::Propose(7), Bind::bound(&mut value));
    assert!(matches!(update.as_slice(), [EditEvent::Update { id, value: 7, .. }] if *id == gesture), "the gesture goes on: {update:?}");
    frames.frame(vec![], |_| {});
    assert_eq!(removed(&frames), [gesture], "a pass of its own window without it ends it");
}

/// Parts can keep a drag handle present while the gesture runs, even when a pass makes no proposal.
#[trial]
fn parts_see_the_running_gesture_until_commit_or_cancel() {
    let mut frames = Frames::new();
    let mut value = 4u8;
    let mut show = |step| {
        frames.frame(Vec::new(), |ui| {
            let mut before = None;
            Dragger { common: Common::new(), value: Bind::bound(&mut value), step, before: &mut before }.id_salt("drag").show(ui);
        });
    };
    show(Step::CheckParts(false));
    show(Step::Begin);
    show(Step::CheckParts(true));
    show(Step::Propose(7));
    show(Step::CheckParts(true));
    show(Step::Commit);
    show(Step::CheckParts(false));
    show(Step::Propose(9));
    show(Step::CheckParts(true));
    show(Step::Cancel);
    show(Step::CheckParts(false));
}

//! A one-shot change the binding's check refuses: it reaches nothing, and the component shows the value before it again
//! in the same pass.

use craft_behavior::{CancelReason, EditEvent, EditPolicy, GestureId, Mixed, Proposal};
use craft_host::{AppInfo, Host};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Edit, EditResponse, PaintUi, Props as _, Role, Show as _, ShowContainer as _,
    Validity,
};
use craft_ui::runtime::env::Message;
use craft_ui::runtime::memory::SaveKey;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::sync::Arc;

/// The first value the check refuses.
const REFUSED: u8 = 9;
/// The first value the check replaces with [`FIXED`].
const TOO_HIGH: u8 = 6;
const FIXED: u8 = 4;

fn refuse_high(value: &u8) -> Validity<u8> {
    match *value {
        REFUSED.. => Validity::Refuse(Message::new("too high")),
        TOO_HIGH.. => Validity::Fix(FIXED),
        _ => Validity::Ok,
    }
}

/// An edit a test component queues in its update.
#[derive(Clone, Copy)]
enum Op {
    Set(u8),
    Begin,
    Propose(u8),
    Commit,
    Cancel,
    CancelWithoutRestore,
    /// Writes the binding directly, past the component's events; only a [`Setter`] runs it.
    Write(u8),
    /// Writes a cancel back to no value to the binding directly; only a [`Setter`] runs it.
    WriteCancel,
}

/// Queues `ops` on `cx`, in order.
fn apply_ops(cx: &mut impl Edit<Value = u8>, ops: &[Op]) {
    for op in ops {
        match *op {
            Op::Set(to) => cx.set(to),
            Op::Begin => cx.begin(),
            Op::Propose(to) => cx.propose(to),
            Op::Commit => cx.commit(),
            Op::Cancel => cx.cancel(CancelReason::Escape),
            Op::CancelWithoutRestore => cx.cancel(CancelReason::HostChanged),
            Op::Write(_) | Op::WriteCancel => panic!("only a `Setter` writes its binding directly"),
        }
    }
}

/// A leaf over a `u8` binding that runs `ops` in its update and notes the value it paints and the start of its
/// gesture.
#[derive(Component)]
struct Setter<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
    ops: &'a [Op],
    painted: &'a Cell<Option<Option<u8>>>,
    began: &'a Cell<Option<Mixed<u8>>>,
}

impl Component for Setter<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: SetterStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(10.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.began.set(cx.gesture_before());
        for op in self.ops {
            let event = match *op {
                Op::Write(to) => EditEvent::set(Mixed::Mixed, to, "Write".into(), None),
                Op::WriteCancel => EditEvent::cancel(GestureId::new(1), CancelReason::Escape, Some(Mixed::Mixed)),
                _ => {
                    apply_ops(cx, &[*op]);
                    continue;
                }
            };
            self.value.reborrow().write(cx, &event);
        }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.painted.set(Some(cx.value().copied()));
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// What one pass of a [`Setter`] gave: its response, the value it painted and the start of its gesture.
struct Pass {
    out: EditResponse<u8>,
    painted: Option<Option<u8>>,
    began: Option<Mixed<u8>>,
}

fn pass(frames: &mut Frames, bind: impl Fn() -> Bind<'static, u8>, ops: &[Op]) -> Pass {
    let (painted, began) = (Cell::new(None), Cell::new(None));
    let mut out = None;
    frames.frame(vec![], |ui| {
        out = Some(
            Setter { common: Common::new(), value: bind().check(refuse_high), ops, painted: &painted, began: &began }.id_salt("setter").show(ui),
        );
    });
    let Some(out) = out else { panic!("the frame showed the setter") };
    Pass { out, painted: painted.take(), began: began.take() }
}

/// Runs `ops` on a bound value and records what the component reports and paints.
fn bound_pass(frames: &mut Frames, value: &mut u8, ops: &[Op]) -> Pass {
    let mut painted = None;
    let began = Cell::new(None);
    let mut out = None;
    frames.frame(vec![], |ui| {
        let cell = Cell::new(None);
        out = Some(
            Setter { common: Common::new(), value: Bind::bound(value).check(refuse_high), ops, painted: &cell, began: &began }
                .id_salt("setter")
                .show(ui),
        );
        painted = cell.take();
    });
    let Some(out) = out else { panic!("the frame showed the setter") };
    Pass { out, painted, began: began.take() }
}

/// A refused `set` emits no event and leaves the binding alone. Paint and the response show the prior value in the
/// same pass.
#[trial]
fn a_refused_set_shows_the_value_before_it_in_the_same_pass() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let Pass { out, painted, .. } = bound_pass(&mut frames, &mut value, &[Op::Set(REFUSED)]);
    assert!(out.events.is_empty(), "a refused set reaches nothing");
    assert_eq!(value, 1, "the binding keeps its value");
    assert_eq!(painted, Some(Some(1)), "paint shows the value before the refused set");
    assert_eq!(out.shown, Some(Mixed::Same(Arc::new(1))), "the response reports it");
    assert!(matches!(out.validity, Validity::Refuse(_)), "the response reports the refusal of the pass");
    let next = pass(&mut frames, || Bind::given(1u8), &[]);
    assert!(matches!(next.out.validity, Validity::Ok), "the next pass checks the shown value");
}

/// A gesture committed without a proposal after a refused `set` holds the original value and keeps the refusal.
#[trial]
fn a_commit_without_a_proposal_after_a_refused_set_holds_the_original_value() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let committed = bound_pass(&mut frames, &mut value, &[Op::Set(REFUSED), Op::Begin, Op::Commit]);
    assert_eq!(value, 1, "the binding keeps its value");
    assert_eq!(committed.painted, Some(Some(1)), "paint shows the held value");
    assert_eq!(committed.out.shown, Some(Mixed::Same(Arc::new(1))), "the response shows the held value");
    assert!(matches!(committed.out.validity, Validity::Refuse(_)), "the response keeps the set's refusal");
    assert!(!committed.out.events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::Refused, .. })));
    assert_eq!(sets(&committed), vec![(Mixed::Same(1), 1)], "the response reports the unchanged commit");
}

/// A gesture that begins in the pass that refuses the commit of the one before it runs on, from the restored value.
#[trial]
fn a_gesture_begun_after_a_refused_commit_runs_on_without_the_refused_proposal() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    bound_pass(&mut frames, &mut value, &[Op::Begin]);
    bound_pass(&mut frames, &mut value, &[Op::Propose(REFUSED), Op::Commit, Op::Begin]);
    assert_eq!(value, 1, "the refused commit restores the value");
    let next = bound_pass(&mut frames, &mut value, &[]);
    assert_eq!((value, next.painted), (1, Some(Some(1))), "the new gesture shows the restored value");
    let committed = bound_pass(&mut frames, &mut value, &[Op::Propose(3), Op::Commit]);
    assert_eq!(value, 3, "the new gesture commits its own proposal");
    assert!(!committed.out.events.iter().any(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Set { .. })), "no third gesture began");
}

/// A gesture begun before a refused `set`, in the same pass or an earlier one, and committed without a proposal holds the
/// original value and keeps the refusal.
#[trial]
fn a_commit_without_a_proposal_of_a_gesture_begun_before_a_refused_set_keeps_the_refusal() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let same_pass = bound_pass(&mut frames, &mut value, &[Op::Begin, Op::Set(REFUSED), Op::Commit]);
    assert_eq!(value, 1, "the binding keeps its value");
    assert_eq!(same_pass.painted, Some(Some(1)), "paint shows the held value");
    assert!(matches!(same_pass.out.validity, Validity::Refuse(_)), "the unchanged commit keeps the set's refusal");
    let mut frames = Frames::new();
    bound_pass(&mut frames, &mut value, &[Op::Begin]);
    let later_pass = bound_pass(&mut frames, &mut value, &[Op::Set(REFUSED), Op::Commit]);
    assert_eq!(value, 1, "the binding keeps its value");
    assert_eq!(later_pass.painted, Some(Some(1)), "paint shows the held value");
    assert!(matches!(later_pass.out.validity, Validity::Refuse(_)), "the unchanged commit keeps the set's refusal");
}

/// After a refused `set` inside a gesture that is then canceled, a second gesture committed without a proposal changes
/// nothing from the value the cancel restored, so the refusal stays.
#[trial]
fn an_unchanged_commit_after_a_cancel_keeps_the_refusal() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let ops = [Op::Propose(2), Op::Set(REFUSED), Op::Cancel, Op::Begin, Op::Commit];
    let committed = bound_pass(&mut frames, &mut value, &ops);
    assert_eq!(value, 1, "the binding holds the restored value");
    assert_eq!(committed.painted, Some(Some(1)), "paint shows the restored value");
    assert!(matches!(committed.out.validity, Validity::Refuse(_)), "the unchanged commit keeps the set's refusal");
}

/// A commit without a proposal that lands the gesture's start over a value a `set` of the same pass changed replaces
/// the refusal of a later refused `set`.
#[trial]
fn a_commit_that_changes_the_value_after_a_refused_set_clears_the_refusal() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let committed = bound_pass(&mut frames, &mut value, &[Op::Begin, Op::Set(3), Op::Set(REFUSED), Op::Commit]);
    assert_eq!(value, 1, "the commit lands the gesture's start");
    assert_eq!(committed.painted, Some(Some(1)), "paint shows the committed value");
    assert!(matches!(committed.out.validity, Validity::Ok), "the commit changed the value, so its check replaces the refusal");
}

/// A gesture that proposes and commits its start over a value an earlier `set` of the pass changed replaces the refusal of
/// a later refused `set`, whether the proposal comes before or after it.
#[trial]
fn a_proposal_back_to_the_start_that_commits_over_a_changed_value_clears_the_refusal() {
    for ops in [
        &[Op::Begin, Op::Set(3), Op::Set(REFUSED), Op::Propose(1), Op::Commit][..],
        &[Op::Begin, Op::Set(3), Op::Propose(1), Op::Set(REFUSED), Op::Commit],
    ] {
        let mut value = 1u8;
        let bound = bound_pass(&mut Frames::new(), &mut value, ops);
        assert_eq!(value, 1, "the commit lands the gesture's start");
        let given = pass(&mut Frames::new(), || Bind::given(1u8), ops);
        for committed in [bound, given] {
            assert_eq!(committed.painted, Some(Some(1)), "paint shows the committed value");
            assert!(matches!(committed.out.validity, Validity::Ok), "the commit changed the value, so its check replaces the refusal");
        }
    }
}

/// A gesture that proposes the same refused value as the preceding `set` is refused too.
#[trial]
fn a_commit_of_the_same_value_as_a_refused_set_is_refused() {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let refused = bound_pass(&mut frames, &mut value, &[Op::Set(REFUSED), Op::Propose(REFUSED), Op::Commit]);
    assert_eq!(value, 1, "the binding keeps its value");
    assert_eq!(refused.painted, Some(Some(1)), "paint shows the original value");
    assert_eq!(refused.out.shown, Some(Mixed::Same(Arc::new(1))), "the response shows the original value");
    assert_eq!(refused.out.events.committed(), None, "the refused gesture lands no value");
}

/// A body over a `u8` binding that runs `ops` in its update.
#[derive(Component)]
#[component(container)]
struct RefusingBody<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    value: Bind<'a, u8>,
    ops: &'a [Op],
}

impl Component for RefusingBody<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: RefusingBodyStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        apply_ops(cx, self.ops);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

impl Container for RefusingBody<'_> {}

/// A refused `set` on a body measured earlier in the pass leaves the measured value shown, so it asks for no rerun.
#[trial]
fn a_refused_set_does_not_discard_a_pass_that_measured_the_body() {
    let canceled = [Op::Set(REFUSED), Op::Begin, Op::Cancel];
    for (ops, kept) in [(&[Op::Set(REFUSED)][..], false), (&canceled[..], false), (&canceled[..], true)] {
        let mut frames = Frames::new();
        let mut value = 1u8;
        let mut edit_discards = 0;
        frames.frame(vec![], |ui| {
            let rect = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::splat(40.0));
            let bind = if kept { Bind::kept().reset(1) } else { Bind::bound(&mut value) };
            let mut body =
                RefusingBody { common: Common::new(), props: ContainerProps::new(), value: bind.check(refuse_high), ops }.id_salt("refusing_body");
            body.measure_in(ui, Proposal::Size(rect.size()), |_, _| {});
            let out = body.show_at(ui, rect, |_, _| {}).output;
            assert!(matches!(out.validity, Validity::Refuse(_)), "the body reports the refusal");
            edit_discards += ui.ctx().output(|output| {
                output.request_discard_reasons.iter().filter(|cause| &*cause.reason == "craft_ui: an edit changed the value").count()
            });
        });
        assert_eq!(edit_discards, 0, "a refused set leaves the measured value unchanged");
    }
}

/// A gesture from an earlier frame canceled without a restore, then a refused `set`, leave the measured value shown,
/// so they ask for no rerun.
#[trial]
fn a_refused_set_after_a_cancel_that_restores_nothing_keeps_the_measured_pass() {
    assert_measured_pass_kept(Op::Propose(2), Op::CancelWithoutRestore, CancelReason::HostChanged, None);
}

/// A cancel back to the shown value followed by a refused `set` leaves the measured value unchanged.
#[trial]
fn a_refused_set_after_a_cancel_that_restores_the_shown_value_keeps_the_measured_pass() {
    assert_measured_pass_kept(Op::Begin, Op::Cancel, CancelReason::Escape, Some(Mixed::Same(1)));
}

/// Runs `start` in one frame, then `cancel` and a refused `set` in a measured frame, and checks that the cancel
/// reports `expected_reason` and `expected_before` and that the pass asks for no rerun.
fn assert_measured_pass_kept(start: Op, cancel: Op, expected_reason: CancelReason, expected_before: Option<Mixed<u8>>) {
    let mut frames = Frames::new();
    let mut value = 1u8;
    let mut saw_cancel = false;
    let mut edit_discards = 0;
    for (ops, measure) in [(&[start][..], false), (&[cancel, Op::Set(REFUSED)], true)] {
        frames.frame(vec![], |ui| {
            let rect = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::splat(40.0));
            let mut body =
                RefusingBody { common: Common::new(), props: ContainerProps::new(), value: Bind::bound(&mut value).check(refuse_high), ops }
                    .id_salt("refusing_body");
            if measure {
                body.measure_in(ui, Proposal::Size(rect.size()), |_, _| {});
            }
            let out = body.show_at(ui, rect, |_, _| {}).output;
            if measure {
                saw_cancel |= matches!(
                    out.events.iter().next(),
                    Some(EditEvent::Cancel { reason, before, .. }) if *reason == expected_reason && *before == expected_before
                );
                assert!(matches!(out.validity, Validity::Refuse(_)), "the body reports the refusal");
                edit_discards += ui.ctx().output(|output| {
                    output.request_discard_reasons.iter().filter(|cause| &*cause.reason == "craft_ui: an edit changed the value").count()
                });
            }
        });
    }
    assert!(saw_cancel, "the running gesture reports the expected cancel");
    assert_eq!(edit_discards, 0, "the cancel and refused set leave the measured value unchanged");
}

/// A given value the app applies itself: a refused `set` paints the given value in the same pass.
#[trial]
fn a_refused_set_on_a_given_value_shows_the_given_value() {
    let mut frames = Frames::new();
    let given = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED)]);
    assert!(given.out.events.is_empty(), "nothing reaches the app");
    assert_eq!(given.painted, Some(Some(1)), "paint shows the given value");
}

/// A kept value with nothing stored shows its reset value after a refused `set`, and stores nothing.
#[trial]
fn a_refused_set_on_a_kept_value_shows_and_keeps_the_reset_value() {
    let mut frames = Frames::new();
    let kept = pass(&mut frames, || Bind::kept().reset(3), &[Op::Set(REFUSED)]);
    assert_eq!(kept.painted, Some(Some(3)), "paint shows the reset value");
    assert_eq!(kept.out.shown, Some(Mixed::Same(Arc::new(3))));
    let next = pass(&mut frames, || Bind::kept().reset(3), &[]);
    assert_eq!(next.painted, Some(Some(3)), "the refused value was not stored");
}

/// A `set` after a refused one in the same pass starts from the value before the refused one, which is what the app's
/// undo step records.
#[trial]
fn a_set_after_a_refused_set_starts_from_the_value_before_it() {
    let mut frames = Frames::new();
    let after = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Set(3)]);
    assert_eq!(sets(&after), vec![(Mixed::Same(1), 3)], "one set, from the value that was shown before the refused one");
    assert_eq!(after.painted, Some(Some(3)), "the landed set shows");
    assert!(matches!(after.out.validity, Validity::Ok), "the landed value's check replaces the refusal");
}

/// The `before` and `after` of each `Set` a pass reported.
fn sets(pass: &Pass) -> Vec<(Mixed<u8>, u8)> {
    pass.out
        .events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before, after, .. } => Some((*before, *after)),
            _ => None,
        })
        .collect()
}

/// After a `set` the check replaced, a refused `set` in the same pass shows the replacement that landed, and a later
/// `set` starts from it.
#[trial]
fn a_refused_set_after_a_fixed_one_shows_the_fixed_value() {
    let mut frames = Frames::new();
    let refused = pass(&mut frames, || Bind::given(1u8), &[Op::Set(TOO_HIGH), Op::Set(REFUSED)]);
    assert_eq!(sets(&refused), vec![(Mixed::Same(1), FIXED)], "only the fixed set lands");
    assert_eq!(refused.painted, Some(Some(FIXED)), "paint shows the fixed value, not the one the component asked for");
    assert!(matches!(refused.out.validity, Validity::Refuse(_)), "the refusal is reported");
    let later = pass(&mut frames, || Bind::given(1u8), &[Op::Set(TOO_HIGH), Op::Set(2)]);
    assert_eq!(sets(&later), vec![(Mixed::Same(1), FIXED), (Mixed::Same(FIXED), 2)], "the second set starts from the fixed value");
}

/// A gesture that begins after a `set` and commits in the same pass has ended: the next proposal begins a new one.
#[trial]
fn a_gesture_that_commits_in_the_pass_of_a_set_stays_ended() {
    let mut frames = Frames::new();
    let first = pass(&mut frames, || Bind::given(1u8), &[Op::Set(2), Op::Propose(3), Op::Commit]);
    // The response reports a gesture that began and committed in one pass as a `Set`.
    assert_eq!(sets(&first), vec![(Mixed::Same(1), 2), (Mixed::Same(2), 3)], "the gesture starts from the set");
    let next = pass(&mut frames, || Bind::given(3u8), &[Op::Propose(5)]);
    assert_eq!(next.began, None, "no gesture runs before the next proposal");
    assert!(matches!(next.out.events.iter().next(), Some(EditEvent::Begin { before: Mixed::Same(3), .. })), "the proposal begins a new gesture");
}

/// On a mixed value, a gesture that begins after a refused `set` and is canceled in the same pass shows mixed again.
#[trial]
fn a_canceled_gesture_after_a_refused_set_shows_the_mixed_value_again() {
    let mut frames = Frames::new();
    let canceled = pass(&mut frames, || Bind::given(Mixed::Mixed), &[Op::Set(REFUSED), Op::Begin, Op::Cancel]);
    assert!(canceled.out.events.is_empty(), "the refused set reaches nothing, and the gesture changed nothing");
    assert_eq!(canceled.painted, Some(None), "paint shows no single value");
    assert_eq!(canceled.out.shown, Some(Mixed::Mixed), "the response reports mixed");
    assert!(matches!(canceled.out.validity, Validity::Refuse(_)), "a cancel replaces no refused set, so the refusal stays");
}

/// On a kept value with nothing stored, a refused commit and a gesture canceled after a refused `set` show no value, not
/// a mixed one.
#[trial]
fn a_refused_edit_leaves_an_empty_kept_value_empty() {
    for ops in [&[Op::Propose(REFUSED), Op::Commit][..], &[Op::Set(REFUSED), Op::Begin, Op::Cancel]] {
        let mut frames = Frames::new();
        let refused = pass(&mut frames, Bind::kept, ops);
        assert_eq!(refused.painted, Some(None), "paint shows no value");
        assert_eq!(refused.out.shown, None, "the response reports no value rather than a mixed one");
    }
}

const SAVED: SaveKey = SaveKey::new("craft_tests.refused_set_saved");

/// On a kept or saved value with nothing stored, a gesture whose proposals earlier frames stored and that is canceled, or
/// whose commit the check refuses, empties the slot: later frames show no value, in session memory, the saved tier and
/// the host's settings.
#[trial]
fn a_gesture_canceled_back_to_an_empty_kept_value_leaves_nothing_stored() {
    for bind in [Bind::kept as fn() -> Bind<'static, u8>, || Bind::kept().saved(SAVED)] {
        for (proposed, end) in [(5, Op::Cancel), (REFUSED, Op::Commit)] {
            let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
            let mut frames = Frames::new();
            frames.host(host.clone());
            pass(&mut frames, bind, &[Op::Propose(proposed)]);
            let running = pass(&mut frames, bind, &[]);
            assert_eq!(running.painted, Some(Some(proposed)), "the proposal shows while the gesture runs");
            let ended = pass(&mut frames, bind, &[end]);
            assert_eq!(ended.painted, Some(None), "the pass that ends the gesture shows no value");
            let next = pass(&mut frames, bind, &[]);
            assert_eq!(next.painted, Some(None), "the next pass reads no stored value");
            assert_eq!(next.out.shown, None, "the response reports no value");
            let mut restarted = Frames::new();
            restarted.host(host);
            assert_eq!(pass(&mut restarted, bind, &[]).painted, Some(None), "a new context over the same host reads no value");
        }
    }
}

/// A refused `set` on an empty kept value empties no slot: a value the component wrote to its binding directly in the same
/// pass stays.
#[trial]
fn a_refused_set_keeps_a_value_written_directly_to_an_empty_kept_binding() {
    let mut frames = Frames::new();
    pass(&mut frames, Bind::kept, &[Op::Write(5), Op::Set(REFUSED)]);
    let next = pass(&mut frames, Bind::kept, &[]);
    assert_eq!(next.painted, Some(Some(5)), "the next pass reads the written value");
}

/// A cancel back to no value that the component writes to its kept or saved binding directly empties the slot, as a cancel
/// of its own gesture does.
#[trial]
fn a_cancel_written_directly_to_a_kept_binding_empties_it() {
    for bind in [Bind::kept as fn() -> Bind<'static, u8>, || Bind::kept().saved(SAVED)] {
        let mut frames = Frames::new();
        pass(&mut frames, bind, &[Op::Write(5)]);
        assert_eq!(pass(&mut frames, bind, &[Op::WriteCancel]).painted, Some(Some(5)), "the pass reads the value before its update");
        assert_eq!(pass(&mut frames, bind, &[]).painted, Some(None), "the next pass reads no stored value");
    }
}

/// Another component that reads the saved value earlier in the pass shows it empty in the frame a cancel empties it. Edits
/// after the cancel that land the stored value again change nothing, so they ask for no rerun.
#[trial]
fn a_cancel_that_empties_a_saved_value_reruns_its_readers_only_when_it_stays_empty() {
    let emptied = (&[Op::Cancel][..], None, true);
    let restored = (&[Op::Cancel, Op::Set(REFUSED), Op::Set(5)][..], Some(5), false);
    for (ops, read, reruns) in [emptied, restored] {
        let mut frames = Frames::new();
        let mut last = None;
        let mut discarded = false;
        for ops in [&[Op::Propose(5)][..], ops] {
            discarded = false;
            // A rerun pass queues no second edit.
            let mut ops = Some(ops);
            frames.frame(vec![], |ui| {
                let (painted, began) = (Cell::new(None), Cell::new(None));
                let setter = |ops| Setter {
                    common: Common::new(),
                    value: Bind::kept().saved(SAVED).check(refuse_high),
                    ops,
                    painted: &painted,
                    began: &began,
                };
                setter(&[]).id_salt("reader").show(ui);
                last = painted.take();
                setter(ops.take().unwrap_or(&[])).id_salt("setter").show(ui);
                discarded |= ui
                    .ctx()
                    .output(|output| output.request_discard_reasons.iter().any(|cause| &*cause.reason == "craft_ui: an edit changed the value"));
            });
        }
        assert_eq!(last, Some(read), "the reader shows the value the edits left");
        assert_eq!(discarded, reruns, "only a changed stored value reruns the pass");
    }
}

/// Another component that reads the saved value earlier in the pass shows the restored one in the frame a cancel restores
/// it, also when the component is read-only by then.
#[trial]
fn a_cancel_that_restores_a_saved_value_reruns_its_readers() {
    for read_only in [false, true] {
        let mut frames = Frames::new();
        let mut last = None;
        for (ops, read_only) in [(&[Op::Set(1)][..], false), (&[Op::Propose(5)], false), (&[], false), (&[Op::Cancel], read_only)] {
            // A rerun pass queues no second edit.
            let mut ops = Some(ops);
            frames.frame(vec![], |ui| {
                let (painted, began) = (Cell::new(None), Cell::new(None));
                let setter = |ops| Setter { common: Common::new(), value: Bind::kept().saved(SAVED), ops, painted: &painted, began: &began };
                setter(&[]).id_salt("reader").show(ui);
                last = painted.take();
                setter(ops.take().unwrap_or(&[])).id_salt("setter").read_only(read_only).show(ui);
            });
        }
        assert_eq!(last, Some(Some(1)), "read_only: {read_only}");
    }
}

/// A gesture canceled back to its start after a refused `set`, with no proposal, replaces no value, so the refusal stays.
#[trial]
fn a_canceled_gesture_after_a_refused_set_keeps_the_refusal() {
    let mut frames = Frames::new();
    let canceled = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Begin, Op::Cancel]);
    assert_eq!(canceled.painted, Some(Some(1)), "paint shows the value before the refused set");
    assert!(matches!(canceled.out.validity, Validity::Refuse(_)), "the refusal is reported");
}

/// A proposal after a refused `set` that the gesture then cancels replaces no value, so the refusal stays.
#[trial]
fn a_canceled_proposal_after_a_refused_set_keeps_the_refusal() {
    let mut frames = Frames::new();
    let canceled = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Propose(5), Op::Cancel]);
    assert_eq!(canceled.painted, Some(Some(1)), "paint shows the restored value");
    assert!(matches!(canceled.out.validity, Validity::Refuse(_)), "the refusal is reported");
}

/// A gesture that commits after a refused `set` lands its value, and the check of that value replaces the refusal.
#[trial]
fn a_committed_proposal_after_a_refused_set_clears_the_refusal() {
    let mut frames = Frames::new();
    let committed = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Propose(3), Op::Commit]);
    assert_eq!(committed.painted, Some(Some(3)), "paint shows the committed value");
    assert!(matches!(committed.out.validity, Validity::Ok), "the committed value replaces the refusal");
}

/// A gesture that begins after a refused `set` without proposing a value keeps the refusal for the pass.
#[trial]
fn a_begin_after_a_refused_set_keeps_the_refusal() {
    let mut frames = Frames::new();
    let begun = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Begin]);
    assert_eq!(begun.painted, Some(Some(1)), "paint shows the value before the refused set");
    assert!(matches!(begun.out.validity, Validity::Refuse(_)), "a begin lands no value, so the refusal stays");
}

/// A gesture that begins after a refused `set` in the same pass begins from the value before it, in its `Begin` and in
/// the start the next pass reads.
#[trial]
fn a_gesture_after_a_refused_set_begins_from_the_value_before_it() {
    let mut frames = Frames::new();
    let first = pass(&mut frames, || Bind::given(1u8), &[Op::Set(REFUSED), Op::Propose(5)]);
    assert!(
        matches!(first.out.events.iter().next(), Some(EditEvent::Begin { before: Mixed::Same(1), .. })),
        "the Begin carries the value before the refused set"
    );
    assert_eq!(first.painted, Some(Some(5)), "the proposal shows");
    let next = pass(&mut frames, || Bind::given(5u8), &[]);
    assert_eq!(next.began, Some(Mixed::Same(1)), "the gesture's start is the value before the refused set");
}

/// A leaf that runs `ops` in its update and whose paint adopts the edits of a child that runs `child_ops`, which settle at
/// step 15.
#[derive(Component)]
struct AdoptingSetter<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
    ops: &'a [Op],
    child_ops: &'a [Op],
}

impl Component for AdoptingSetter<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: AdoptingSetterStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(10.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        apply_ops(cx, self.ops);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (painted, began) = (Cell::new(None), Cell::new(None));
        let child = Setter { common: Common::new(), value: Bind::given(1u8), ops: self.child_ops, painted: &painted, began: &began };
        let child = ui.child("setter", cx.rect, child);
        cx.adopt(&child, &1, |value, shown| *shown = *value);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// Shows an [`AdoptingSetter`] over a given 1 for one frame.
fn adopting_pass(frames: &mut Frames, ops: &[Op], child_ops: &[Op]) -> EditResponse<u8> {
    let mut out = None;
    frames.frame(vec![], |ui| {
        out = Some(AdoptingSetter { common: Common::new(), value: Bind::given(1u8).check(refuse_high), ops, child_ops }.show(ui));
    });
    let Some(out) = out else { panic!("the frame showed the parent") };
    out
}

/// A child's refused `set` and unchanged commit, adopted at step 15, keep the refusal unless a `set` of the component's
/// own update changed the value the commit lands over.
#[trial]
fn an_adopted_commit_over_a_value_the_update_set_clears_the_refusal() {
    for (ops, refused) in [(&[Op::Set(3), Op::Propose(1)][..], false), (&[Op::Propose(1)][..], true)] {
        let mut frames = Frames::new();
        adopting_pass(&mut frames, &[Op::Begin], &[Op::Begin]);
        let out = adopting_pass(&mut frames, ops, &[Op::Set(REFUSED), Op::Commit]);
        assert_eq!(out.events.committed(), Some(&1), "the adopted commit lands the gesture's start");
        assert_eq!(out.shown, Some(Mixed::Same(Arc::new(1))), "the response shows the committed value");
        assert_eq!(matches!(out.validity, Validity::Refuse(_)), refused, "only a commit that changed the value replaces the refusal");
    }
}

/// A child's `set` ends the gesture the component adopted from it. The child's later proposals run in a new gesture, which
/// starts from what the `set` left, also when the component's binding refused it, and the child's commit ends that one.
#[trial]
fn a_childs_proposal_after_its_set_runs_in_a_new_gesture() {
    // A refused `set` leaves the last proposal.
    for (set, left) in [(3, 3), (REFUSED, 2)] {
        let mut frames = Frames::new();
        let pass = |frames: &mut Frames, ops: &[Op]| -> Vec<EditEvent<u8>> { adopting_pass(frames, &[], ops).events.iter().cloned().collect() };
        let events = pass(&mut frames, &[Op::Begin, Op::Propose(2)]);
        let [EditEvent::Begin { id: first, .. }, EditEvent::Update { .. }] = events.as_slice() else { panic!("the adopted gesture: {events:?}") };
        let mut events = pass(&mut frames, &[Op::Set(set), Op::Propose(5)]);
        if set != REFUSED {
            let sent = events.remove(0);
            assert!(matches!(sent, EditEvent::Set { after: 3, .. }), "the set reaches the app: {sent:?}");
        }
        let [EditEvent::Begin { id, before, .. }, EditEvent::Update { id: updated, value: 5, .. }] = events.as_slice() else {
            panic!("set {set}: a gesture opens for the proposal: {events:?}")
        };
        assert_ne!(id, first, "set {set}: the ended gesture does not go on");
        assert_eq!((updated, before), (id, &Mixed::Same(left)), "set {set}: the proposal is the new gesture's");
        let events = pass(&mut frames, &[Op::Propose(2)]);
        assert!(matches!(events.as_slice(), [EditEvent::Update { id: at, value: 2, .. }] if at == id), "set {set}: it goes on: {events:?}");
        let events = pass(&mut frames, &[Op::Commit]);
        let [EditEvent::Commit { id: ended, before, after: 2, .. }] = events.as_slice() else { panic!("set {set}: one commit: {events:?}") };
        assert_eq!((ended, before), (id, &Mixed::Same(left)), "set {set}: the commit ends the new gesture");
    }
}

/// A leaf that runs `ops` in its update and whose paint adopts the edits of a component shown before it, which can take
/// edits while this one is read-only.
#[derive(Component)]
struct Follower<'a> {
    #[common]
    common: Common,
    value: Bind<'a, u8>,
    ops: &'a [Op],
    child: &'a EditResponse<u8>,
}

impl Component for Follower<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<u8>;

    fn style(_: &StyleCx<'_>, _: FollowerStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::splat(10.0))
    }

    fn bind(&mut self) -> Option<BindMut<'_, u8>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        apply_ops(cx, self.ops);
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        cx.adopt(self.child, &1, |value, shown| *shown = *value);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<u8> {
        cx.edit_response()
    }
}

/// A component that turned read-only while its own gesture shows a value refuses the gesture of a child that begins then,
/// in every pass of it: the child's cancel does not write the shown value to the binding, and the component's gesture goes
/// on until its own cancel, or that of the child whose gesture it adopted before.
#[trial]
fn a_read_only_component_refuses_a_childs_gesture_with_its_cancel() {
    let (none, propose, cancel) = (&[][..], &[Op::Propose(5)][..], &[Op::Cancel][..]);
    // What the component and its child do before it is read-only, what the child does after, and then who cancels.
    for (before, refused, last) in [
        ((propose, none), &[&[Op::Begin][..], cancel][..], (cancel, none)),
        ((propose, none), &[&[Op::Propose(3)], &[Op::Propose(4)], cancel], (cancel, none)),
        ((propose, none), &[&[Op::Set(3)], &[Op::Propose(4)], cancel], (cancel, none)),
        ((none, propose), &[&[Op::Propose(4)], &[Op::Set(3)]], (none, cancel)),
    ] {
        let mut frames = Frames::new();
        let mut field = 1;
        let mut pass = |read_only: bool, (own, child): (&[Op], &[Op])| {
            let (mut shown, mut events) = (None, Vec::new());
            // A rerun pass queues no second edit.
            let mut ops = Some((own, child));
            frames.frame(vec![], |ui| {
                let (own, child) = ops.take().unwrap_or((none, none));
                let (painted, began) = (Cell::new(None), Cell::new(None));
                let child = Setter { common: Common::new(), value: Bind::given(1u8), ops: child, painted: &painted, began: &began };
                let child = child.id_salt("child").show(ui);
                let value = Bind::bound(&mut field).policy(EditPolicy::OnCommit);
                let out = Follower { common: Common::new(), value, ops: own, child: &child }.id_salt("follower").read_only(read_only).show(ui);
                events.extend(out.events.iter().cloned());
                shown = out.shown;
            });
            (field, shown, events)
        };
        let shows = |value: u8| Some(Mixed::Same(Arc::new(value)));
        let (field, shown, _) = pass(false, before);
        assert_eq!((field, shown), (1, shows(5)), "the gesture shows its value and writes nothing yet");
        for ops in refused {
            assert_eq!(pass(true, (none, ops)), (1, shows(5), vec![]), "the child's edits change nothing");
        }
        let (field, shown, events) = pass(true, last);
        assert_eq!((field, shown), (1, shows(1)), "the cancel takes the shown value back");
        assert!(matches!(events.as_slice(), [EditEvent::Cancel { before: Some(Mixed::Same(1)), .. }]), "one cancel: {events:?}");
    }
}

/// A child's proposal adopted after the component's own refused `set` lands, and the refusal stays for the pass.
#[trial]
fn an_adopted_proposal_keeps_the_parents_refusal() {
    let out = adopting_pass(&mut Frames::new(), &[Op::Set(REFUSED)], &[Op::Propose(5)]);
    assert!(out.events.iter().any(|event| matches!(event, EditEvent::Update { value: 5, .. })), "the adopted proposal reaches the app");
    assert_eq!(out.shown, Some(Mixed::Same(Arc::new(5))), "settle shows the adopted proposal");
    assert!(matches!(out.validity, Validity::Refuse(_)), "the parent still reports its refused set");
}

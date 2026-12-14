//! Transition gestures through a lane in a timeline view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_timeline::clips::{ClipEdge, ClipEdit, SnapTargets, TrimKind};
use craft_timeline::ui::{TimelineView, TransitionEdit, TransitionEnds, TransitionInfo, TransitionLane};
use craft_timeline::{ClipId, ClipInfo, FrameRate, Tick, TimeFormat, TimeRange, TimeView, TrackId};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, pos2, vec2};

fn seconds(value: f64) -> Tick {
    Tick::from_seconds_f64(value)
}

/// What a trial keeps between passes, shared with its fixture.
type Kept<T> = Rc<RefCell<Vec<T>>>;

fn lane(targets: SnapTargets, one_sided: bool) -> (Fixture, Kept<TransitionEdit>, Kept<EditEvent<TransitionEdit>>) {
    lane_with(targets, one_sided, 10.0, Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 80.0))))
}

/// `lane` in a sequence `end` seconds long, over the host's `view`.
fn lane_with(
    targets: SnapTargets,
    one_sided: bool,
    end: f64,
    view: Rc<RefCell<TimeView>>,
) -> (Fixture, Kept<TransitionEdit>, Kept<EditEvent<TransitionEdit>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let phases = Rc::new(RefCell::new(Vec::new()));
    let phase_sink = phases.clone();
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise an input-free second pass");
        }
        let mut view = view.borrow_mut();
        let info = TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0))
            .name("Dissolve")
            .reach(TimeRange::from_bounds(seconds(3.0), seconds(7.0)))
            .roll(TimeRange::from_bounds(seconds(4.75), seconds(5.25)))
            .ends(if one_sided { TransitionEnds::NoOutgoing } else { TransitionEnds::Both });
        let clip = |id, start, end| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(start), seconds(end)),
            name: "Clip",
            label: None,
            enabled: true,
            source: None,
            ..Default::default()
        };
        let a = clip(1, 1.0, 5.0);
        let b = clip(2, 5.0, 9.0);
        let out = TimelineView::new("Timeline", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_24), seconds(end))
            .strip()
            .show(ui, |ui, _| {
                TransitionLane::new("Transition", &info, if one_sided { None } else { Some(&a) }, Some(&b)).snap(Some(&targets)).show(ui)
            })
            .inner;
        if let Some(event) = out.and_then(|out| out.edit) {
            if let EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = &event {
                seen.borrow_mut().push(after.clone());
            }
            phase_sink.borrow_mut().push(event);
        }
    });
    fixture.room(vec2(900.0, 160.0));
    fixture.settle();
    (fixture, events, phases)
}

fn committed(events: &[TransitionEdit]) -> Option<TransitionEdit> {
    events.last().cloned()
}

#[trial]
fn span_drags_slide_resize_from_an_end_and_roll_the_cut() {
    let (mut fixture, events, phases) = lane(SnapTargets::new(), false);
    let rect = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    fixture.click_at(pos2(rect.left() + 1.0, rect.center().y));
    assert!(events.borrow().is_empty(), "a click without a drag changes nothing");
    fixture.drag_at(pos2(rect.left() + 1.0, rect.center().y), vec2(-24.0, 0.0));
    assert!(phases.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })));
    assert!(phases.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })));
    match committed(&events.borrow()) {
        Some(TransitionEdit::Span { span, .. }) => {
            assert!(span.start < seconds(4.0) && span.end() == seconds(6.0));
            assert_eq!(FrameRate::FPS_24.snap_nearest(span.start), span.start);
        }
        other => panic!("the start edge resizes: {other:?}"),
    }
    events.borrow_mut().clear();
    fixture.drag_at(pos2(rect.left() + rect.width() * 0.3, rect.center().y), vec2(20.0, 0.0));
    assert!(
        matches!(committed(&events.borrow()), Some(TransitionEdit::Span { span, .. }) if span.start > seconds(4.0) && span.duration == seconds(2.0))
    );
    events.borrow_mut().clear();
    fixture.drag_at(rect.center(), vec2(80.0, 0.0));
    assert!(matches!(committed(&events.borrow()), Some(TransitionEdit::Roll { delta, .. }) if delta > Tick::ZERO && delta <= seconds(0.25)));
    events.borrow_mut().clear();
    phases.borrow_mut().clear();
    fixture.drag_hold_at(pos2(rect.left() + 1.0, rect.center().y), vec2(-20.0, 0.0));
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(pos2(rect.left() - 19.0, rect.center().y));
    assert!(committed(&events.borrow()).is_none());
    assert!(phases.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })));

    let (mut fixture, events, _) = lane(SnapTargets::new(), true);
    let rect = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    fixture.drag_at(rect.center(), vec2(40.0, 0.0));
    assert!(!events.borrow().iter().any(|event| matches!(event, TransitionEdit::Roll { .. })));
}

#[trial]
fn a_drag_whose_span_scrolls_out_of_the_row_still_ends() {
    // The host's view moves on while a slide runs, until the span has left the row and no part of it is declared: the
    // gesture still gets its close.
    for reach in [300.0, 500.0] {
        let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 80.0)));
        let (mut fixture, _, phases) = lane_with(SnapTargets::new(), false, 60.0, view.clone());
        let rect = fixture.by_label("Dissolve").expect("the transition is visible").rect;
        let from = pos2(rect.left() + rect.width() * 0.3, rect.center().y);
        fixture.drag_hold_at(from, vec2(reach / 2.0, 0.0));
        *view.borrow_mut() = TimeView::new(seconds(20.0), 80.0);
        fixture.frame(vec![craft_ui::testing::pointer::moved(from + vec2(reach, 0.0))]);
        assert!(fixture.by_label("Dissolve").is_none_or(|span| !span.rect.is_positive()), "premise: the span scrolled out of the row");
        fixture.release_at(from + vec2(reach, 0.0));
        fixture.settle();
        let phases = phases.borrow();
        let begun = phases.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
        let closed = phases.iter().filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).count();
        assert_eq!(begun, 1, "a {reach} pt drag begins once");
        assert_eq!(closed, begun, "a {reach} pt drag ends the gesture it began: {phases:?}");
    }
}

#[trial]
fn a_dragged_span_snaps_to_the_nearest_target_it_can_reach() {
    let mut targets = SnapTargets::new();
    let reachable = FrameRate::FPS_24.tick_of(167);
    targets.push(FrameRate::FPS_24.tick_of(169));
    targets.push(reachable);
    let (mut fixture, events, _) = lane(targets, false);
    let rect = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    fixture.drag_at(pos2(rect.right() - 1.0, rect.center().y), vec2(84.0, 0.0));
    assert!(
        matches!(committed(&events.borrow()), Some(TransitionEdit::Span { span, .. }) if span.end() == reachable),
        "the reachable target wins: {:?}",
        events.borrow()
    );
    assert_eq!(events.borrow().len(), 1, "a second pass cannot repeat a release");
}

/// A clip lane with two clips and a transition over their cut, with a context menu hung on the lane, and the picks it
/// reported.
fn lane_with_a_transition() -> (Fixture, Rc<RefCell<Vec<craft_behavior::SelectionChange<u64>>>>) {
    use craft_ui::menu::{Menu, MenuItem};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let captured = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let clip = |id, start, end| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(start), seconds(end)),
            name: "Clip",
            label: None,
            enabled: true,
            source: None,
            ..Default::default()
        };
        let clips = [clip(1, 1.0, 5.0), clip(2, 5.0, 9.0)];
        let transitions = [TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0)).name("Dissolve")];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
            let out = craft_timeline::ui::ClipLane::new(&clips).transitions(&transitions).show(ui);
            captured.borrow_mut().extend(out.events.transitions.select);
            Menu::context("Transition menu", &out.response).show(ui, |ui, _| {
                MenuItem::new("Replace").show(ui);
            });
        });
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    (fixture, seen)
}

/// A lane of two clips that meet at 5 s under a transition, unless `gone` takes the transition off, and its clip edits.
fn cut_under_a_transition(gone: &Rc<Cell<bool>>) -> (Fixture, Kept<EditEvent<ClipEdit>>) {
    transition_fixture(gone, 1.0, 5.0, 2)
}

fn transition_fixture(gone: &Rc<Cell<bool>>, start: f64, end: f64, right: u64) -> (Fixture, Kept<EditEvent<ClipEdit>>) {
    let edits: Kept<EditEvent<ClipEdit>> = Rc::default();
    let (seen, gone) = (edits.clone(), gone.clone());
    let mut fixture = Fixture::new(move |ui| {
        let clip = |id, start, end| ClipInfo {
            id: ClipId(id),
            track: TrackId(1),
            range: TimeRange::from_bounds(seconds(start), seconds(end)),
            name: "Clip",
            ..Default::default()
        };
        let clips = [clip(1, start, end), clip(right, 5.0, 9.0)];
        let transitions = [TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0)).name("Dissolve")];
        let shown: &[TransitionInfo] = if gone.get() { &[] } else { &transitions };
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
            seen.borrow_mut().extend(craft_timeline::ui::ClipLane::new(&clips).cut_controls(true).transitions(shown).show(ui).edit);
        });
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    (fixture, edits)
}

#[trial]
fn transition_ends_and_active_rolls_keep_their_gestures() {
    use craft_timeline::ui::{ClipLane, TimelineTool};
    for (start, end, dx) in [(5.0, 7.0, -78.0), (3.0, 5.0, 78.0), (4.0, 6.0, 0.0)] {
        let edits: Kept<EditEvent<TransitionEdit>> = Rc::default();
        let tool = Rc::new(Cell::new(if dx == 0.0 { TimelineTool::Slip } else { TimelineTool::Selection }));
        let (seen, current) = (edits.clone(), tool.clone());
        let mut fixture = Fixture::new(move |ui| {
            let clip = |id, a, b| ClipInfo {
                id: ClipId(id),
                track: TrackId(1),
                range: TimeRange::from_bounds(seconds(a), seconds(b)),
                name: "Clip",
                ..Default::default()
            };
            let clips = [clip(1, 1.0, 5.0), clip(2, 5.0, 9.0)];
            let transitions = [TransitionInfo::new(1, TimeRange::from_bounds(seconds(start), seconds(end)), seconds(5.0)).name("Dissolve")];
            let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
            TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
                let out = ClipLane::new(&clips).tool(current.get()).cut_controls(true).transitions(&transitions).show(ui);
                assert!(out.edit.is_none());
                seen.borrow_mut().extend(out.events.transitions.edit);
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let span = fixture.by_label("Dissolve").unwrap().rect;
        let at = pos2(span.center().x + dx, span.bottom() - 2.0);
        let motion = vec2(if dx < 0.0 { -30.0 } else { 30.0 }, 0.0);
        fixture.drag_hold_at(at, motion);
        tool.set(TimelineTool::Selection);
        fixture.settle();
        fixture.release_at(at + motion);
        let events = edits.borrow();
        let begin = events.iter().find(|e| matches!(e, EditEvent::Begin { .. })).expect("transition began");
        assert!(
            events.iter().any(|e| e.id() == begin.id()
                && matches!(e, EditEvent::Commit { after, .. }
            if matches!(after, TransitionEdit::Roll { .. }) == (dx == 0.0))),
            "{dx}: {events:?}"
        );
    }
}

/// The edit a drag of clips left.
fn clip_edit(edits: &Kept<EditEvent<ClipEdit>>) -> Option<ClipEdit> {
    edits.borrow().iter().find_map(|event| match event {
        EditEvent::Commit { after, .. } => Some(after.clone()),
        _ => None,
    })
}

/// A drag round the cut inside a transition edits the clips that meet there: before the cut the end of the first one,
/// after it the start of the second, and the cut itself rolls; farther off it moves the transition.
#[trial]
fn a_drag_round_the_cut_under_a_transition_trims_or_rolls_the_clips() {
    let (mut fixture, edits) = cut_under_a_transition(&Rc::default());
    let span = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    let mut grabbed = |dx: f32| {
        edits.borrow_mut().clear();
        fixture.drag_at(pos2(span.center().x + dx, span.bottom() - 2.0), vec2(30.0, 0.0));
        clip_edit(&edits)
    };
    let before = grabbed(-8.0);
    assert!(
        matches!(before, Some(ClipEdit::Trim { clip: ClipId(1), edge: ClipEdge::Out, kind: TrimKind::Trim, delta, .. }) if delta > Tick::ZERO),
        "{before:?}"
    );
    let on = grabbed(0.0);
    assert!(matches!(on, Some(ClipEdit::Roll { left: ClipId(1), right: ClipId(2), delta, .. }) if delta > Tick::ZERO), "{on:?}");
    let after = grabbed(8.0);
    assert!(
        matches!(after, Some(ClipEdit::Trim { clip: ClipId(2), edge: ClipEdge::In, kind: TrimKind::Trim, delta, .. }) if delta > Tick::ZERO),
        "{after:?}"
    );
    assert_eq!(grabbed(30.0), None, "farther off the press is the transition's own");
}

/// Two clips of half a frame each, meeting under a transition, cannot each keep a frame: a roll of their cut has no delta
/// to propose, so the drag neither updates nor commits a moved cut.
#[trial]
fn a_roll_of_clips_shorter_than_a_frame_under_a_transition_proposes_nothing() {
    let edits: Kept<EditEvent<ClipEdit>> = Rc::default();
    let seen = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let half = FrameRate::FPS_24.frame_duration() / 2;
        let clip = |id, range| ClipInfo { id: ClipId(id), track: TrackId(1), range, name: "Clip", ..Default::default() };
        let clips =
            [clip(1, TimeRange::from_bounds(seconds(5.0) - half, seconds(5.0))), clip(2, TimeRange::from_bounds(seconds(5.0), seconds(5.0) + half))];
        let transitions = [TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0)).name("Dissolve")];
        let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
        TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
            seen.borrow_mut().extend(craft_timeline::ui::ClipLane::new(&clips).cut_controls(true).transitions(&transitions).show(ui).edit);
        });
    });
    fixture.room(vec2(900.0, 160.0)).settle();
    let span = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    fixture.drag_at(pos2(span.center().x, span.bottom() - 2.0), vec2(30.0, 0.0));
    let events = edits.borrow();
    assert!(
        events.iter().any(|event| matches!(
            event,
            EditEvent::Begin { before: craft_behavior::Mixed::Same(ClipEdit::Roll { left: ClipId(1), right: ClipId(2), .. }), .. }
        )),
        "premise: the press on the cut grabs the pair: {events:?}"
    );
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Update { .. })), "no roll is proposed: {events:?}");
    assert!(
        !events.iter().any(|event| matches!(event, EditEvent::Commit { after: ClipEdit::Roll { delta, .. }, .. } if *delta != Tick::ZERO)),
        "no moved cut is committed: {events:?}"
    );
}

/// With Alt held a drag on the cut under a transition trims one clip, the one under the pointer, as it does on a cut no
/// transition covers.
#[trial]
fn an_alt_drag_on_the_cut_under_a_transition_trims_one_clip() {
    for (dx, clip, edge) in [(-1.0, ClipId(1), ClipEdge::Out), (1.0, ClipId(2), ClipEdge::In)] {
        let (mut fixture, edits) = cut_under_a_transition(&Rc::default());
        let span = fixture.by_label("Dissolve").expect("the transition is visible").rect;
        let at = pos2(span.center().x + dx, span.bottom() - 2.0);
        fixture.hold(egui::Modifiers::ALT).drag_at(at, vec2(30.0, 0.0));
        let made = clip_edit(&edits);
        assert!(
            matches!(made, Some(ClipEdit::Trim { clip: trimmed, edge: at, kind: TrimKind::Trim, delta, .. }) if trimmed == clip && at == edge && delta > Tick::ZERO),
            "{dx} from the cut: {made:?}"
        );
        fixture.hold(egui::Modifiers::NONE).drag_at(at, vec2(30.0, 0.0));
        let made = edits.borrow().iter().filter(|event| matches!(event, EditEvent::Commit { after: ClipEdit::Roll { .. }, .. })).count();
        assert_eq!(made, 1, "without Alt the same drag rolls");
    }
}

/// Command ripples on either side, and Command+Shift rolls.
#[trial]
fn a_command_drag_on_the_cut_under_a_transition_trims_one_clip() {
    for (dx, clip, edge) in [(-1.0, ClipId(1), ClipEdge::Out), (1.0, ClipId(2), ClipEdge::In)] {
        let (mut fixture, edits) = cut_under_a_transition(&Rc::default());
        let span = fixture.by_label("Dissolve").expect("the transition is visible").rect;
        let at = pos2(span.center().x + dx, span.bottom() - 2.0);
        fixture.hold(egui::Modifiers::COMMAND).drag_at(at, vec2(30.0, 0.0));
        let made = clip_edit(&edits);
        assert!(
            matches!(made, Some(ClipEdit::Trim { clip: trimmed, edge: at, kind: TrimKind::Ripple, delta, .. }) if trimmed == clip && at == edge && delta > Tick::ZERO),
            "{dx} from the cut: {made:?}"
        );
        fixture.hold(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT).drag_at(at, vec2(30.0, 0.0));
        let made = edits.borrow().iter().filter(|event| matches!(event, EditEvent::Commit { after: ClipEdit::Roll { .. }, .. })).count();
        assert_eq!(made, 1, "with Command+Shift the same drag rolls");
    }
}

/// The span and its two ends remain available when the clips no longer meet.
#[trial]
fn transition_cut_buttons_require_a_pair() {
    for (start, end, right, expected) in [(1.0, 5.0, 2, 6), (1.0, 4.0, 2, 3), (5.0, 5.0, 2, 3), (1.0, 5.0, 1, 3)] {
        let (fixture, _) = transition_fixture(&Rc::default(), start, end, right);
        let tree = fixture.tree();
        assert_eq!(tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Dissolve")).count(), expected);
    }
}

/// A trim begun at the cut under a transition ends at its release though its preview takes the transition off the cut.
#[trial]
fn a_trim_under_a_transition_outlasts_it() {
    let gone = Rc::new(Cell::new(false));
    let (mut fixture, edits) = cut_under_a_transition(&gone);
    let span = fixture.by_label("Dissolve").expect("the transition is visible").rect;
    let at = pos2(span.center().x + 8.0, span.bottom() - 2.0);
    fixture.drag_hold_at(at, vec2(30.0, 0.0));
    gone.set(true);
    fixture.settle();
    fixture.release_at(at + vec2(40.0, 0.0));
    let trimmed = clip_edit(&edits);
    assert!(matches!(trimmed, Some(ClipEdit::Trim { clip: ClipId(2), edge: ClipEdge::In, .. })), "{trimmed:?}");
}

/// An access click on a transition's node picks the transition, as a pointer click on it does.
#[trial]
fn an_access_click_on_a_transitions_node_picks_it() {
    use craft_behavior::SelectionChange;
    let (mut fixture, seen) = lane_with_a_transition();
    let span = fixture.by_label("Dissolve").expect("the transition's node");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &span).settle();
    assert!(
        seen.borrow().iter().any(|change| matches!(change, SelectionChange::Set(ids) if ids == &[1])),
        "an access click picks the transition: {:?}",
        seen.borrow()
    );
}

/// AccessKit's context-menu action on a transition's node is the lane's context request, as a secondary click on the
/// transition is: the menu hung on the lane opens.
#[trial]
fn the_context_menu_action_on_a_transitions_node_opens_the_lanes_menu() {
    let (mut fixture, _) = lane_with_a_transition();
    assert!(fixture.by_label("Replace").is_none(), "the menu starts closed");
    let span = fixture.by_label("Dissolve").expect("the transition's node");
    fixture.access(craft_ui::testing::focus::AccessActionKind::ShowContextMenu, &span).settle();
    assert!(fixture.by_label("Replace").is_some(), "the lane's menu opens");
}

/// A lane shown on its own picks its clip on a click with a tool, and with no tool shows the clip and takes nothing.
#[trial]
fn a_lane_shown_on_its_own_picks_with_a_tool_and_takes_nothing_without() {
    for tool in [Some(craft_timeline::ui::TimelineTool::Selection), None] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let captured = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let clip = ClipInfo {
                id: ClipId(4),
                track: TrackId(1),
                range: TimeRange::from_bounds(seconds(1.0), seconds(4.0)),
                name: "Standalone",
                label: None,
                enabled: true,
                source: None,
                ..Default::default()
            };
            let view = Bind::given(TimeView::new(Tick::ZERO, 80.0));
            TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
                let out = craft_timeline::ui::ClipLane::new(std::slice::from_ref(&clip)).tool(tool).show(ui);
                captured.borrow_mut().extend(out.events.select);
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let clip = fixture.by_label("Standalone").expect("the clip is named in either case");
        fixture.click(&clip).settle();
        assert_eq!(seen.borrow().is_empty(), tool.is_none(), "{tool:?}: a click picks only with a tool");
    }
}

/// A pair that shows its first body alone when tight takes the second body's least height from what the ruler and the
/// lane measure: with room for them both bodies show, and in an area shorter than that the first body alone takes the
/// whole area, where a pair without it keeps both.
#[trial]
fn a_tight_pair_shows_its_first_body_alone_by_the_lanes_measured_height() {
    use craft_behavior::dock::SplitSize;
    use craft_timeline::ui::TimelineRuler;
    use craft_ui::contract::SizeLimits;
    use craft_ui::docking::tree::FrameRules;
    use craft_ui::docking::{SplitArea, SplitFramesCx as _};
    use std::cell::Cell;

    let (height, alone, least) = (Rc::new(Cell::new(400.0_f32)), Rc::new(Cell::new(true)), Rc::new(Cell::new(0.0_f32)));
    let shown = Rc::new(RefCell::new((egui::Rect::NOTHING, Vec::<(usize, egui::Rect)>::new())));
    let (pass_height, pass_alone, pass_least, pass_shown) = (height.clone(), alone.clone(), least.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let info = TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0)).name("Dissolve");
        let ruler = TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).measure_in(ui, craft_behavior::Proposal::Ideal).y;
        let lane = TransitionLane::new("Transition", &info, None, None).measure_in(ui, craft_behavior::Proposal::Ideal).y;
        pass_least.set(ruler + lane);
        let limits = move |body: &usize| if *body == 1 { SizeLimits::at_least(vec2(0.0, ruler + lane)) } else { SizeLimits::default() };
        let rules = FrameRules::new(&limits);
        let area = egui::Rect::from_min_size(ui.max_rect().min, vec2(600.0, pass_height.get()));
        // The rules read only the lane's fixed least size: their revision is fixed.
        let pair = SplitArea::pair("Effect controls", craft_behavior::Axis::X, (0usize, 1usize), SplitSize::Ratio(0.5), rules, 0);
        let pair = if pass_alone.get() { pair.first_alone_when_tight() } else { pair };
        let _ = pair.show_at(ui, area, |_, body| *pass_shown.borrow_mut() = (area, body.group_frames::<usize>()));
    });
    fixture.room(vec2(700.0, 500.0));
    fixture.settle();
    assert!(least.get() > 0.0, "the ruler and the lane report a least height");
    let frames = shown.borrow().1.clone();
    assert_eq!(frames.iter().map(|(body, _)| *body).collect::<Vec<_>>(), vec![0, 1], "with room, both bodies show");
    assert!(frames[1].1.height() >= least.get(), "the second body's frame is at least as tall as its content");

    height.set(least.get() - 1.0);
    fixture.settle();
    let (area, frames) = shown.borrow().clone();
    assert_eq!(frames.len(), 1, "shorter than the lane's least height, one body shows");
    assert_eq!(frames[0].0, 0, "the body that shows alone is the first");
    assert!(frames[0].1.contains_rect(area), "the first body alone takes the whole area");

    alone.set(false);
    fixture.settle();
    assert_eq!(shown.borrow().1.len(), 2, "a pair without it keeps both bodies when tight");
}

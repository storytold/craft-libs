//! Transition gestures through a lane in a timeline view.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_timeline::clips::SnapTargets;
use craft_timeline::ui::{TimelineView, TransitionEdit, TransitionEnds, TransitionInfo, TransitionLane};
use craft_timeline::{ClipId, ClipInfo, FrameRate, Tick, TimeFormat, TimeRange, TimeView, TrackId};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, pos2, vec2};

fn seconds(value: f64) -> Tick {
    Tick::from_seconds_f64(value)
}

fn lane(targets: SnapTargets, one_sided: bool) -> (Fixture, Rc<RefCell<Vec<TransitionEdit>>>, Rc<RefCell<Vec<EditEvent<TransitionEdit>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let phases = Rc::new(RefCell::new(Vec::new()));
    let phase_sink = phases.clone();
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, 80.0)));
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
        };
        let a = clip(1, 1.0, 5.0);
        let b = clip(2, 5.0, 9.0);
        let out = TimelineView::new("Timeline", Bind::bound(&mut *view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .strip()
            .show(ui, |ui, _| {
                TransitionLane::new("Transition", &info, if one_sided { None } else { Some(&a) }, Some(&b)).snap(Some(&targets)).show(ui)
            })
            .inner;
        if let Some(out) = out {
            if let Some(event) = out.edit {
                if let EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = &event {
                    seen.borrow_mut().push(after.clone());
                }
                phase_sink.borrow_mut().push(event);
            }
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

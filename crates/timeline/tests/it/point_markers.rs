//! Point markers (`MarkerGestures::Point`): Alt during a drag frees the marker from the snap instead of setting a
//! length, and a Cmd-click does not delete.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_timeline::ui::{MarkerEdit, MarkerGestures, MarkerSpan, MarkerStrip, RulerWithMarkers, TimelineRuler, TimelineView};
use craft_timeline::{FrameRate, Marker, MarkerId, SnapTargets, Tick, TimeFormat, TimeView};
use craft_ui::contract::{Bind, Props as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, pos2, vec2};

const POINTS_PER_SECOND: f64 = 40.0;
const ID: MarkerId = MarkerId(3);

fn secs(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

/// A point-marker strip over a ruler in a strip view, one marker at 4 s, snapping to `targets`; its spans and edits
/// kept.
struct Rig {
    fixture: Fixture,
    spans: Rc<RefCell<Vec<EditEvent<MarkerSpan>>>>,
    edits: Rc<RefCell<Vec<MarkerEdit>>>,
}

fn rig(targets: SnapTargets) -> Rig {
    let markers = vec![Marker { id: ID, start: secs(4.0), name: "Cue".into(), ..Marker::default() }];
    let spans = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (seen, kept) = (spans.clone(), edits.clone());
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut playhead = Tick::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
            let strip = MarkerStrip::new("Markers", &markers).automation_key("markers").snap(&targets).gestures(MarkerGestures::Point);
            let ruler = TimelineRuler::new("Time ruler", Bind::bound(&mut playhead));
            let (strip, _) = RulerWithMarkers::new(strip, ruler).show(ui);
            seen.borrow_mut().extend(strip.span);
            kept.borrow_mut().extend(strip.edits);
        });
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    Rig { fixture, spans, edits }
}

impl Rig {
    /// The middle of the marker's flag.
    fn flag(&self) -> Pos2 {
        let tree = self.fixture.tree();
        let flag = tree.find_key("markers.marker.3");
        assert_eq!(flag.len(), 1, "the flag is keyed under the strip");
        tree.bounds_of(flag[0]).expect("the flag's bounds").center()
    }

    /// The point over time `t` at the height of `at`.
    fn over(&self, t: Tick, at: Pos2) -> Pos2 {
        let left = self.fixture.by_label("Markers").expect("the strip").rect.left();
        pos2(left + (t.seconds() * POINTS_PER_SECOND) as f32, at.y)
    }

    /// The span the last drag committed.
    fn committed(&self) -> Option<MarkerSpan> {
        self.spans.borrow().iter().rev().find_map(|event| match event {
            EditEvent::Commit { after, .. } => Some(*after),
            _ => None,
        })
    }
}

#[trial]
fn a_marker_previews_and_commits_the_same_grid_edge_unless_snapping_is_suspended() {
    let mut targets = SnapTargets::new();
    targets.grid(std::sync::Arc::new(super::grid::Meter::new(secs(1.0), 4)));
    let pointer = secs(6.3);
    for (suspended, alt) in [(false, false), (true, false), (false, true)] {
        targets.suspend(suspended);
        let mut rig = rig(targets.clone());
        let at = rig.flag();
        let to = rig.over(pointer, at);
        if alt {
            rig.fixture.hold(Modifiers::ALT);
        }
        rig.fixture.drag_at(at, to - at);
        let preview = rig.spans.borrow().iter().rev().find_map(|event| match event {
            EditEvent::Update { value, .. } => Some(value.start),
            _ => None,
        });
        let committed = rig.committed().expect("drag commits").start;
        assert_eq!(preview, Some(committed));
        if suspended || alt {
            assert!((committed.seconds() - pointer.seconds()).abs() * POINTS_PER_SECOND < 1.0);
        } else {
            assert_eq!(committed, secs(6.0));
        }
    }
}

// In `Point`, Alt during a drag must suspend the snap, not turn the move into a length; a Cmd-click must not delete.
#[trial]
fn an_alt_drag_of_a_point_marker_moves_it_off_the_grid_and_sets_no_length_and_a_cmd_click_does_not_delete() {
    let target = secs(6.0);
    let mut targets = SnapTargets::new();
    targets.push(target);
    let mut rig = rig(targets);
    let at = rig.flag();
    // a tenth of a second past the target, well inside the snap reach
    let near = rig.over(target, at) + vec2(4.0, 0.0);

    // the premise: a plain drag to that point snaps onto the target
    rig.fixture.drag_at(at, near - at);
    let plain = rig.committed().expect("a plain drag commits");
    assert_eq!(plain.start, target, "a plain drag near the target lands on it: {plain:?}");

    rig.spans.borrow_mut().clear();
    rig.fixture.advance(1.0);
    rig.fixture.hold(Modifiers::ALT);
    rig.fixture.drag_at(at, near - at);
    rig.fixture.hold(Modifiers::NONE);
    let freed = rig.committed().expect("an Alt drag commits");
    assert!(freed.start > secs(4.0), "the Alt drag moved the marker: {freed:?}");
    assert_ne!(freed.start, target, "Alt kept the marker off the snap target: {freed:?}");
    let durations: Vec<Tick> = rig
        .spans
        .borrow()
        .iter()
        .filter_map(|event| match event {
            EditEvent::Update { value, .. } => Some(value.duration),
            EditEvent::Commit { after, .. } => Some(after.duration),
            _ => None,
        })
        .collect();
    assert!(!durations.is_empty() && durations.iter().all(|d| *d == Tick::ZERO), "Alt set no length: {durations:?}");

    rig.edits.borrow_mut().clear();
    rig.fixture.advance(1.0);
    rig.fixture.hold(Modifiers::COMMAND);
    rig.fixture.click_at(at);
    rig.fixture.hold(Modifiers::NONE);
    let edits = rig.edits.borrow().clone();
    assert!(!edits.contains(&MarkerEdit::Delete(ID)), "a Cmd-click deletes no point marker: {edits:?}");
}

/// No clip of the lane has a line of its own.
fn no_clip_line<'a>(_: craft_timeline::ClipId) -> Option<craft_timeline::ValueLineInfo<'a>> {
    None
}

/// L-221 (K11): signature flags over a host's value lane (`MarkerRow::OverLane`) are one row with the lane: the flag
/// stands inside the lane's rect, only its tag takes presses (the lane past it keeps its own), and the strip adds no
/// row of its own under the lane.
#[trial]
fn a_strip_over_a_lane_stands_in_the_lanes_rect_and_adds_no_row() {
    use craft_timeline::ui::{ClipLane, MarkerRow};
    use craft_timeline::{TrackId, ValueLineInfo};
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use std::cell::Cell;
    let markers = vec![Marker { id: ID, start: secs(4.0), name: "3/4".into(), ..Marker::default() }];
    let (lane_at, after_at) = (Rc::new(Cell::new(egui::Rect::NOTHING)), Rc::new(Cell::new(egui::Rect::NOTHING)));
    let (lane_seen, after_seen) = (lane_at.clone(), after_at.clone());
    let asked = Rc::new(Cell::new(None));
    let requested = asked.clone();
    let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
    let mut fixture = Fixture::new(move |ui| {
        let format = TimeFormat::timecode(FrameRate::FPS_30);
        TimelineView::new("Time", Bind::bound(&mut view), format, secs(60.0)).strip().show(ui, |ui, _| {
            let trace = [(Tick::ZERO, 0.5), (secs(60.0), 0.5)];
            let line = ValueLineInfo::new(&trace, &[], "tempo.line").trace(&trace);
            let lane = ClipLane::new(&[]).track(TrackId(0)).tool(None).lines(&no_clip_line, Some(line)).automation_key("tempo").show(ui);
            if let Some(at) = lane.events.context_at {
                requested.set(Some(at));
            }
            MarkerStrip::new("Signatures", &markers)
                .automation_key("signatures")
                .gestures(MarkerGestures::Point)
                .row(MarkerRow::OverLane)
                .show_at(ui, lane.response.rect);
            after_seen.set(Button::new("After").show(ui).response.rect);
            lane_seen.set(lane.response.rect);
        });
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    let tree = fixture.tree();
    let flag = tree.find_key("signatures.marker.3");
    assert_eq!(flag.len(), 1, "the flag is keyed under the strip");
    let flag = tree.bounds_of(flag[0]).expect("the flag's bounds");
    let (lane, after) = (lane_at.get(), after_at.get());
    assert!(lane.expand(0.5).contains_rect(flag), "the flag stands inside the lane: {flag:?} in {lane:?}");
    assert!(flag.width() < lane.width() / 2.0, "only the flag's tag takes presses, not the lane: {flag:?} in {lane:?}");
    assert!(after.top() < lane.bottom() + lane.height() / 2.0, "the strip adds no row under the lane: {after:?} after {lane:?}");
    let at = pos2(lane.right() - lane.width() / 4.0, lane.center().y);
    assert!(!flag.contains(at));
    fixture.frame(vec![egui::Event::PointerMoved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    assert!(asked.get().is_some_and(|time| time > secs(4.0)), "a gap between flags keeps the lane's context menu");
}

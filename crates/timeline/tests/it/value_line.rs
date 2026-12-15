//! The value line a clip lane hosts: level drags, keys, and how its presses rank against the clip under it.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{CancelReason, EditEvent, Mixed, SelectionChange};
use craft_timeline::ui::{ContextTarget, LineOwner, Timeline, TimelineEdit, TimelineTool, ValueLineEdit};
use craft_timeline::{
    ClipId, ClipInfo, FrameRate, Tick, TimeFormat, TimeRange, TimeView, TimelineModel, TrackId, TrackInfo, TrackKind, ValueKey, ValueLineInfo,
};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Color32, Key, Modifiers, Pos2, Rect, Shape, pos2, vec2};

const POINTS_PER_SECOND: f64 = 40.0;
const A1: TrackId = TrackId(1);
const ALPHA: ClipId = ClipId(1);
/// The clip runs from 2 s to 6 s; its line sits at half height, with keys at 3 s and 5 s.
const CLIP_START: f64 = 2.0;
const CLIP_END: f64 = 6.0;
const LEVEL: f32 = 0.5;

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

struct Model {
    view: TimeView,
    selection: Vec<ClipId>,
    keys: Vec<ValueKey>,
    points: Vec<(Tick, f32)>,
    /// The line is A1's track line instead of the clip's.
    on_track: bool,
    /// A1's height, when not the default.
    height: Option<f32>,
    /// A second clip, without a line, lies on the first over this time: a drag's preview carried it there.
    over: Option<(f64, f64)>,
    /// A third clip, without a line, listed after the second, over this time.
    next: Option<(f64, f64)>,
    locked: bool,
    /// The host gives the clip no line.
    no_line: bool,
}

impl Model {
    /// The line through the clip's ends and its keys, flat at the level.
    fn redraw(&mut self) {
        self.keys.sort_by_key(|key| key.at);
        self.points = std::iter::once((seconds(CLIP_START), LEVEL))
            .chain(self.keys.iter().map(|key| (key.at, key.position)))
            .chain(std::iter::once((seconds(CLIP_END), LEVEL)))
            .collect();
    }
}

impl TimelineModel for Model {
    fn duration(&self) -> Tick {
        seconds(60.0)
    }

    fn format(&self) -> TimeFormat {
        TimeFormat::timecode(FrameRate::FPS_24)
    }

    fn playhead(&self) -> Tick {
        Tick::ZERO
    }

    fn view(&mut self) -> &mut TimeView {
        &mut self.view
    }

    fn tracks(&self) -> Vec<TrackInfo<'_>> {
        vec![TrackInfo {
            id: A1,
            kind: TrackKind::Audio,
            name: "A1",
            height: self.height,
            depth: 0,
            label: None,
            locked: Some(self.locked),
            targeted: None,
            sync_lock: None,
            enabled: None,
            muted: None,
            solo: None,
            source_patch: None,
            actions: &[],
            detail: None,
        }]
    }

    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
        let range = TimeRange::from_bounds(seconds(CLIP_START), seconds(CLIP_END));
        if track != A1 || !range.overlaps(&visible) {
            return Vec::new();
        }
        let clip = |id, name, range| ClipInfo { id, track: A1, range, name, label: None, enabled: true, source: None, ..Default::default() };
        let over = self.over.map(|(start, end)| clip(ClipId(2), "beta", TimeRange::from_bounds(seconds(start), seconds(end))));
        let next = self.next.map(|(start, end)| clip(ClipId(3), "gamma", TimeRange::from_bounds(seconds(start), seconds(end))));
        std::iter::once(clip(ALPHA, "alpha", range)).chain(over).chain(next).collect()
    }

    fn selection(&self) -> &[ClipId] {
        &self.selection
    }

    fn clip_line(&self, clip: ClipId) -> Option<ValueLineInfo<'_>> {
        (clip == ALPHA && !self.on_track && !self.no_line)
            .then(|| ValueLineInfo::new(&self.points, &self.keys, "timeline.clip.1.volume").name("Volume"))
    }

    fn track_line(&self, track: TrackId) -> Option<ValueLineInfo<'_>> {
        (track == A1 && self.on_track).then(|| ValueLineInfo::new(&self.points, &self.keys, "timeline.track.1.volume").name("Track volume"))
    }
}

#[derive(Default)]
struct Seen {
    edits: Vec<TimelineEdit>,
    tool: TimelineTool,
    /// Every pass of a frame runs twice: the second pass gets none of the frame's input.
    twice: bool,
}

fn panel() -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    let mut model = Model {
        view: TimeView::new(Tick::ZERO, POINTS_PER_SECOND),
        selection: Vec::new(),
        keys: vec![ValueKey::new(seconds(3.0), LEVEL), ValueKey::new(seconds(5.0), LEVEL)],
        points: Vec::new(),
        on_track: false,
        height: None,
        over: None,
        next: None,
        locked: false,
        no_line: false,
    };
    model.redraw();
    let model = Rc::new(RefCell::new(model));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown_model, shown_seen) = (model.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut model, mut seen) = (shown_model.borrow_mut(), shown_seen.borrow_mut());
        if seen.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
        let out = Timeline::new("Timeline", &mut *model).tool(seen.tool).show(ui);
        for edit in &out.edits {
            match edit {
                TimelineEdit::Select { change: SelectionChange::Set(clips), .. } => model.selection = clips.clone(),
                TimelineEdit::Line { edit: EditEvent::Set { after, .. }, .. } => {
                    match after {
                        ValueLineEdit::AddKey { at, position, .. } => model.keys.push(ValueKey::new(*at, *position)),
                        ValueLineEdit::DeleteKey { at, .. } => model.keys.retain(|key| key.at != *at),
                        _ => {}
                    }
                    model.redraw();
                }
                _ => {}
            }
        }
        seen.edits.extend(out.edits);
    });
    fixture.room(vec2(900.0, 400.0));
    fixture.settle();
    (fixture, model, seen)
}

/// The line's edits since the last clear, each with its owner.
fn line_events(seen: &Seen) -> Vec<(LineOwner, EditEvent<ValueLineEdit>)> {
    seen.edits
        .iter()
        .filter_map(|edit| match edit {
            TimelineEdit::Line { owner, edit, .. } => Some((*owner, edit.clone())),
            _ => None,
        })
        .collect()
}

fn committed(seen: &Seen) -> Option<ValueLineEdit> {
    line_events(seen).into_iter().rev().find_map(|(_, event)| match event {
        EditEvent::Commit { after, .. } => Some(after),
        _ => None,
    })
}

fn sets(seen: &Seen) -> Vec<ValueLineEdit> {
    line_events(seen)
        .into_iter()
        .filter_map(|(_, event)| match event {
            EditEvent::Set { after, .. } => Some(after),
            _ => None,
        })
        .collect()
}

/// Where the clip and its line are: the clip's body and the line's height.
struct Place {
    clip: Rect,
    line_y: f32,
}

impl Place {
    fn of(fixture: &Fixture) -> Place {
        let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
        let line = fixture.by_label("Volume").expect("the clip's line is shown").rect;
        assert!(clip.contains(line.center()), "the line lies on its clip: {line:?} in {clip:?}");
        Place { clip, line_y: line.center().y }
    }

    /// The point on the line at `at` seconds.
    fn at(&self, at: f64) -> Pos2 {
        let share = ((at - CLIP_START) / (CLIP_END - CLIP_START)) as f32;
        pos2(self.clip.left() + share * self.clip.width(), self.line_y)
    }
}

fn secondary_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.frame(Vec::new());
}

/// The line's updates since the last clear.
fn updates(seen: &Seen) -> usize {
    line_events(seen).iter().filter(|(_, event)| matches!(event, EditEvent::Update { .. })).count()
}

/// Regression: a held level or key drag reported an update in every frame it rested, so a host that redraws on each
/// update ran every frame of a still drag twice. It reports an update when it changes, and again once the pointer moves
/// on; the release commits it.
#[trial]
fn a_resting_line_or_key_drag_reports_no_new_update_until_it_moves() {
    let (mut fixture, _, seen) = panel();
    let place = Place::of(&fixture);
    // Across, so the key moves in time, and a little up, so the level moves without reaching the band's top.
    let by = vec2(12.0, -2.0);
    // The level between the keys, then the key at 3 s.
    for from in [place.at(4.0), place.at(3.0)] {
        seen.borrow_mut().edits.clear();
        fixture.drag_hold_at(from, by);
        fixture.frame(vec![pointer::moved(from + by * 1.5)]);
        assert!(updates(&seen.borrow()) > 0, "premise: the drag runs");
        seen.borrow_mut().edits.clear();
        for _ in 0..4 {
            fixture.frame(vec![pointer::moved(from + by * 1.5)]);
        }
        assert_eq!(updates(&seen.borrow()), 0, "a resting drag reports no update");
        fixture.frame(vec![pointer::moved(from + by * 2.0)]);
        assert!(updates(&seen.borrow()) > 0, "the drag reports again once the pointer moves on");
        fixture.release_at(from + by * 2.0);
        assert!(committed(&seen.borrow()).is_some(), "the release commits the drag");
    }
}

/// A key drag whose key scrolls out of the line's band mid-drag still ends: the line hears the release though the
/// key is no longer declared, so the host's gesture closes.
#[trial]
fn a_key_drag_scrolled_out_of_view_still_ends() {
    let (mut fixture, model, seen) = panel();
    let place = Place::of(&fixture);
    let from = place.at(3.0);
    fixture.drag_hold_at(from, vec2(12.0, 0.0));
    assert!(line_events(&seen.borrow()).iter().any(|(_, event)| matches!(event, EditEvent::Begin { .. })), "premise: the key drag began");
    // The view moves on past the key: the key's glyph leaves the band, the clip and its line stay in view.
    model.borrow_mut().view = TimeView::new(seconds(4.0), POINTS_PER_SECOND);
    fixture.frame(vec![pointer::moved(from + vec2(16.0, 0.0))]);
    fixture.release_at(from + vec2(16.0, 0.0));
    fixture.settle();
    let events = line_events(&seen.borrow());
    let begun = events.iter().filter(|(_, event)| matches!(event, EditEvent::Begin { .. })).count();
    let closed = events.iter().filter(|(_, event)| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).count();
    assert_eq!(closed, begun, "every begun drag closes: {events:?}");
}

/// Regression: a track's line spanned its whole lane, name band too, so the level a clip's line drew under the clip's
/// name stood higher on the track's line (production drew both under the name). The same level stands at one height.
#[trial]
fn a_level_stands_at_one_height_on_a_tracks_line_and_a_clips() {
    let (mut fixture, model, _) = panel();
    // Tall enough for a name band over the line, as an audio track production shows its lines on.
    model.borrow_mut().height = Some(64.0);
    fixture.settle();
    let clip = fixture.by_label("Volume").expect("the clip's line is shown").rect.center().y;
    model.borrow_mut().on_track = true;
    fixture.settle();
    let track = fixture.by_label("Track volume").expect("the track's line is shown").rect.center().y;
    assert!((track - clip).abs() <= 0.5, "the level stands at one height: track {track}, clip {clip}");
}

/// A track's line takes a click anywhere in its band while keys are being added (the lane under the clips' name band,
/// as a clip's line): the click adds one key at its own time and height, off the line and past the clip. While not
/// adding, that click adds nothing.
#[trial]
fn adding_keys_a_click_anywhere_in_a_tracks_lane_adds_a_key_there() {
    let (mut fixture, model, seen) = panel();
    model.borrow_mut().on_track = true;
    fixture.settle();
    let clip = fixture.by_label("alpha").expect("the clip is in view").rect;
    let line = fixture.by_label("Track volume").expect("the track's line is shown").rect.center().y;
    // Past the clip's end, halfway between the lane's top and the line at half height: far from the line.
    let off_line = pos2(clip.right() + 2.0 * POINTS_PER_SECOND as f32, (clip.top() + line) / 2.0);

    fixture.click_at(off_line);
    assert!(sets(&seen.borrow()).is_empty(), "while not adding, a click off the line adds no key");

    seen.borrow_mut().edits.clear();
    seen.borrow_mut().tool = TimelineTool::Pen;
    fixture.settle();
    fixture.click_at(off_line);
    let events = line_events(&seen.borrow());
    assert!(events.iter().all(|(owner, _)| *owner == LineOwner::Track(A1)), "the track's line reports: {events:?}");
    match sets(&seen.borrow()).as_slice() {
        [ValueLineEdit::AddKey { at, position, .. }] => {
            assert!(*at > seconds(CLIP_END), "the key is at the click's time, past the clip: {at:?}");
            assert!(*position > LEVEL, "the key is at the click's height, above the line: {position}");
        }
        other => panic!("one click in the lane adds one key: {other:?}"),
    }
}

/// A drag on the line moves its level between the keys around the press; a key drag moves the key in time and value
/// but stops a frame short of its neighbour; Escape ends a key drag with the edit it began from. A press on a key
/// beats the line, and a press on the clip's edge beats the line at the same point. A primary and a secondary click on
/// the line while not adding reach the clip. With the Pen tool a click on the line adds one frame-snapped key, also when
/// the frame runs a second pass; Delete removes the focused key.
#[trial]
fn value_line_drags_levels_keys_and_ranks_between_body_and_edges() {
    let (mut fixture, model, seen) = panel();
    let place = Place::of(&fixture);
    let frame = FrameRate::FPS_24.tick_of(1);

    // The level between the keys at 3 s and 5 s.
    fixture.drag_at(place.at(4.0), vec2(0.0, -10.0));
    match committed(&seen.borrow()) {
        Some(ValueLineEdit::Level { between, position, .. }) => {
            assert_eq!(between, Some((seconds(3.0), seconds(5.0))), "the level moves between the keys around the press");
            assert!(position > LEVEL, "dragging up raises the level: {position}");
        }
        other => panic!("a drag on the line commits a level: {other:?}"),
    }
    assert!(line_events(&seen.borrow()).iter().all(|(owner, _)| *owner == LineOwner::Clip(ALPHA)), "the clip's line reports");

    // The key at 3 s, pressed where it lies on the line, dragged past its neighbour at 5 s.
    seen.borrow_mut().edits.clear();
    fixture.drag_at(place.at(3.0), place.at(5.5) - place.at(3.0) + vec2(0.0, -10.0));
    match committed(&seen.borrow()) {
        Some(ValueLineEdit::MoveKey { from, to, position, .. }) => {
            assert_eq!(from, seconds(3.0), "the press on the key moved the key, not the line");
            assert!(to > from && to <= seconds(5.0) - frame, "the key stops a frame short of its neighbour: {to:?}");
            assert_eq!(FrameRate::FPS_24.snap_nearest(to), to, "the key lands on a frame");
            assert!(position > LEVEL, "the key moved up too: {position}");
        }
        other => panic!("a drag on a key commits a key move: {other:?}"),
    }

    // Escape during a key drag ends it with the edit it began from.
    seen.borrow_mut().edits.clear();
    fixture.drag_hold_at(place.at(3.0), vec2(20.0, 0.0));
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(place.at(3.0) + vec2(20.0, 0.0));
    let events = line_events(&seen.borrow());
    let restored = events.iter().find_map(|(_, event)| match event {
        EditEvent::Cancel { reason, before, .. } => Some((*reason, before.clone())),
        _ => None,
    });
    match restored {
        Some((CancelReason::Escape, Some(Mixed::Same(ValueLineEdit::MoveKey { from, to, .. })))) => {
            assert_eq!((from, to), (seconds(3.0), seconds(3.0)), "Escape restores the key where it was");
        }
        other => panic!("Escape cancels the key drag: {other:?}"),
    }
    assert!(committed(&seen.borrow()).is_none(), "the release after Escape commits nothing");

    // The clip's edge at the line's height: the trim wins over the line.
    seen.borrow_mut().edits.clear();
    fixture.drag_at(pos2(place.clip.left() + 1.0, place.line_y), vec2(20.0, 0.0));
    {
        let seen = seen.borrow();
        assert!(seen.edits.iter().any(|edit| matches!(edit, TimelineEdit::Clip(_))), "the edge press trims the clip: {:?}", seen.edits);
        assert!(line_events(&seen).is_empty(), "the line under the edge takes nothing");
    }

    // Clicks on the line while not adding are the clip's.
    seen.borrow_mut().edits.clear();
    fixture.click_at(place.at(4.0));
    let picked = seen
        .borrow()
        .edits
        .iter()
        .any(|edit| matches!(edit, TimelineEdit::Select { change: SelectionChange::Set(clips), .. } if clips == &vec![ALPHA]));
    assert!(picked, "a click on the line picks the clip under it");
    secondary_click(&mut fixture, place.at(4.0));
    let menu = seen
        .borrow()
        .edits
        .iter()
        .any(|edit| matches!(edit, TimelineEdit::ContextMenu { target: Some(ContextTarget::Clip(clip)), .. } if *clip == ALPHA));
    assert!(menu, "a secondary click on the line opens the clip's menu");
    assert!(line_events(&seen.borrow()).is_empty(), "neither click is the line's");

    // With the Pen tool a click on the line adds one key on a frame, though each frame runs twice.
    seen.borrow_mut().edits.clear();
    {
        let mut seen = seen.borrow_mut();
        seen.tool = TimelineTool::Pen;
        seen.twice = true;
    }
    fixture.settle();
    let added_at = place.at(4.0) + vec2(3.0, 0.0);
    fixture.click_at(added_at);
    seen.borrow_mut().twice = false;
    let added = sets(&seen.borrow());
    assert_eq!(added.len(), 1, "one click adds one key, whatever the passes: {added:?}");
    match added.first() {
        Some(ValueLineEdit::AddKey { at, .. }) => {
            assert!(*at > seconds(3.0) && *at < seconds(5.0), "the key is where the click was: {at:?}");
            assert_eq!(FrameRate::FPS_24.snap_nearest(*at), *at, "the added key is on a frame");
        }
        other => panic!("the click adds a key: {other:?}"),
    }
    assert_eq!(model.borrow().keys.len(), 3, "the host applied the added key");

    // Delete removes the key that holds the focus; the click that focused it changed nothing.
    seen.borrow_mut().edits.clear();
    fixture.click_at(place.at(5.0));
    assert!(line_events(&seen.borrow()).is_empty(), "a click on a key with no drag changes nothing");
    fixture.key(Key::Delete, Modifiers::NONE);
    let deleted = sets(&seen.borrow());
    assert!(
        matches!(deleted.as_slice(), [ValueLineEdit::DeleteKey { at, .. }] if *at == seconds(5.0)),
        "Delete removes the focused key: {deleted:?}"
    );
    assert!(model.borrow().keys.iter().all(|key| key.at != seconds(5.0)), "the host removed it");
}

/// The painted shapes in order, one by one.
fn painted(shapes: &[Shape]) -> Vec<Shape> {
    let each = |shape: &Shape| match shape {
        Shape::Vec(children) => painted(children),
        shape => vec![shape.clone()],
    };
    shapes.iter().flat_map(each).collect()
}

/// A clip over another hides that one's line with it, as a clip dragged over it does: the line is painted before the clip
/// on top is.
#[trial]
fn a_clip_over_another_hides_its_line() {
    let (mut fixture, model, _) = panel();
    let line = Place::of(&fixture).line_y;
    model.borrow_mut().over = Some((3.5, 4.5));
    fixture.settle();
    let over = fixture.by_label("beta").expect("the clip on top is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let crosses = |shape: &Shape| {
        let rect = shape.visual_bounding_rect();
        rect.height() < over.height() / 4.0 && rect.y_range().contains(line) && rect.x_range().contains(over.center().x)
    };
    let on_top = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(over.shrink(1.0))));
    let under = shapes.iter().rposition(crosses);
    assert!(under.is_some(), "premise: the line runs under the clip");
    assert!(under < on_top, "the line is painted before the clip that lies on it: {under:?} {on_top:?}");
}

/// A key at a clip's end shows whole over a clip that only starts there.
#[trial]
fn a_key_at_a_clips_end_shows_over_the_next_clip() {
    let (mut fixture, model, _) = panel();
    model.borrow_mut().keys.push(ValueKey::new(seconds(CLIP_END), LEVEL));
    model.borrow_mut().redraw();
    model.borrow_mut().over = Some((CLIP_END, CLIP_END + 2.0));
    fixture.settle();
    let next = fixture.by_label("beta").expect("the next clip is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let face = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(next.shrink(1.0))));
    let key = shapes.iter().rposition(|shape| {
        let rect = shape.visual_bounding_rect();
        let (width, middle) = (rect.width(), (rect.center().x - next.left()).abs());
        middle < 1.0 && width > 4.0 && width < next.width() / 2.0
    });
    assert!(key.is_some() && face.is_some(), "premise: the key and the next clip are painted: {key:?} {face:?}");
    assert!(key > face, "the key is painted after the clip it reaches over: {key:?} {face:?}");
}

/// A key at a clip's end shows whole over a clip that starts there, also when a clip listed between them lies on the
/// first clip, which paints that clip's line before it.
#[trial]
fn a_key_at_a_covered_clips_end_shows_over_the_next_clip() {
    let (mut fixture, model, _) = panel();
    model.borrow_mut().keys.push(ValueKey::new(seconds(CLIP_END), LEVEL));
    model.borrow_mut().redraw();
    model.borrow_mut().over = Some((3.5, 4.5));
    model.borrow_mut().next = Some((CLIP_END, CLIP_END + 2.0));
    fixture.settle();
    let next = fixture.by_label("gamma").expect("the next clip is in view").rect;
    let shapes = painted(&fixture.frame_shapes());
    let face = shapes
        .iter()
        .rposition(|shape| matches!(shape, Shape::Rect(face) if face.fill != Color32::TRANSPARENT && face.rect.contains_rect(next.shrink(1.0))));
    let key = shapes.iter().rposition(|shape| {
        let rect = shape.visual_bounding_rect();
        let (width, middle) = (rect.width(), (rect.center().x - next.left()).abs());
        middle < 1.0 && width > 4.0 && width < next.width() / 2.0
    });
    assert!(key.is_some() && face.is_some(), "premise: the key and the next clip are painted: {key:?} {face:?}");
    assert!(key > face, "the key is painted after the clip it reaches over: {key:?} {face:?}");
}

/// The line position of the last level update or commit.
fn level(seen: &Seen) -> Option<f32> {
    line_events(seen).into_iter().rev().find_map(|(_, event)| match event {
        EditEvent::Update { value: ValueLineEdit::Level { position, .. }, .. }
        | EditEvent::Commit { after: ValueLineEdit::Level { position, .. }, .. } => Some(position),
        _ => None,
    })
}

#[trial]
fn a_level_drag_follows_the_pointer_from_its_first_points() {
    let (mut fixture, _, seen) = panel();
    let from = Place::of(&fixture).at(4.0);
    // Three points up: inside the distance that still counts as a click.
    let by = vec2(0.0, -3.0);
    fixture.drag_hold_at(from, by);
    let early = level(&seen.borrow()).expect("the level moves before the pointer leaves the click distance");
    assert!(early > LEVEL, "and upwards: {early}");
    fixture.frame(vec![pointer::moved(from + by * 4.0)]);
    let later = level(&seen.borrow()).expect("the drag goes on");
    assert!(((later - LEVEL) - (early - LEVEL) * 4.0).abs() < 0.001, "the level stays under the pointer, no jump: {early} then {later}");
    fixture.release_at(from + by * 4.0);
    assert!(committed(&seen.borrow()).is_some(), "the release commits");
}

#[trial]
fn a_short_level_drag_commits_and_a_still_or_sideways_press_changes_nothing() {
    let (mut fixture, _, seen) = panel();
    let from = Place::of(&fixture).at(4.0);
    fixture.drag_hold_at(from, vec2(0.0, -3.0));
    fixture.release_at(from + vec2(0.0, -3.0));
    assert!(committed(&seen.borrow()).is_some(), "three points up is a change that stays");
    for by in [vec2(0.0, 0.0), vec2(3.0, 0.0)] {
        seen.borrow_mut().edits.clear();
        fixture.drag_hold_at(from, by);
        fixture.release_at(from + by);
        assert!(line_events(&seen.borrow()).is_empty(), "moved by {by:?}: the level is not touched");
    }
}

/// A level drag shorter than the click distance is still a click for the clip under the line, but with Shift held, where
/// that click would toggle the clip in the selection, only a press that moved no level is one.
#[trial]
fn a_short_level_drag_with_shift_leaves_the_selection_alone() {
    let (mut fixture, _, seen) = panel();
    let from = Place::of(&fixture).at(4.0);
    for (held, by, picks) in [(Modifiers::NONE, -3.0, true), (Modifiers::SHIFT, -3.0, false), (Modifiers::SHIFT, 0.0, true)] {
        seen.borrow_mut().edits.clear();
        fixture.hold(held);
        fixture.drag_hold_at(from, vec2(0.0, by));
        fixture.release_at(from + vec2(0.0, by));
        fixture.hold(Modifiers::NONE);
        fixture.settle();
        let picked = seen.borrow().edits.iter().any(|edit| matches!(edit, TimelineEdit::Select { .. }));
        assert_eq!(picked, picks, "{held:?}, moved by {by}");
    }
}

/// A level drag that runs when the tool changes to one that adds keys still ends as a level drag.
#[trial]
fn a_level_drag_ends_as_one_when_the_tool_changes_during_it() {
    let (mut fixture, _, seen) = panel();
    let from = Place::of(&fixture).at(4.0);
    fixture.drag_hold_at(from, vec2(0.0, -3.0));
    assert!(level(&seen.borrow()).is_some(), "premise: the drag runs");
    seen.borrow_mut().tool = TimelineTool::Pen;
    fixture.release_at(from + vec2(0.0, -3.0));
    assert!(committed(&seen.borrow()).is_some(), "the level is committed");
    assert!(sets(&seen.borrow()).is_empty(), "and no key is added");
}

/// A tool that works no lines (Hand) ends a level drag that runs when it is picked: the level goes back, and a later
/// click on the line doesn't go on with it.
#[trial]
fn a_level_drag_is_cancelled_when_the_tool_changes_to_one_that_works_no_lines() {
    for by in [vec2(0.0, -3.0), vec2(0.0, -12.0)] {
        let (mut fixture, _, seen) = panel();
        let from = Place::of(&fixture).at(4.0);
        fixture.drag_hold_at(from, by);
        assert!(level(&seen.borrow()).is_some(), "premise: the drag by {by:?} runs");
        seen.borrow_mut().edits.clear();
        seen.borrow_mut().tool = TimelineTool::Hand;
        fixture.settle();
        fixture.release_at(from + by);
        let cancels = line_events(&seen.borrow()).iter().filter(|(_, event)| matches!(event, EditEvent::Cancel { .. })).count();
        assert_eq!(cancels, 1, "the drag by {by:?} is cancelled once");
        assert!(committed(&seen.borrow()).is_none(), "and commits nothing");
        seen.borrow_mut().edits.clear();
        seen.borrow_mut().tool = TimelineTool::Selection;
        fixture.settle();
        fixture.click_at(from);
        assert!(line_events(&seen.borrow()).is_empty(), "a still click after the drag by {by:?} changes no level");
    }
}

/// The press whose drag a change of tool cancelled does nothing more, also when a tool that works the lines is back
/// before its release; the next press drags as ever.
#[trial]
fn a_press_whose_level_drag_was_cancelled_changes_nothing_when_the_tool_comes_back() {
    for back in [TimelineTool::Selection, TimelineTool::Pen] {
        for by in [vec2(0.0, -3.0), vec2(0.0, -12.0)] {
            let (mut fixture, _, seen) = panel();
            let from = Place::of(&fixture).at(4.0);
            fixture.drag_hold_at(from, by);
            seen.borrow_mut().tool = TimelineTool::Hand;
            fixture.settle();
            seen.borrow_mut().edits.clear();
            seen.borrow_mut().tool = back;
            fixture.settle();
            fixture.frame(vec![pointer::moved(from + by * 1.2)]);
            fixture.release_at(from + by * 1.2);
            assert!(seen.borrow().edits.is_empty(), "{back:?}, {by:?}: {:?}", seen.borrow().edits);
            seen.borrow_mut().tool = TimelineTool::Selection;
            fixture.settle();
            fixture.drag_hold_at(from, by);
            fixture.release_at(from + by);
            assert!(committed(&seen.borrow()).is_some(), "{back:?}, {by:?}: the next press drags the level");
        }
    }
}

#[trial]
fn a_level_drag_is_cancelled_when_its_track_locks() {
    for by in [vec2(0.0, -3.0), vec2(0.0, -12.0)] {
        let (mut fixture, model, seen) = panel();
        let from = Place::of(&fixture).at(4.0);
        fixture.drag_hold_at(from, by);
        assert!(level(&seen.borrow()).is_some(), "premise: the drag by {by:?} runs");
        seen.borrow_mut().edits.clear();
        model.borrow_mut().locked = true;
        fixture.settle();
        fixture.release_at(from + by);
        let cancels = line_events(&seen.borrow()).iter().filter(|(_, event)| matches!(event, EditEvent::Cancel { .. })).count();
        assert_eq!(cancels, 1, "the drag by {by:?} is cancelled once");
        assert!(committed(&seen.borrow()).is_none(), "and commits nothing");
        seen.borrow_mut().edits.clear();
        model.borrow_mut().locked = false;
        fixture.settle();
        fixture.click_at(from);
        assert!(line_events(&seen.borrow()).is_empty(), "a still click after the drag by {by:?} changes no level");
    }
}

#[trial]
fn a_level_drag_is_cancelled_when_its_line_goes_away() {
    for by in [vec2(0.0, -3.0), vec2(0.0, -12.0)] {
        let (mut fixture, model, seen) = panel();
        let from = Place::of(&fixture).at(4.0);
        fixture.drag_hold_at(from, by);
        assert!(level(&seen.borrow()).is_some(), "premise: the drag by {by:?} runs");
        seen.borrow_mut().edits.clear();
        model.borrow_mut().no_line = true;
        fixture.settle();
        fixture.release_at(from + by);
        let cancels = line_events(&seen.borrow()).iter().filter(|(_, event)| matches!(event, EditEvent::Cancel { .. })).count();
        assert_eq!(cancels, 1, "the drag by {by:?} is cancelled once");
        assert!(committed(&seen.borrow()).is_none(), "and commits nothing");
        seen.borrow_mut().edits.clear();
        model.borrow_mut().no_line = false;
        fixture.settle();
        fixture.click_at(from);
        assert!(line_events(&seen.borrow()).is_empty(), "a still click after the drag by {by:?} changes no level");
    }
}

/// A lane on its own whose host takes its tool away (`tool(None)`, editing off) during a level drag.
#[trial]
fn a_level_drag_is_cancelled_when_the_lane_stops_editing() {
    use craft_timeline::ui::{ClipLane, TimelineView};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};

    for by in [vec2(0.0, -3.0), vec2(0.0, -12.0)] {
        let tool = Rc::new(RefCell::new(Some(TimelineTool::Selection)));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (shown_tool, shown_seen) = (tool.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let range = TimeRange::from_bounds(seconds(CLIP_START), seconds(CLIP_END));
            let clip = ClipInfo { id: ALPHA, track: A1, range, name: "alpha", label: None, enabled: true, source: None, ..Default::default() };
            let points = [(seconds(CLIP_START), LEVEL), (seconds(CLIP_END), LEVEL)];
            let line = |_: ClipId| Some(ValueLineInfo::new(&points, &[], "timeline.clip.1.volume").name("Volume"));
            let view = Bind::given(TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
            TimelineView::new("Timeline", view, TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0)).strip().show(ui, |ui, _| {
                let out = ClipLane::new(std::slice::from_ref(&clip)).tool(*shown_tool.borrow()).lines(&line, None).show(ui);
                shown_seen.borrow_mut().extend(out.events.line.map(|(_, edit)| edit));
            });
        });
        fixture.room(vec2(900.0, 160.0)).settle();
        let from = Place::of(&fixture).at(4.0);
        fixture.drag_hold_at(from, by);
        assert!(matches!(seen.borrow()[..], [EditEvent::Begin { .. }, ..]), "premise: the drag by {by:?} runs: {:?}", seen.borrow());
        seen.borrow_mut().clear();
        *tool.borrow_mut() = None;
        fixture.settle();
        fixture.release_at(from + by);
        assert!(matches!(seen.borrow()[..], [EditEvent::Cancel { .. }]), "the drag by {by:?} is cancelled once: {:?}", seen.borrow());
        seen.borrow_mut().clear();
        *tool.borrow_mut() = Some(TimelineTool::Selection);
        fixture.settle();
        fixture.click_at(from);
        assert!(seen.borrow().is_empty(), "a still click after the drag by {by:?} changes no level: {:?}", seen.borrow());
    }
}

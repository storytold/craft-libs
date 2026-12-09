//! The whole panel: a clip dragged across tracks.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, SelectionChange};
use craft_timeline::ui::{Timeline, TimelineEdit, TimelineLook};
use craft_timeline::{
    ClipEdit, ClipId, ClipInfo, FrameRate, Marker, Tick, TimeFormat, TimeRange, TimeView, TimelineModel, TrackId, TrackInfo, TrackKind,
};
use craft_ui::contract::Role;
use craft_ui::testing::pointer::{moved, wheel};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

const POINTS_PER_SECOND: f64 = 40.0;
const V2: TrackId = TrackId(1);
const V1: TrackId = TrackId(2);
const A1: TrackId = TrackId(3);
const ALPHA: ClipId = ClipId(1);
const BETA: ClipId = ClipId(2);
const GAMMA: ClipId = ClipId(3);

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn span(from: f64, to: f64) -> TimeRange {
    TimeRange::from_bounds(seconds(from), seconds(to))
}

struct Model {
    clips: Vec<(ClipId, TrackId, TimeRange, &'static str)>,
    view: TimeView,
    selection: Vec<ClipId>,
    locked: Vec<TrackId>,
    markers: Vec<Marker>,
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
        [(V2, TrackKind::Video, "V2"), (V1, TrackKind::Video, "V1"), (A1, TrackKind::Audio, "A1")]
            .into_iter()
            .map(|(id, kind, name)| TrackInfo {
                id,
                kind,
                name,
                height: None,
                depth: 0,
                label: None,
                locked: Some(self.locked.contains(&id)),
                targeted: None,
                sync_lock: None,
                enabled: None,
                muted: None,
                solo: None,
                source_patch: None,
                actions: &[],
                detail: None,
                custom: None,
            })
            .collect()
    }

    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
        self.clips
            .iter()
            .filter(|(_, on, range, _)| *on == track && range.overlaps(&visible))
            .map(|&(id, track, range, name)| ClipInfo { id, track, range, name, label: None, enabled: true, source: None, ..Default::default() })
            .collect()
    }

    fn selection(&self) -> &[ClipId] {
        &self.selection
    }

    fn markers(&self) -> &[Marker] {
        &self.markers
    }
}

#[derive(Default)]
struct Seen {
    edits: Vec<TimelineEdit>,
    divider: Option<f32>,
}

/// V2 over V1 over A1; alpha on V1 and beta on A1 (2 s to 6 s), gamma on V2 (9 s to 12 s).
fn panel(locked: Vec<TrackId>, selection: Vec<ClipId>) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    panel_with_preview(locked, selection, false)
}

fn panel_with_preview(locked: Vec<TrackId>, selection: Vec<ClipId>, preview: bool) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    let model = Rc::new(RefCell::new(Model {
        clips: vec![(ALPHA, V1, span(2.0, 6.0), "alpha"), (BETA, A1, span(2.0, 6.0), "beta"), (GAMMA, V2, span(9.0, 12.0), "gamma")],
        view: TimeView::new(Tick::ZERO, POINTS_PER_SECOND),
        selection,
        locked,
        markers: Vec::new(),
    }));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown_model, shown_seen) = (model.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut model, mut seen) = (shown_model.borrow_mut(), shown_seen.borrow_mut());
        let share = seen.divider;
        let mut timeline = Timeline::new("Timeline", &mut *model);
        if let Some(share) = share {
            timeline = timeline.divider(share);
        }
        let out = timeline.show(ui);
        for edit in &out.edits {
            match edit {
                TimelineEdit::Select { change: SelectionChange::Set(clips), .. } => {
                    model.selection = clips.clone();
                    if preview && clips.contains(&ALPHA) {
                        model.selection.push(BETA);
                    }
                }
                TimelineEdit::Select { change: SelectionChange::Clear, .. } => model.selection.clear(),
                TimelineEdit::Divider(event) => seen.divider = event.value().copied().or(seen.divider),
                TimelineEdit::Clip(EditEvent::Update { value: ClipEdit::Move { track_delta, .. }, .. }) if preview => {
                    if let Some(clip) = model.clips.iter_mut().find(|clip| clip.0 == ALPHA) {
                        clip.1 = if *track_delta == 1 { V2 } else { V1 };
                    }
                }
                _ => {}
            }
        }
        seen.edits.extend(out.edits);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    (fixture, model, seen)
}

#[trial]
fn a_move_continues_after_its_preview_changes_tracks() {
    use craft_ui::testing::pointer::{press, release};
    let (mut fixture, model, seen) = panel_with_preview(Vec::new(), Vec::new(), true);
    // The room above the top row, where a move adds a track, is the video look's.
    fixture.root_value(TimelineLook::Video).settle();
    let rows = rows(&fixture);
    let start = clip_rect(&fixture, "alpha").center();
    let middle = egui::pos2(start.x, rows[0].center().y);
    let outside = egui::pos2(start.x, rows[0].top() - NEW_TRACK_REACH);
    fixture.frame(vec![moved(start)]).frame(vec![press(start)]).frame(vec![moved(middle)]).idle(2);
    assert_eq!(model.borrow().clips.iter().find(|clip| clip.0 == ALPHA).unwrap().1, V2, "the preview moved the clip to the other row");
    fixture.frame(vec![moved(outside)]).idle(2);
    assert!(
        clip_events(&seen.borrow()).iter().any(|event| matches!(event, EditEvent::Update { value, .. } if track_fields(value) == Some((0, true)))),
        "the move keeps reporting after the preview moved it"
    );
    fixture.frame(vec![release(outside)]).idle(2);
    assert_eq!(committed(&seen.borrow()).map(|(_, new_track)| new_track), Some(true), "the move commits after leaving its original row");
    assert!(
        clip_events(&seen.borrow()).iter().any(
            |event| matches!(event, EditEvent::Commit { after: ClipEdit::Move { clips, .. }, .. } if clips.contains(&ALPHA) && clips.contains(&BETA))
        ),
        "the move carries the host's linked selection"
    );
}

/// The rects of the track rows by name: V2, V1, A1.
fn rows(fixture: &Fixture) -> Vec<Rect> {
    let tree = fixture.tree();
    ["V2", "V1", "A1"]
        .into_iter()
        .filter_map(|name| fixture.by_role(Role::ROW).into_iter().find(|row| tree.name_of(row.node) == Some(name)).map(|row| row.rect))
        .collect()
}

/// The rect of the track row named `name`.
fn row_named(fixture: &Fixture, name: &str) -> Rect {
    let tree = fixture.tree();
    fixture.by_role(Role::ROW).into_iter().find(|row| tree.name_of(row.node) == Some(name)).unwrap_or_else(|| panic!("row {name} is shown")).rect
}

/// The rect of the pane named `name`.
fn pane(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("the {name} pane shows")).rect
}

fn clip_rect(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("clip {name} is in view")).rect
}

fn clip_events(seen: &Seen) -> Vec<EditEvent<ClipEdit>> {
    seen.edits.iter().filter_map(|edit| if let TimelineEdit::Clip(event) = edit { Some(event.clone()) } else { None }).collect()
}

/// The track fields of a move edit.
fn track_fields(edit: &ClipEdit) -> Option<(i32, bool)> {
    match edit {
        ClipEdit::Move { track_delta, new_track, .. } => Some((*track_delta, *new_track)),
        _ => None,
    }
}

fn committed(seen: &Seen) -> Option<(i32, bool)> {
    clip_events(seen).iter().rev().find_map(|event| match event {
        EditEvent::Commit { after, .. } => track_fields(after),
        _ => None,
    })
}

/// How far past the last track of a kind a drop is aimed.
const NEW_TRACK_REACH: f32 = 6.0;
/// The video pane's height as a share of V2 and V1 together, when it is shortened.
const SHORT_PANE: f32 = 0.75;
/// How far past the divider, or inside a pane's top, a drop is aimed.
const DIVIDER_CLEAR: f32 = 4.0;
/// A wheel turn of this many times V2 and V1 together scrolls a pane to its end.
const SCROLL_PAST: f32 = 4.0;

/// A clip dragged to another track of its kind moves there, and the move shows the change while it runs. Over the other
/// kind it stays, and past the last track of its kind a drop adds one: below the last audio track, above the top video
/// track. A pane too short for its rows scrolls: the part of a row scrolled out of its pane takes no drop, and scrolled
/// to its top the video pane keeps room above its top row for a drop that adds a track.
#[trial]
fn a_clip_dragged_to_another_track_of_its_kind_moves_there() {
    let (mut fixture, _, seen) = panel(Vec::new(), Vec::new());
    fixture.root_value(TimelineLook::Video).settle();
    let rows = rows(&fixture);
    assert_eq!(rows.len(), 3, "V2, V1 and A1 are rows: {rows:?}");
    let alpha = clip_rect(&fixture, "alpha");

    let to = |y: f32| alpha.center() + vec2(0.0, y - alpha.center().y);
    fixture.drag_at(alpha.center(), to(rows[0].center().y) - alpha.center());
    assert_eq!(committed(&seen.borrow()), Some((1, false)), "V1 to V2 is one row away from the divider");
    let previewed =
        clip_events(&seen.borrow()).iter().any(|event| matches!(event, EditEvent::Update { value, .. } if track_fields(value) == Some((1, false))));
    assert!(previewed, "the track change shows before the drop");

    seen.borrow_mut().edits.clear();
    let alpha = clip_rect(&fixture, "alpha");
    fixture.drag_at(alpha.center(), to(rows[2].center().y) - alpha.center());
    assert_eq!(committed(&seen.borrow()), Some((0, false)), "a video clip over an audio row stays");

    seen.borrow_mut().edits.clear();
    let beta = clip_rect(&fixture, "beta");
    fixture.drag_at(beta.center(), vec2(0.0, rows[2].bottom() + 6.0 - beta.center().y));
    assert_eq!(committed(&seen.borrow()), Some((0, true)), "below the last audio track a drop adds one");

    seen.borrow_mut().edits.clear();
    let alpha = clip_rect(&fixture, "alpha");
    fixture.drag_at(alpha.center(), vec2(0.0, rows[0].top() - NEW_TRACK_REACH - alpha.center().y));
    assert_eq!(committed(&seen.borrow()).map(|(_, new_track)| new_track), Some(true), "above the top video track a drop adds one");

    // The divider shortens the video pane below V2 and V1 together: V1 stands at its foot, V2 partly hidden above.
    let both = rows[0].height() + rows[1].height();
    let room = pane(&fixture, "Video").height() + pane(&fixture, "Audio").height();
    seen.borrow_mut().divider = Some(both * SHORT_PANE / room);
    fixture.settle();
    let video = pane(&fixture, "Video");
    assert!(video.height() < both, "premise: the video pane is too short for V2 and V1: {video:?}");

    // Scrolled up by half a row, V1's foot hides under the divider, over the audio pane's top.
    let v1 = row_named(&fixture, "V1");
    fixture.frame(vec![moved(video.center()), wheel(v1.height() / 2.0)]);
    fixture.settle();
    let below = pane(&fixture, "Audio").top() + DIVIDER_CLEAR;
    let v1_top = row_named(&fixture, "V1").top();
    assert!(
        v1_top > v1.top() && v1_top + v1.height() > below,
        "premise: V1's hidden foot reaches past the divider to {below}: V1 from {v1:?} to {v1_top}"
    );
    seen.borrow_mut().edits.clear();
    let gamma = clip_rect(&fixture, "gamma").intersect(video);
    fixture.drag_at(gamma.center(), vec2(0.0, below - gamma.center().y));
    assert_eq!(committed(&seen.borrow()), Some((0, false)), "below the divider the audio row takes the pointer, not V1's hidden foot");

    // Scrolled to its top, the full video pane shows room above V2.
    fixture.frame(vec![moved(video.center()), wheel(both * SCROLL_PAST)]);
    fixture.settle();
    seen.borrow_mut().edits.clear();
    let gamma = clip_rect(&fixture, "gamma").intersect(video);
    assert!(gamma.height() > 0.0, "premise: gamma still shows in the video pane: {gamma:?}");
    fixture.drag_at(gamma.center(), vec2(0.0, video.top() + DIVIDER_CLEAR - gamma.center().y));
    assert_eq!(committed(&seen.borrow()).map(|(_, new_track)| new_track), Some(true), "the room above V2 at the pane's top adds a track");
}

//! The Timeline panel: resizing rows, the headers, the ruler and the lanes on one time origin, the lane's gestures as
//! the panel reports them, drops over the panes and the panes' bound scroll.

use std::any::Any;
use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{ColumnKey, EditEvent, IconId, SelectionChange};
use craft_timeline::ui::{
    ClipFace, ContextTarget, DropPreview, TimeAxis, Timeline, TimelineDrop, TimelineEdit, TimelineRow, TimelineTool, TrackSwitch,
};
use craft_timeline::ui::{HeaderLayout, SwitchFaces, stack};
use craft_timeline::{
    ActionId, ActionKind, ClipEdge, ClipEdit, ClipId, ClipInfo, EditPointInfo, MasterVolume, SourcePatch, TimeRange, TimelineModel, TrackAction,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView, TrackId, TrackInfo, TrackKind, TrackPane, TrimKind};
use craft_ui::buttons::{Button, IconButton, SwitchTones, ToggleButton};
use craft_ui::contract::{DragPreview, OsFiles, Props as _, Role, Show as _};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::pointer::{middle, moved, secondary, wheel};
use craft_ui::testing::{Fixture, Frames, Target, trial};
use egui::{CursorIcon, Key, Modifiers, Pos2, Rect, Ui, Vec2};

const RATE: FrameRate = FrameRate::FPS_29_97;

fn secs(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

fn span(from: f64, to: f64) -> TimeRange {
    TimeRange::from_bounds(secs(from), secs(to))
}

// The Timeline panel over a model of tracks, one clip in V1 and one in A1.

const V1: TrackId = TrackId(1);
const V2: TrackId = TrackId(2);
const A1: TrackId = TrackId(3);
/// The panel's room.
const PANEL_ROOM: Vec2 = Vec2::new(900.0, 500.0);
/// Where every clip of the sequence starts.
const CLIP_START_SECONDS: f64 = 2.0;
/// The time the panel's view shows per second of room.
const PANEL_POINTS_PER_SECOND: f64 = 20.0;
/// The range and step of the Mix row's master volume.
const MASTER_RANGE: RangeInclusive<f32> = -60.0..=12.0;
const MASTER_STEP: f32 = 0.1;

/// What a drag from a host's bin carries onto the panes.
#[derive(Clone, Debug, PartialEq)]
struct Item(&'static str);

/// The clip faces a `ClipContent` was handed, by clip.
type Faces = Rc<RefCell<Vec<(ClipId, ClipFace)>>>;

/// The transitions a `TransitionContent` was handed, with where each stands.
type Places = Rc<RefCell<Vec<(craft_timeline::ui::TransitionPlace, craft_timeline::ui::TransitionInfo)>>>;

struct Sequence {
    tracks: Vec<(TrackId, TrackKind, String)>,
    master: Option<f32>,
    view: TimeView,
    playhead: Tick,
    selection: Vec<ClipId>,
    /// The selected edit points.
    picked: Vec<EditPointInfo>,
    /// The clips that are switched off.
    disabled: Vec<ClipId>,
    edits: Vec<TimelineEdit>,
    /// Every clip, named "Clip": its id, its track and its place.
    clips: Vec<(ClipId, TrackId, TimeRange)>,
    /// The whole media under a clip, on the timeline; none for the clips not named.
    media: Vec<(ClipId, TimeRange)>,
    /// The locked tracks.
    locked: Vec<TrackId>,
    /// Every track's height; the kind's default with `None`.
    height: Option<f32>,
    /// The height of each of these tracks, over `height`.
    heights: Vec<(TrackId, f32)>,
    /// The host sets the heights the panel reports, as it reports them.
    sizes_tracks: bool,
    /// The track that receives a source track.
    source_patch: Option<TrackId>,
    /// The host buttons in each track's header.
    actions: Vec<(TrackId, &'static [TrackAction<'static>])>,
    /// The saved vertical scroll of the video and the audio pane; the panes are bound to it with `Some`.
    scroll: Option<[f32; 2]>,
    /// The clips whose edits the app refuses (a linked partner on a locked track).
    refused: Vec<ClipId>,
    tool: TimelineTool,
    no_modifier_trims: bool,
    move_short_clips: bool,
    rate: FrameRate,
    /// Whether the panes take drops of items and of files, with a bin's item to drag shown over the panel.
    drops: bool,
    /// Whether an item dragged over a row previews a transition's span over its time, not a placeholder.
    span_drops: bool,
    /// Where the panel's content painter records the faces it is handed.
    faces: Option<Faces>,
    /// Where the panel's transition painter records what it is handed; `None` leaves the panel's own boxes.
    places: Option<Places>,
    /// The host's own automation parts for switch columns (`Timeline::switch_parts`).
    switch_parts: Vec<(ColumnKey, &'static str)>,
    /// The rows and the axis of the latest pass that ran the panel's body.
    rows: Vec<TimelineRow>,
    axis: Option<TimeAxis>,
    /// The toolbar has the host's own lead button (`timeline.nest`); its clicks the panel reported.
    lead: bool,
    lead_clicks: usize,
    /// The passes the panel reported text in the large timecode that is not a time.
    timecode_errors: usize,
    markers: Vec<craft_timeline::Marker>,
    /// The transitions over V1's cuts.
    transitions: Vec<craft_timeline::ui::TransitionInfo>,
    /// The clips whose start is a through edit.
    through_edits: Vec<ClipId>,
    /// Mark In and Mark Out.
    in_out: (Option<Tick>, Option<Tick>),
    /// `clips` and `transitions` return only what the asked range holds, as a host's do.
    cull: bool,
    /// A second header line under each track's name.
    detail: Option<&'static str>,
    /// Whether snapping is on.
    snap: bool,
    /// Whether the playhead snaps too.
    snap_playhead: bool,
}

impl TimelineModel for Sequence {
    fn duration(&self) -> Tick {
        secs(30.0)
    }

    fn format(&self) -> TimeFormat {
        TimeFormat::timecode(self.rate)
    }

    fn playhead(&self) -> Tick {
        self.playhead
    }

    fn markers(&self) -> &[craft_timeline::Marker] {
        &self.markers
    }

    fn edit_point_selection(&self) -> Vec<EditPointInfo> {
        self.picked.clone()
    }

    fn in_out(&self) -> (Option<Tick>, Option<Tick>) {
        self.in_out
    }

    fn transitions(&self, track: TrackId, visible: TimeRange) -> Vec<craft_timeline::ui::TransitionInfo> {
        let shown = |info: &&craft_timeline::ui::TransitionInfo| track == V1 && (!self.cull || info.span.overlaps(&visible));
        self.transitions.iter().filter(shown).cloned().collect()
    }

    fn through_edits(&self, track: TrackId, _: TimeRange) -> Vec<ClipId> {
        self.clips.iter().filter(|(id, on, _)| *on == track && self.through_edits.contains(id)).map(|(id, _, _)| *id).collect()
    }

    fn view(&mut self) -> &mut TimeView {
        &mut self.view
    }

    fn tracks(&self) -> Vec<TrackInfo<'_>> {
        self.tracks
            .iter()
            .map(|(id, kind, name)| TrackInfo {
                id: *id,
                kind: *kind,
                name,
                height: self.heights.iter().find(|(track, _)| track == id).map(|(_, height)| *height).or(self.height),
                depth: 0,
                label: None,
                locked: Some(self.locked.contains(id)),
                targeted: Some(true),
                sync_lock: None,
                enabled: Some(true),
                muted: (*kind == TrackKind::Audio).then_some(false),
                solo: (*kind == TrackKind::Audio).then_some(false),
                source_patch: (self.source_patch == Some(*id)).then(|| SourcePatch::new(PATCHED_SOURCE, true)),
                actions: self.actions.iter().find(|(track, _)| track == id).map(|(_, actions)| *actions).unwrap_or(&[]),
                detail: self.detail,
                custom: None,
            })
            .collect()
    }

    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
        self.clips
            .iter()
            .filter(|(_, on, range)| *on == track && (!self.cull || range.overlaps(&visible)))
            .map(|&(id, track, range)| {
                let source = self.media.iter().find(|(clip, _)| *clip == id).map(|(_, media)| *media);
                ClipInfo { id, track, range, name: "Clip", label: None, enabled: !self.disabled.contains(&id), source, ..Default::default() }
            })
            .collect()
    }

    fn selection(&self) -> &[ClipId] {
        &self.selection
    }

    fn master_volume(&self) -> Option<MasterVolume> {
        self.master.map(|db| MasterVolume::new(db, MASTER_RANGE, MASTER_STEP))
    }

    fn pane_scroll(&mut self, pane: TrackPane) -> Option<&mut f32> {
        let scroll = self.scroll.as_mut()?;
        match pane {
            TrackPane::Video => Some(&mut scroll[0]),
            TrackPane::Audio => Some(&mut scroll[1]),
            _ => None,
        }
    }

    fn allows(&self, edit: &ClipEdit) -> bool {
        match edit {
            ClipEdit::Move { clips, .. } => !clips.iter().any(|clip| self.refused.contains(clip)),
            ClipEdit::Trim { clip, .. } | ClipEdit::Slip { clip, .. } | ClipEdit::Slide { clip, .. } => !self.refused.contains(clip),
            _ => true,
        }
    }
}

/// The name of the source track the patched track receives.
const PATCHED_SOURCE: &str = "S1";

/// One pass of the panel over `sequence`, as a host shows it: the bin's item first when the panes take drops, then the
/// panel; the host applies the selection and the playhead the panel reports and keeps every edit.
fn show(sequence: &RefCell<Sequence>, ui: &mut Ui) {
    let mut sequence = sequence.borrow_mut();
    if sequence.drops {
        let _ = IconButton::new(IconSpec::svg(IconId::new("clip")))
            .label(ITEM_LABEL)
            .drag_source(Item(ITEM), DragPreview::frame(Vec2::splat(ITEM_PREVIEW), None))
            .show(ui);
    }
    let (tool, no_modifier_trims, drops, faces) = (sequence.tool, sequence.no_modifier_trims, sequence.drops, sequence.faces.clone());
    let move_short_clips = sequence.move_short_clips;
    let (switch_parts, places) = (sequence.switch_parts.clone(), sequence.places.clone());
    let (lead, span_drops, snap, snap_playhead) = (sequence.lead, sequence.span_drops, sequence.snap, sequence.snap_playhead);
    // Keyed as a host keys it, so each track row carries its track key.
    let mut timeline = Timeline::new("Timeline", &mut *sequence)
        .automation_key("timeline")
        .snap(snap)
        .snap_playhead(snap_playhead)
        .tool(tool)
        .no_modifier_trims(no_modifier_trims)
        .move_short_clips(move_short_clips)
        .switch_parts(switch_parts);
    if let Some(faces) = faces {
        timeline = timeline.content(move |_, face, _, clip| faces.borrow_mut().push((clip.id, face.clone())));
    }
    if let Some(places) = places {
        timeline = timeline.transition_content(move |_, place, info| places.borrow_mut().push((*place, info.clone())));
    }
    if lead {
        timeline = timeline.toolbar_lead(|ui: &mut Ui| vec![Button::new("Nest").automation_key("timeline.nest").show(ui).response]);
    }
    if drops {
        // A picture takes no audio row: the rule refuses A1.
        timeline = timeline
            .drops::<Item>(move |hover| {
                (hover.track != Some(A1)).then(|| match hover.track {
                    Some(track) if span_drops => {
                        DropPreview::span(track, TimeRange::from_bounds(hover.at, hover.at + secs(1.0)), hover.at, "Start at Cut")
                    }
                    _ => DropPreview::placeholder(hover.track, hover.at, "Item"),
                })
            })
            .drops::<OsFiles>(|hover| (hover.track != Some(A1)).then(|| DropPreview::placeholder(hover.track, hover.at, "Files")));
    }
    let out = timeline.show(ui);
    let lead_clicks = out.toolbar.as_ref().map_or(0, |toolbar| toolbar.lead.iter().filter(|lead| lead.clicked()).count());
    sequence.lead_clicks += lead_clicks;
    sequence.timecode_errors += usize::from(out.timecode_error.is_some());
    for edit in &out.edits {
        match edit {
            TimelineEdit::Select { change: SelectionChange::Set(clips), .. } => sequence.selection = clips.clone(),
            TimelineEdit::Select { change: SelectionChange::Clear, .. } => sequence.selection.clear(),
            TimelineEdit::Select { change: SelectionChange::Toggle(clip), .. } => match sequence.selection.iter().position(|id| id == clip) {
                Some(at) => {
                    sequence.selection.remove(at);
                }
                None => sequence.selection.push(*clip),
            },
            // The ruler leaves the playhead out of a scrub's snap targets by the time it scrubbed to, so the model's
            // playhead follows the scrub as a host's does.
            TimelineEdit::Playhead(event) => {
                if let Some(at) = event.landed() {
                    sequence.playhead = *at;
                }
            }
            TimelineEdit::TrackHeight { track, height, from } if sequence.sizes_tracks => {
                let height = height.value().copied().unwrap_or(*from);
                sequence.heights.retain(|(id, _)| id != track);
                sequence.heights.push((*track, height));
            }
            _ => {}
        }
    }
    if out.axis.is_some() {
        sequence.rows = out.rows;
        sequence.axis = out.axis;
    }
    sequence.edits.extend(out.edits);
}

/// The bin item a drop trial drags, its name and its preview's size.
const ITEM: &str = "shot";
const ITEM_LABEL: &str = "Bin item";
const ITEM_PREVIEW: f32 = 40.0;

struct Panel {
    fixture: Fixture,
    sequence: Rc<RefCell<Sequence>>,
}

fn panel_with(tracks: Vec<(TrackId, TrackKind, String)>, master: Option<f32>) -> Panel {
    let sequence = Rc::new(RefCell::new(Sequence {
        tracks,
        master,
        view: TimeView::new(Tick::ZERO, PANEL_POINTS_PER_SECOND),
        playhead: Tick::ZERO,
        selection: Vec::new(),
        disabled: Vec::new(),
        edits: Vec::new(),
        clips: vec![(ClipId(1), V1, span(CLIP_START_SECONDS, 6.0)), (ClipId(2), A1, span(CLIP_START_SECONDS, 6.0))],
        media: Vec::new(),
        picked: Vec::new(),
        locked: Vec::new(),
        height: None,
        heights: Vec::new(),
        sizes_tracks: false,
        source_patch: None,
        actions: Vec::new(),
        scroll: None,
        refused: Vec::new(),
        tool: TimelineTool::Selection,
        no_modifier_trims: false,
        move_short_clips: false,
        rate: RATE,
        drops: false,
        span_drops: false,
        faces: None,
        places: None,
        switch_parts: Vec::new(),
        rows: Vec::new(),
        axis: None,
        lead: false,
        lead_clicks: 0,
        timecode_errors: 0,
        markers: Vec::new(),
        transitions: Vec::new(),
        through_edits: Vec::new(),
        in_out: (None, None),
        cull: false,
        detail: None,
        snap: false,
        snap_playhead: true,
    }));
    let shown = sequence.clone();
    let mut fixture = Fixture::new(move |ui| show(&shown, ui));
    fixture.room(PANEL_ROOM);
    fixture.settle();
    Panel { fixture, sequence }
}

fn named(tracks: &[(TrackId, TrackKind, &str)]) -> Vec<(TrackId, TrackKind, String)> {
    tracks.iter().map(|(id, kind, name)| (*id, *kind, (*name).to_owned())).collect()
}

/// V2 and V1 over A1.
fn panel() -> Panel {
    panel_with(named(&[(V2, TrackKind::Video, "V2"), (V1, TrackKind::Video, "V1"), (A1, TrackKind::Audio, "A1")]), None)
}

/// The key that names one node on screen, as its target.
fn keyed_target(fixture: &Fixture, key: &str) -> Target {
    let keyed = fixture.tree().find_key(key);
    let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
    fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
}

/// The host's own lead button in the toolbar reaches the host: a click on it is in the toolbar's lead responses.
#[trial]
fn a_click_on_a_lead_member_reaches_the_host() {
    let mut panel = panel();
    panel.sequence.borrow_mut().lead = true;
    panel.fixture.settle();
    let nest = keyed_target(&panel.fixture, "timeline.nest");
    panel.fixture.click(&nest).settle();
    assert!(panel.sequence.borrow().lead_clicks > 0, "the lead button's click reached the host");
}

/// A sequence marker and its end are keyed under the panel's own key, `<key>.marker.<id>` and `<key>.markerEnd.<id>`,
/// not under the marker strip's.
#[trial]
fn markers_are_keyed_under_the_panel() {
    let mut panel = panel();
    let marker = craft_timeline::Marker {
        id: craft_timeline::MarkerId(7),
        start: secs(3.0),
        duration: secs(2.0),
        name: "Cue".into(),
        ..craft_timeline::Marker::default()
    };
    panel.sequence.borrow_mut().markers = vec![marker];
    panel.fixture.settle();
    let flag = keyed_target(&panel.fixture, "timeline.marker.7");
    let end = keyed_target(&panel.fixture, "timeline.markerEnd.7");
    assert!(flag.rect.left() < end.rect.left(), "the end ({:?}) is after the marker's flag ({:?})", end.rect, flag.rect);
    assert!(panel.fixture.tree().find_key("timeline.markers.marker.7").is_empty(), "no key under the strip's own beside it");
}

/// A through edit the model lists is marked at its clip's start and keyed `<key>.throughEdit.<clip>`, on the cut; a
/// cut the model does not list has no mark.
#[trial]
fn a_listed_through_edit_is_marked_on_its_cut() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0)), (ClipId(3), V1, span(6.0, 10.0)), (ClipId(4), V1, span(10.0, 14.0))];
        sequence.through_edits = vec![ClipId(3)];
    });
    let mark = keyed_target(&panel.fixture, "timeline.throughEdit.3").rect;
    let cut = panel.at(V1, 6.0);
    assert!(mark.left() < cut.x && mark.right() > cut.x, "the mark {mark:?} straddles the cut at {cut:?}");
    assert!(panel.row("V1").contains_rect(mark), "the mark {mark:?} lies on V1's row");
    let tree = panel.fixture.tree();
    assert!(tree.find_key("timeline.throughEdit.4").is_empty(), "the cut at clip 4 is not listed and has no mark");
    assert!(tree.find_key("timeline.throughEdit.1").is_empty(), "clip 1 is not listed and has no mark");
}

/// The panel's `<key>.tracks` node covers the lanes, below the ruler over them, so a drop on it lands on a track and not
/// on the ruler.
#[trial]
fn the_tracks_node_starts_below_the_ruler() {
    let panel = panel();
    let tracks = keyed_target(&panel.fixture, "timeline.tracks");
    let ruler = panel.ruler();
    assert!(tracks.rect.top() >= ruler.rect.bottom(), "the tracks ({:?}) start at or below the ruler ({:?})", tracks.rect, ruler.rect);
    let v1 = panel.in_row("Clip", panel.row("V1"));
    assert!(tracks.rect.contains(v1.rect.center()), "the tracks ({:?}) cover a clip's lane ({:?})", tracks.rect, v1.rect);
}

/// Text typed in the large timecode that is not a time reaches the host as the panel's error, and moves no playhead.
#[trial]
fn a_bad_time_in_the_timecode_reaches_the_host_as_an_error() {
    let mut panel = panel();
    let field = keyed_target(&panel.fixture, "timeline.timecode");
    panel.fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("zz").key(Key::Enter, Modifiers::NONE).settle();
    let sequence = panel.sequence.borrow();
    assert!(sequence.timecode_errors > 0, "the bad time reached the host as an error");
    assert!(!sequence.edits.iter().any(|edit| matches!(edit, TimelineEdit::Playhead(_))), "nothing was committed: {:?}", sequence.edits);
}

/// The video track `n` of [`many`]: V1 and V2 are the constants.
fn video(n: u64) -> TrackId {
    match n {
        1 => V1,
        2 => V2,
        _ => TrackId(100 + n),
    }
}

/// The audio track `n` of [`many`]: A1 is the constant.
fn audio(n: u64) -> TrackId {
    if n == 1 { A1 } else { TrackId(200 + n) }
}

/// `videos` video tracks, the last one on top, over `audios` audio tracks: enough of each to overflow its pane.
fn many(videos: u64, audios: u64) -> Vec<(TrackId, TrackKind, String)> {
    let video_tracks = (1..=videos).rev().map(|n| (video(n), TrackKind::Video, format!("V{n}")));
    video_tracks.chain((1..=audios).map(|n| (audio(n), TrackKind::Audio, format!("A{n}")))).collect()
}

/// Where the lane of `track` shows `seconds`, at the row's middle, in the latest pass of `sequence`'s panel.
fn point(sequence: &Sequence, track: TrackId, seconds: f64) -> Pos2 {
    let row = sequence.rows.iter().find(|row| row.track == track).unwrap_or_else(|| panic!("track {track:?} is shown"));
    let axis = sequence.axis.expect("the panel ran its body");
    Pos2::new(axis.x_of(secs(seconds), row.lane_left), row.rect.center().y)
}

/// The drops the panel reported to `sequence`.
fn dropped(sequence: &Sequence) -> Vec<TimelineDrop<Arc<dyn Any + Send + Sync>>> {
    sequence.edits.iter().filter_map(|edit| if let TimelineEdit::Drop(drop) = edit { Some(drop.clone()) } else { None }).collect()
}

impl Panel {
    /// Changes the model, then lets the panel settle on it.
    fn set(&mut self, change: impl FnOnce(&mut Sequence)) {
        change(&mut self.sequence.borrow_mut());
        self.fixture.settle();
    }

    /// Forgets the edits reported so far.
    fn clear(&self) {
        self.sequence.borrow_mut().edits.clear();
    }

    /// The row the panel showed `track` in, in its latest pass.
    fn shown_row(&self, track: TrackId) -> TimelineRow {
        self.sequence.borrow().rows.iter().find(|row| row.track == track).cloned().unwrap_or_else(|| panic!("track {track:?} is shown"))
    }

    /// Where the lane of `track` shows `seconds`, at the row's middle.
    fn at(&self, track: TrackId, seconds: f64) -> Pos2 {
        point(&self.sequence.borrow(), track, seconds)
    }

    /// A secondary click at `at`, with the modifiers the fixture holds.
    fn secondary_click(&mut self, at: Pos2) {
        self.fixture.frame(vec![moved(at)]);
        self.fixture.frame(vec![secondary(at, true)]);
        self.fixture.frame(vec![secondary(at, false)]);
        self.fixture.frame(Vec::new());
    }

    /// A middle-button drag from `from` by `by`, in four steps.
    fn middle_drag(&mut self, from: Pos2, by: Vec2) {
        self.fixture.frame(vec![moved(from)]);
        self.fixture.frame(vec![middle(from, true)]);
        for step in 1..=4 {
            self.fixture.frame(vec![moved(from + by * (step as f32 / 4.0))]);
        }
        self.fixture.frame(vec![middle(from + by, false)]);
        self.fixture.frame(Vec::new());
    }

    fn escape(&mut self) {
        self.fixture.key(Key::Escape, Modifiers::NONE);
    }

    fn selection(&self) -> Vec<ClipId> {
        let mut selection = self.sequence.borrow().selection.clone();
        selection.sort();
        selection
    }

    fn clip_events(&self) -> Vec<EditEvent<ClipEdit>> {
        self.edits().into_iter().filter_map(|edit| if let TimelineEdit::Clip(event) = edit { Some(event) } else { None }).collect()
    }

    fn commits(&self) -> usize {
        self.clip_events().iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count()
    }

    fn updates(&self) -> usize {
        self.clip_events().iter().filter(|event| matches!(event, EditEvent::Update { .. })).count()
    }

    /// The clips of the last committed move, in id order.
    fn committed_move(&self) -> Option<Vec<ClipId>> {
        self.clip_events().into_iter().rev().find_map(|event| match event {
            EditEvent::Commit { after: ClipEdit::Move { mut clips, .. }, .. } => {
                clips.sort();
                Some(clips)
            }
            _ => None,
        })
    }

    /// The delta of the last committed slip.
    fn committed_slip(&self) -> Option<Tick> {
        self.clip_events().into_iter().rev().find_map(|event| match event {
            EditEvent::Commit { after: ClipEdit::Slip { delta, .. }, .. } => Some(delta),
            _ => None,
        })
    }

    /// What the reported context menus asked about: the track and the target.
    fn menus(&self) -> Vec<(Option<TrackId>, Option<ContextTarget>)> {
        self.edits()
            .into_iter()
            .filter_map(|edit| match edit {
                TimelineEdit::ContextMenu { track, target, .. } => Some((track, target)),
                _ => None,
            })
            .collect()
    }

    fn switches(&self) -> usize {
        self.edits().iter().filter(|edit| matches!(edit, TimelineEdit::Switch { .. })).count()
    }

    /// The reported header button clicks: the track, the action, the anchor and whether it was secondary.
    fn track_actions(&self) -> Vec<(TrackId, ActionId, Rect, bool)> {
        self.edits()
            .into_iter()
            .filter_map(|edit| match edit {
                TimelineEdit::TrackAction { track, action, anchor, secondary, .. } => Some((track, action, anchor, secondary)),
                _ => None,
            })
            .collect()
    }

    /// The row of the track called `name`: of the nodes with that name, the widest (the row spans the header and the lane).
    fn row(&self, name: &str) -> Rect {
        let tree = self.fixture.tree();
        tree.keys()
            .into_iter()
            .filter(|key| tree.name_of(*key) == Some(name))
            .filter_map(|key| self.fixture.target(key))
            .map(|target| target.rect)
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .unwrap_or_else(|| panic!("no row named {name}"))
    }

    /// The ruler: the slider named Overview.
    fn ruler(&self) -> Target {
        let tree = self.fixture.tree();
        self.fixture
            .by_role(Role::SLIDER)
            .into_iter()
            .find(|target| tree.name_of(target.node) == Some("Overview"))
            .expect("the ruler is a slider named Overview")
    }

    /// The node whose name contains `name` and which lies inside `row`.
    fn in_row(&self, name: &str, row: Rect) -> Target {
        let tree = self.fixture.tree();
        tree.keys()
            .into_iter()
            .filter(|key| tree.name_of(*key).is_some_and(|label| label.contains(name)))
            .filter_map(|key| self.fixture.target(key))
            .find(|target| row.contains(target.center()))
            .unwrap_or_else(|| panic!("no node named {name} in {row:?}"))
    }

    fn edits(&self) -> Vec<TimelineEdit> {
        self.sequence.borrow().edits.clone()
    }

    fn heights(&self) -> Vec<(TrackId, f32)> {
        self.edits()
            .into_iter()
            .filter_map(|edit| match edit {
                TimelineEdit::TrackHeight { track, height, .. } => height.value().map(|height| (track, *height)),
                _ => None,
            })
            .collect()
    }
}

/// Every edit of a row's resize carries the height the row had before the drag, which a cancelled drag goes back to,
/// while the height it proposes moves away from it.
#[trial]
fn a_resize_reports_the_height_it_started_from() {
    let mut panel = panel();
    let a1 = panel.row("A1");
    let edge = panel.in_row("Drag to change the height of A1", a1);
    panel.fixture.drag(&edge, Vec2::new(0.0, RESIZE_TRAVEL));
    let resizes: Vec<(f32, Option<f32>)> = panel
        .edits()
        .into_iter()
        .filter_map(|edit| match edit {
            TimelineEdit::TrackHeight { track, height, from, .. } if track == A1 => Some((from, height.value().copied())),
            _ => None,
        })
        .collect();
    assert!(!resizes.is_empty(), "the drag resized A1");
    for (from, _) in &resizes {
        assert!((from - a1.height()).abs() < SLACK, "each edit starts from the row's height {}: {resizes:?}", a1.height());
    }
    let last = resizes.last().and_then(|(_, height)| *height).unwrap_or(0.0);
    assert!(last > a1.height() + SLACK, "the proposed height moved away from where it started: {resizes:?}");
}

/// A row resizes from its own height: video rows grow upward, so an edge dragged up adds height, and the top video row
/// has a top edge.
#[trial]
fn rows_resize_from_their_height_and_video_rows_grow_upward() {
    let mut panel = panel();
    let a1 = panel.row("A1");
    let edge = panel.in_row("Drag to change the height of A1", a1);
    panel.fixture.drag(&edge, Vec2::new(0.0, RESIZE_TRAVEL));
    let got = panel.heights();
    assert_eq!(got.last().map(|(track, _)| *track), Some(A1), "{got:?}");
    assert!((got.last().map_or(0.0, |(_, height)| *height) - (a1.height() + RESIZE_TRAVEL)).abs() < SLACK, "{got:?} from {}", a1.height());

    let mut panel = self::panel();
    let v1 = panel.row("V1");
    let edge = panel.in_row("Drag to change the height of V1", v1);
    panel.fixture.drag(&edge, Vec2::new(0.0, -RESIZE_TRAVEL));
    let got = panel.heights();
    assert!((got.last().map_or(0.0, |(_, height)| *height) - (v1.height() + RESIZE_TRAVEL)).abs() < SLACK, "{got:?} from {}", v1.height());

    let mut panel = self::panel();
    let v2 = panel.row("V2");
    let top = panel.in_row("Drag the top edge to change the height of V2", v2);
    panel.fixture.drag(&top, Vec2::new(0.0, -RESIZE_TRAVEL));
    let got = panel.heights();
    assert_eq!(got.last().map(|(track, _)| *track), Some(V2), "{got:?}");
    assert!((got.last().map_or(0.0, |(_, height)| *height) - (v2.height() + RESIZE_TRAVEL)).abs() < SLACK, "{got:?} from {}", v2.height());
}

/// The bottom edge of the last audio row grabs from either side of its line: a press just below the row resizes it too.
#[trial]
fn the_last_audio_rows_bottom_edge_grabs_from_either_side_of_its_line() {
    let heights_after = |at: fn(Rect) -> Pos2, by: f32| {
        let mut panel = panel();
        let initial = panel.row("A1").height();
        panel.set(|sequence| sequence.height = Some(initial * 2.0));
        let a1 = panel.row("A1");
        panel.fixture.drag_at(at(a1), Vec2::new(0.0, by));
        let got = panel.heights();
        (a1.height(), got.last().copied())
    };
    let (from, below) = heights_after(|row| Pos2::new(row.center().x, row.bottom() + 1.0), RESIZE_TRAVEL);
    assert_eq!(below.map(|(track, _)| track), Some(A1), "a press below the line resizes the last audio row");
    assert!(below.is_some_and(|(_, height)| height > from + SLACK), "dragging down from below the line makes it taller: {below:?} from {from}");
    let (from, inside) = heights_after(|row| Pos2::new(row.center().x, row.bottom() - 1.0), -RESIZE_TRAVEL);
    assert!(inside.is_some_and(|(_, height)| height < from - SLACK), "dragging up from inside the line makes it shorter: {inside:?} from {from}");
}

/// The distance a height edge is dragged in the resize trial.
const RESIZE_TRAVEL: f32 = 10.0;

/// The rounding slack of a measured point.
pub(crate) const SLACK: f32 = 0.5;

/// The ruler and the lanes share one time origin: the ruler starts where the lanes do and spans the time area, so a clip
/// sits under its time on the ruler. The headers hold only the switches some track has: no track here has a sync lock.
#[trial]
fn the_ruler_starts_where_the_lanes_do_and_the_headers_hold_only_switches_some_track_has() {
    let panel = panel();
    let tree = panel.fixture.tree();
    let ruler = panel.ruler();
    assert!(ruler.rect.width() > PANEL_ROOM.x / 2.0, "the ruler spans the time area: {:?}", ruler.rect);
    let clip = panel.in_row("Clip", panel.row("V1"));
    let at = CLIP_START_SECONDS as f32 * PANEL_POINTS_PER_SECOND as f32;
    assert!(
        (clip.rect.left() - ruler.rect.left() - at).abs() < SLACK,
        "the clip at {CLIP_START_SECONDS} s sits {at} pt from the ruler's start: clip {:?}, ruler {:?}",
        clip.rect,
        ruler.rect
    );
    let named = |words: &str| tree.keys().into_iter().any(|key| tree.name_of(key).is_some_and(|name| name.contains(words)));
    assert!(named("Toggle track targeting"), "every track has a target switch");
    assert!(!named("Toggle Sync Lock"), "no track has a sync lock, so no header has its column");
}

/// A zoom at which a frame is about ten points wide, at the panel's 29.97 fps and at 30 fps, so a span's edges are told
/// apart a frame either way.
pub(crate) const FRAME_POINTS_PER_SECOND: f64 = 300.0;
/// The frames the In/Out trials mark In and Out on: inside the time area at that zoom, before the clips start.
pub(crate) const MARK_IN_FRAME: i64 = 15;
pub(crate) const MARK_OUT_FRAME: i64 = 24;
/// Frames enough for the view's zoom to ease to a new zoom.
const ZOOM_EASE_FRAMES: usize = 60;

/// The filled rects among `shapes` whose left edge is at `x` and that are wider than `least`: the shades of a span
/// that starts there, without the ticks and lines that stand on its edge.
pub(crate) fn fills_from(shapes: &[egui::Shape], x: f32, least: f32) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && (rect.rect.left() - x).abs() < SLACK && rect.rect.width() > least => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// The ruler's band and every lane's wash cover the frames In through Out, the Out frame in: they share both edges, at
/// the bounds of those frames on the axis, and In on Out covers its one frame.
#[trial]
fn the_lanes_wash_and_the_rulers_band_cover_the_frames_in_through_out() {
    let mut panel = panel();
    panel.set(|sequence| sequence.view = TimeView::new(Tick::ZERO, FRAME_POINTS_PER_SECOND));
    panel.fixture.idle(ZOOM_EASE_FRAMES);
    for (first, last) in [(MARK_IN_FRAME, MARK_OUT_FRAME), (MARK_IN_FRAME, MARK_IN_FRAME)] {
        panel.set(|sequence| sequence.in_out = (Some(RATE.tick_of(first)), Some(RATE.tick_of(last))));
        let (rows, axis) = {
            let sequence = panel.sequence.borrow();
            (sequence.rows.clone(), sequence.axis.expect("the panel ran its body"))
        };
        let left = rows.first().expect("the panel shows rows").lane_left;
        let (from, to) = (axis.x_of(RATE.tick_of(first), left), axis.x_of(RATE.tick_of(last + 1), left));
        let fills = fills_from(&panel.fixture.frame_shapes(), from, (to - from) / 2.0);
        let ruler = panel.ruler().rect.expand(SLACK);
        let band = *fills.iter().find(|fill| ruler.contains_rect(**fill)).unwrap_or_else(|| panic!("the ruler shades frames {first}..={last}"));
        assert!(
            (band.left() - from).abs() < SLACK && (band.right() - to).abs() < SLACK,
            "the band {band:?} covers frames {first}..={last}, {from} to {to}"
        );
        for row in &rows {
            let lane = row.rect.expand(SLACK);
            let wash =
                fills.iter().find(|fill| lane.contains_rect(**fill)).unwrap_or_else(|| panic!("{:?} washes frames {first}..={last}", row.track));
            assert!(
                (wash.left() - band.left()).abs() < SLACK && (wash.right() - band.right()).abs() < SLACK,
                "{:?}'s wash {wash:?} and the band {band:?} share both edges",
                row.track
            );
        }
    }
}

/// How far past the marked span's end, in frames, the snap trial's scrub lets go: off every frame, and at the panel's
/// zoom, where a frame is under a point, inside the ruler's snap reach of the span's end and of the Out frame.
const PAST_THE_END_FRAMES: f32 = 1.5;
/// How far right of where it lets go the snap trial's scrub starts.
const SCRUB_TRAVEL: f32 = 40.0;

/// Where a scrub of the panel's ruler that lets go just past the marked span's end lands, the playhead starting at
/// zero, with snapping `snap` and `held` held; `None` when it committed nothing.
fn scrub_past_the_end(panel: &mut Panel, snap: bool, held: Modifiers) -> Option<Tick> {
    panel.set(|sequence| {
        sequence.snap = snap;
        sequence.playhead = Tick::ZERO;
    });
    panel.clear();
    let (left, axis) = {
        let sequence = panel.sequence.borrow();
        (sequence.rows.first().expect("the panel shows rows").lane_left, sequence.axis.expect("the panel ran its body"))
    };
    let end = axis.x_of(RATE.tick_of(MARK_OUT_FRAME + 1), left);
    let frame = axis.x_of(RATE.tick_of(MARK_OUT_FRAME + 2), left) - end;
    let to = Pos2::new(end + frame * PAST_THE_END_FRAMES, panel.ruler().rect.center().y);
    let from = to + Vec2::new(SCRUB_TRAVEL, 0.0);
    panel.fixture.hold(held);
    panel.fixture.drag_at(from, to - from);
    panel.fixture.hold(Modifiers::NONE);
    panel.edits().into_iter().rev().find_map(|edit| match edit {
        TimelineEdit::Playhead(EditEvent::Commit { after, .. }) => Some(after),
        _ => None,
    })
}

/// A scrub let go near Out lands where the ruler's band ends, one frame after the Out mark, whether snapping is on or
/// Shift snaps with it off: the panel's targets and the ruler's own Shift snap read Out as the band does.
#[trial]
fn a_scrub_near_out_lands_where_the_band_ends_with_snapping_on_or_with_shift() {
    let mut panel = panel();
    panel.set(|sequence| sequence.in_out = (Some(RATE.tick_of(MARK_IN_FRAME)), Some(RATE.tick_of(MARK_OUT_FRAME))));
    let snapping = scrub_past_the_end(&mut panel, true, Modifiers::NONE);
    let shift = scrub_past_the_end(&mut panel, false, Modifiers::SHIFT);
    let end = RATE.tick_of(MARK_OUT_FRAME + 1);
    assert_eq!(snapping, Some(end), "with snapping on, the scrub lands where the band ends, the bound after the Out frame");
    assert_eq!(shift, snapping, "with snapping off, Shift lands the scrub where snapping does");
}

/// The playhead stops at a clip's end on any track while it snaps: with snapping on and its own setting on, and with Shift
/// held whatever either says. Otherwise it goes where the pointer does.
#[trial]
fn a_scrub_stops_at_a_clips_end_by_its_setting_or_with_shift() {
    let end = RATE.snap_nearest(secs(7.0));
    let mut panel = panel();
    panel.set(|sequence| sequence.clips = vec![(ClipId(1), V2, TimeRange::from_bounds(Tick::ZERO, end))]);
    let cases = [
        (true, true, Modifiers::NONE, true),
        (true, false, Modifiers::NONE, false),
        (true, false, Modifiers::SHIFT, true),
        (false, true, Modifiers::NONE, false),
        (false, false, Modifiers::SHIFT, true),
    ];
    for (snap, snap_playhead, held, stops) in cases {
        panel.set(|sequence| (sequence.snap, sequence.snap_playhead, sequence.playhead) = (snap, snap_playhead, Tick::ZERO));
        let to = Pos2::new(panel.at(V2, end.seconds()).x + EDGE_INSET, panel.ruler().rect.center().y);
        panel.fixture.hold(held);
        panel.fixture.drag_at(to + Vec2::new(SCRUB_TRAVEL, 0.0), Vec2::new(-SCRUB_TRAVEL, 0.0));
        panel.fixture.hold(Modifiers::NONE);
        let at = panel.sequence.borrow().playhead;
        assert_eq!(at == end, stops, "snapping {snap}, the playhead's {snap_playhead}, {held:?}: {at:?} against {end:?}");
        // the pointer is let go past the clip's end: a playhead that did not stop there followed it, and did not stay behind
        assert!(stops || at > end, "snapping {snap}, the playhead's {snap_playhead}, {held:?}: {at:?} follows the pointer past {end:?}");
        // ...and is under the pointer, to the frame
        let frame = panel.at(V2, (end + RATE.tick_of(1)).seconds()).x - panel.at(V2, end.seconds()).x;
        let off = (panel.at(V2, at.seconds()).x - to.x).abs();
        assert!(
            stops || off <= frame,
            "snapping {snap}, the playhead's {snap_playhead}, {held:?}: {off} points from the pointer, a frame is {frame}"
        );
    }
}

/// Inside a clip, this near one of its edges: within every edge and roll zone the tokens give.
const EDGE_INSET: f32 = 2.0;
/// A drag's travel, past the drag threshold and inside an 80 pt clip.
const DRAG_TRAVEL: f32 = 10.0;
/// A trim's travel, past the drag threshold.
const TRIM_TRAVEL: f32 = 16.0;
/// A move's travel.
const MOVE_TRAVEL: f32 = 30.0;
/// A pointer wobble inside the click threshold.
const WOBBLE: f32 = 1.0;
/// Less than one frame at the panel's zoom (a 29.97 fps frame is two thirds of a point at 20 pt/s).
const OFF_FRAME: f32 = 0.25;
/// How far above the top video row a drop is aimed at the new-track band.
const BAND_REACH: f32 = 10.0;
/// How far a middle drag travels each way.
const PAN_TRAVEL: f32 = 20.0;
/// How far a marquee's corners sit above and below a row's middle.
const MARQUEE_RISE: f32 = 5.0;
/// How many rows the wheel scrolls the pane under a running marquee.
const MARQUEE_SCROLL_ROWS: f32 = 1.25;
/// Tracks per pane in the scroll trials: more than any pane holds.
const SCROLLED_TRACKS: u64 = 16;
/// A saved pane scroll away from both ends, and the step a restored one differs by.
const SAVED_SCROLL: f32 = 100.0;
const RESTORED_STEP: f32 = 20.0;
/// A wheel turn over a pane.
const WHEEL_STEP: f32 = 40.0;
/// A room tall enough for the audio pane to show four rows.
const TALL_ROOM: Vec2 = Vec2::new(900.0, 1000.0);
/// Audio tracks enough to overflow the audio pane of [`TALL_ROOM`] by more than two rows, even at the least height.
const TALL_SCROLLED_TRACKS: u64 = 4 * SCROLLED_TRACKS;
/// A point this far in from a pane's end edge is inside a docked scroll bar and past a thin one.
const WIDE_BAR_REACH: f32 = 9.0;
/// How far in from a pane's end edge, and from an end of its thumb, a grip of that bar is.
const BAR_MIDDLE: f32 = 6.0;
/// How far from its start the last grip of a thumb no longer than its grips let it be is.
const SHORT_THUMB_GRIP: f32 = 6.0 * BAR_MIDDLE;
/// Track heights the panel clamps to its least and its most.
const SHORTEST: f32 = 1.0;
const TALLEST: f32 = 10_000.0;
/// The hairline a compact picture is inset by.
const HAIRLINE_SLACK: f32 = 1.0;
/// Frames the OS files hover before they drop.
const HOVER_FRAMES: usize = 3;

const KEYFRAMES: ActionId = ActionId::new("keyframes");
const VOICEOVER: ActionId = ActionId::new("voiceover");
const VOICEOVER_SETTINGS: ActionId = ActionId::new("voiceover.settings");
const KEYFRAMES_LABEL: &str = "Show Keyframes";
const VOICEOVER_LABEL: &str = "Record Voice-Over";
const VOICEOVER_SETTINGS_LABEL: &str = "Voice-Over Record Settings";
const VOICEOVER_MENU: &[(ActionId, &str)] = &[(VOICEOVER_SETTINGS, VOICEOVER_SETTINGS_LABEL)];
/// A header button with no menu.
const PLAIN_ACTIONS: &[TrackAction<'static>] = &[TrackAction::new(KEYFRAMES, "keyframes", KEYFRAMES_LABEL)];
/// A header button whose secondary click opens one entry.
const MENU_ACTIONS: &[TrackAction<'static>] = &[TrackAction::new(VOICEOVER, "mic", VOICEOVER_LABEL).menu(VOICEOVER_MENU)];

/// On a two-line row under the labelled header the switches beside the name stand on the upper line, and the name's
/// press area (the name and the detail line under the switches) leaves them their clicks.
#[trial]
fn a_click_on_a_switch_of_a_two_line_row_toggles_it() {
    let mut panel = panel();
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video);
    panel.fixture.root_value(craft_timeline::ui::HeaderLayout::LabelTarget);
    panel.set(|sequence| {
        sequence.height = Some(60.0);
        sequence.detail = Some("Video 1");
    });
    panel.fixture.settle();
    let (v1, a1) = (panel.row("V1"), panel.row("A1"));
    let line = [(v1, "Toggle track targeting"), (v1, "Toggle Track Lock"), (v1, "Toggle Track Output"), (a1, "Mute Track"), (a1, "Solo Track")];
    for (row, switch) in line {
        let cell = panel.in_row(switch, row);
        panel.clear();
        // targeting and lock stand the row's height; the others are drawn on the upper line
        let upper = !matches!(switch, "Toggle track targeting" | "Toggle Track Lock");
        let at = if upper { Pos2::new(cell.center().x, cell.center().y - 8.0) } else { cell.center() };
        panel.fixture.click_at(at);
        assert_eq!(panel.switches(), 1, "a click on {switch} at {at:?} toggles it");
    }
}

/// The detail line under the switches is still the header's: a double click there toggles the track's height.
#[trial]
fn a_double_click_on_the_detail_line_toggles_the_tracks_height() {
    let mut panel = panel();
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video);
    panel.fixture.root_value(craft_timeline::ui::HeaderLayout::LabelTarget);
    panel.set(|sequence| {
        sequence.height = Some(60.0);
        sequence.detail = Some("Video 1");
    });
    panel.fixture.settle();
    let v1 = panel.row("V1");
    let output = panel.in_row("Toggle Track Output", v1);
    panel.clear();
    let at = Pos2::new(output.center().x, output.center().y + 8.0);
    panel.fixture.click_at(at);
    panel.fixture.click_at(at);
    panel.fixture.settle();
    assert!(panel.edits().iter().any(|edit| matches!(edit, TimelineEdit::TrackHeight { .. })), "{:?}", panel.edits());
    assert_eq!(panel.switches(), 0, "the detail line toggles no switch");
}

/// A hovering drop that previews a transition's span reports the span as a node keyed under the timeline's key and
/// named by its label, as a band's part is, inside the tracks; it goes once the drag drops.
#[trial]
fn a_hovering_transition_span_is_a_keyed_node_named_by_its_label() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.drops = true;
        sequence.span_drops = true;
    });
    let item = panel.fixture.by_label(ITEM_LABEL).expect("the bin item shows over the panel");
    let over = panel.at(V1, 8.0);
    panel.fixture.drag_hold_at(item.center(), over - item.center());
    let span = keyed_target(&panel.fixture, "timeline.transitionDropPreview");
    let named = panel.fixture.by_label("Start at Cut").expect("the span's node is named by its label");
    assert_eq!(span.node, named.node, "the keyed node is the one its label names");
    assert!(keyed_target(&panel.fixture, "timeline.tracks").rect.contains_rect(span.rect), "the span lies inside the tracks");
    panel.fixture.release_at(over);
    panel.fixture.settle();
    assert!(panel.fixture.tree().find_key("timeline.transitionDropPreview").is_empty(), "the span goes with the drop");
}

/// A drop over the tracks reports the row under the pointer and a frame-snapped time; above the top video row (the
/// room `TimelineLook::Video` keeps there) it asks for a new video track; the rule's refusal (a picture on an audio row) and Escape drop nothing. Items and files are
/// two registrations, and each drop carries the payload of its own type.
#[trial]
fn a_drop_over_the_tracks_reports_its_row_and_time_and_a_refused_one_drops_nothing() {
    let mut panel = panel();
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).settle();
    panel.set(|sequence| sequence.drops = true);
    let item = panel.fixture.by_label(ITEM_LABEL).expect("the bin item shows over the panel");
    let item_of = |drop: &TimelineDrop<Arc<dyn Any + Send + Sync>>| drop.payload.downcast_ref::<Item>().cloned();

    // Between two frames, on V1 past its clip.
    let over = panel.at(V1, 8.0) + Vec2::new(OFF_FRAME, 0.0);
    let pointer_time = {
        let sequence = panel.sequence.borrow();
        let axis = sequence.axis.expect("the panel ran its body");
        axis.tick_at(over.x, panel.shown_row(V1).lane_left)
    };
    panel.fixture.drag_at(item.center(), over - item.center());
    let drops = dropped(&panel.sequence.borrow());
    let [drop] = drops.as_slice() else { panic!("one drop on V1: {drops:?}") };
    assert_eq!(item_of(drop), Some(Item(ITEM)), "the drop carries the dragged item");
    assert_eq!((drop.track, drop.new_track), (Some(V1), None), "the drop lands on the row under the pointer");
    assert_eq!(RATE.snap_nearest(drop.at), drop.at, "the drop's time is on a frame: {:?}", drop.at);
    let frame = RATE.frame_duration();
    assert!(drop.at + frame >= pointer_time && drop.at <= pointer_time + frame, "{:?} is within a frame of the pointer's {pointer_time:?}", drop.at);

    panel.clear();
    let above = Pos2::new(over.x, panel.shown_row(V2).rect.top() - BAND_REACH);
    panel.fixture.drag_at(item.center(), above - item.center());
    let drops = dropped(&panel.sequence.borrow());
    assert!(
        matches!(drops.as_slice(), [drop] if drop.track.is_none() && drop.new_track == Some(TrackKind::Video)),
        "above the top video row the drop asks for a new video track: {drops:?}"
    );

    panel.clear();
    let on_audio = panel.at(A1, 8.0);
    panel.fixture.drag_at(item.center(), on_audio - item.center());
    assert!(dropped(&panel.sequence.borrow()).is_empty(), "the rule refuses an audio row, so nothing drops there");

    panel.clear();
    panel.fixture.drag_hold_at(item.center(), over - item.center());
    panel.escape();
    panel.fixture.release_at(over);
    assert!(dropped(&panel.sequence.borrow()).is_empty(), "Escape ends the drag with no drop");

    // Files from the OS reach the panes through the frames' dropped-file hook, as the window gives them.
    let sequence = panel.sequence.clone();
    sequence.borrow_mut().edits.clear();
    let mut frames = Frames::new();
    let mut shown = |ui: &mut Ui| show(&sequence, ui);
    frames.idle(HOVER_FRAMES, &mut shown);
    let over = point(&sequence.borrow(), V1, 8.0);
    frames.hover_files(&["take.mov"]);
    for _ in 0..HOVER_FRAMES {
        frames.frame(vec![moved(over)], &mut shown);
    }
    frames.drop_files(&["take.mov"]);
    frames.frame(vec![moved(over)], &mut shown);
    frames.frame(Vec::new(), &mut shown);
    let drops = dropped(&sequence.borrow());
    let files = drops.iter().find_map(|drop| Some((drop.track, drop.payload.downcast_ref::<OsFiles>()?.files.len())));
    assert_eq!(files, Some((Some(V1), 1)), "the file drops on V1 as files: {drops:?}");
    assert!(drops.iter().all(|drop| item_of(drop).is_none()), "a file drop carries no item");
}

/// The trim a drag reports first: its kind, or a roll.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Started {
    Trim(TrimKind),
    Roll,
}

fn started(edit: &ClipEdit) -> Option<Started> {
    match edit {
        ClipEdit::Trim { kind, .. } => Some(Started::Trim(*kind)),
        ClipEdit::Roll { .. } => Some(Started::Roll),
        _ => None,
    }
}

/// An edge grab starts the trim its tool and modifiers give: Selection trims, ripples with Cmd and rolls with Cmd+Shift;
/// Ripple ripples; Rolling rolls a cut and trims an edge with nothing behind it; Rate Stretch stretches; Remix trims an
/// Out edge as a remix.
#[trial]
fn each_tool_starts_its_trim_at_an_edge() {
    let mut panel = panel();
    panel.set(|sequence| sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0)), (ClipId(3), V1, span(6.0, 10.0))]);
    // Clip 1's In edge has nothing before it; its Out edge is the cut with clip 3; clip 3's Out edge has nothing after.
    let lone_in = panel.at(V1, 2.0) + Vec2::new(EDGE_INSET, 0.0);
    let cut = panel.at(V1, 6.0) - Vec2::new(EDGE_INSET, 0.0);
    let lone_out = panel.at(V1, 10.0) - Vec2::new(EDGE_INSET, 0.0);
    let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let cases = [
        (TimelineTool::Selection, Modifiers::NONE, lone_in, Started::Trim(TrimKind::Trim)),
        (TimelineTool::Selection, Modifiers::COMMAND, lone_in, Started::Trim(TrimKind::Ripple)),
        (TimelineTool::Selection, command_shift, cut, Started::Roll),
        (TimelineTool::Selection, command_shift, lone_in, Started::Trim(TrimKind::Trim)),
        (TimelineTool::Ripple, Modifiers::NONE, lone_in, Started::Trim(TrimKind::Ripple)),
        (TimelineTool::Rolling, Modifiers::NONE, cut, Started::Roll),
        (TimelineTool::Rolling, Modifiers::NONE, lone_in, Started::Trim(TrimKind::Trim)),
        (TimelineTool::RateStretch, Modifiers::NONE, lone_out, Started::Trim(TrimKind::Stretch)),
        (TimelineTool::Remix, Modifiers::NONE, lone_out, Started::Trim(TrimKind::Remix)),
    ];
    for (tool, mods, at, want) in cases {
        panel.set(|sequence| {
            sequence.tool = tool;
            sequence.edits.clear();
        });
        panel.fixture.hold(mods);
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        panel.fixture.hold(Modifiers::NONE);
        let got = panel.clip_events().iter().find_map(|event| event.value().and_then(started));
        assert_eq!(got, Some(want), "{tool:?} with {mods:?} at {at:?}");
    }
}

/// With `move_short_clips` a drag from the edge of a clip that is short on screen moves the clip, also beside a longer
/// one, and the longer one's edge still trims. Off, and with a trim tool, every edge trims.
#[trial]
fn a_clip_too_short_for_edge_handles_is_picked_up_whole_when_the_app_asks() {
    let (long, short) = (ClipId(1), ClipId(3));
    let first = |on: bool, tool: TimelineTool, clip: ClipId, edge: ClipEdge| {
        let mut panel = panel();
        // A short clip that starts where a long one ends.
        panel.set(|sequence| {
            sequence.clips = vec![(long, V1, span(2.0, 12.0)), (short, V1, span(12.0, 13.0))];
            sequence.move_short_clips = on;
            sequence.tool = tool;
        });
        let (_, _, range) = *panel.sequence.borrow().clips.iter().find(|(id, ..)| *id == clip).expect("the clip");
        let at = match edge {
            ClipEdge::In => panel.at(V1, range.start.seconds()) + Vec2::new(EDGE_INSET, 0.0),
            ClipEdge::Out => panel.at(V1, range.end().seconds()) - Vec2::new(EDGE_INSET, 0.0),
        };
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        panel.clip_events().iter().find_map(|event| event.value().cloned())
    };
    let moves = |edit: &Option<ClipEdit>| matches!(edit, Some(ClipEdit::Move { clips, .. }) if clips.contains(&short));
    let trims = |edit: &Option<ClipEdit>| edit.as_ref().and_then(started).is_some();
    for edge in [ClipEdge::In, ClipEdge::Out] {
        let got = first(true, TimelineTool::Selection, short, edge);
        assert!(moves(&got), "the short clip is picked up at its {edge:?} edge: {got:?}");
        let got = first(false, TimelineTool::Selection, short, edge);
        assert!(trims(&got), "without the option its {edge:?} edge trims: {got:?}");
        let got = first(true, TimelineTool::Ripple, short, edge);
        assert!(trims(&got), "a trim tool still reaches its {edge:?} edge: {got:?}");
        let got = first(true, TimelineTool::Selection, long, edge);
        assert!(trims(&got), "the long clip keeps its {edge:?} edge: {got:?}");
    }
}

/// A longer clip's edge zone reaches into a gap, not into a short clip past it: the pointer shows no resize there, a
/// click picks the short clip and a drag moves it, while the gap itself still trims the longer one.
#[trial]
fn a_longer_neighbours_edge_stops_at_a_clip_picked_up_whole() {
    let (long, short) = (ClipId(1), ClipId(3));
    for short_is_later in [true, false] {
        let mut panel = panel();
        // Two points of the panel's scale lie between the two clips.
        let (short_at, inward) = if short_is_later { (span(12.1, 13.1), 1.0) } else { (span(0.9, 1.9), -1.0) };
        panel.set(|sequence| {
            sequence.clips = vec![(long, V1, span(2.0, 12.0)), (short, V1, short_at)];
            sequence.move_short_clips = true;
        });
        let facing = if short_is_later { short_at.start } else { short_at.end() };
        let inside = panel.at(V1, facing.seconds()) + Vec2::new(inward, 0.0);
        let gap = panel.at(V1, if short_is_later { 12.0 } else { 2.0 }) + Vec2::new(inward, 0.0);
        panel.fixture.frame(vec![moved(gap)]);
        panel.fixture.frame(Vec::new());
        let resize = panel.fixture.cursor_icon();
        assert_eq!(resize, CursorIcon::ResizeHorizontal, "the gap trims the long clip (later {short_is_later})");
        panel.fixture.frame(vec![moved(inside)]);
        panel.fixture.frame(Vec::new());
        assert_ne!(panel.fixture.cursor_icon(), resize, "no resize over the short clip (later {short_is_later})");
        panel.fixture.click_at(inside);
        assert_eq!(panel.selection(), vec![short], "a click picks the short clip (later {short_is_later})");
        panel.clear();
        panel.fixture.drag_at(inside, Vec2::new(inward * TRIM_TRAVEL, 0.0));
        assert_eq!(panel.committed_move(), Some(vec![short]), "a drag moves it (later {short_is_later})");
    }
}

/// With Cmd held a short clip has its edges back: the pointer shows the resize on both sides of each, a drag there
/// ripples, also once Cmd is let go, and its middle still moves it. A click with Cmd still adds the clip to the
/// selection and a double click still opens it.
#[trial]
fn cmd_reaches_the_edges_of_a_clip_picked_up_whole() {
    let clip = ClipId(1);
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(clip, V1, span(2.0, 3.2))];
        sequence.move_short_clips = true;
    });
    let (start, end) = (panel.at(V1, 2.0), panel.at(V1, 3.2));
    let aside = |at: Pos2, by: f32| at + Vec2::new(by, 0.0);
    for at in [start, end] {
        for by in [-3.0, 3.0] {
            for (mods, resizes) in [(Modifiers::NONE, false), (Modifiers::COMMAND, true)] {
                panel.fixture.hold(mods);
                panel.fixture.frame(vec![moved(aside(at, by))]);
                panel.fixture.frame(Vec::new());
                let shown = panel.fixture.cursor_icon() == CursorIcon::ResizeHorizontal;
                assert_eq!(shown, resizes, "{mods:?}, {by} from the edge");
            }
        }
    }
    let last = |panel: &Panel| panel.clip_events().iter().filter_map(|event| event.value().cloned()).next_back();

    panel.clear();
    panel.fixture.hold(Modifiers::COMMAND);
    panel.fixture.drag_hold_at(aside(end, -3.0), Vec2::new(TRIM_TRAVEL, 0.0));
    panel.fixture.hold(Modifiers::NONE);
    let on = aside(end, 2.0 * TRIM_TRAVEL);
    panel.fixture.frame(vec![moved(on)]);
    panel.fixture.release_at(on);
    let Some(ClipEdit::Trim { kind: TrimKind::Ripple, edge: ClipEdge::Out, delta, .. }) = last(&panel) else {
        panic!("a ripple: {:?}", last(&panel))
    };
    assert!(delta > secs(f64::from(TRIM_TRAVEL) * 1.5 / PANEL_POINTS_PER_SECOND), "it goes on with the key let go: {delta:?}");

    for (mods, at) in [(Modifiers::NONE, aside(end, -3.0)), (Modifiers::COMMAND, aside(start, 12.0))] {
        panel.clear();
        panel.fixture.hold(mods);
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        panel.fixture.hold(Modifiers::NONE);
        assert!(matches!(last(&panel), Some(ClipEdit::Move { .. })), "{mods:?}: the clip moves");
    }

    panel.set(|sequence| sequence.selection.clear());
    panel.clear();
    panel.fixture.hold(Modifiers::COMMAND);
    panel.fixture.click_at(aside(end, -3.0));
    assert_eq!(panel.selection(), [clip], "a click with Cmd adds the clip");
    panel.fixture.click_at(aside(end, -3.0));
    panel.fixture.hold(Modifiers::NONE);
    let edits = panel.edits();
    assert!(edits.iter().any(|edit| matches!(edit, TimelineEdit::OpenClip(id) if *id == clip)), "a double click opens the clip");
    let edge_picks = |edit: &TimelineEdit| matches!(edit, TimelineEdit::EditPoint { .. } | TimelineEdit::OpenEditPoint(_));
    assert!(!edits.iter().any(edge_picks), "no edit point is picked: {edits:?}");
}

/// Over a short clip only its own edges count: with Cmd held the middle of one beside a longer clip, touching it or a
/// point from it, is still its own, where a click picks it and a drag moves it.
#[trial]
fn no_neighbours_edge_reaches_over_a_short_clip() {
    let (long, short) = (ClipId(1), ClipId(3));
    for gap in [0.0, 0.05] {
        for length in [10.0, 1.2] {
            let mut panel = panel();
            let from = 2.0 + length + gap;
            panel.set(|sequence| {
                sequence.clips = vec![(long, V1, span(2.0, 2.0 + length)), (short, V1, span(from, from + 0.7))];
                sequence.move_short_clips = true;
            });
            let middle = panel.at(V1, from + 0.35);
            panel.fixture.hold(Modifiers::COMMAND);
            panel.fixture.frame(vec![moved(middle)]);
            panel.fixture.frame(Vec::new());
            assert_ne!(panel.fixture.cursor_icon(), CursorIcon::ResizeHorizontal, "gap {gap}, after {length} s");
            panel.fixture.click_at(middle);
            assert_eq!(panel.selection(), [short], "gap {gap}, after {length} s");
            panel.clear();
            panel.fixture.drag_at(middle, Vec2::new(TRIM_TRAVEL, 0.0));
            panel.fixture.hold(Modifiers::NONE);
            assert_eq!(panel.committed_move(), Some(vec![short]), "gap {gap}, after {length} s");
        }
    }
}

/// A short clip that lies over the end of a longer one, as in a drag's preview, is picked up whole on both sides of that
/// end, and an edge past a short clip is not reached: the clip beside the pointer trims.
#[trial]
fn an_edge_reaches_neither_under_nor_past_a_clip_picked_up_whole() {
    let (long, short, later) = (ClipId(1), ClipId(3), ClipId(5));
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(long, V1, span(2.0, 12.0)), (short, V1, span(11.7, 12.3))];
        sequence.move_short_clips = true;
    });
    for by in [-2.0, 2.0] {
        panel.set(|sequence| sequence.selection.clear());
        let at = panel.at(V1, 12.0) + Vec2::new(by, 0.0);
        panel.fixture.click_at(at);
        assert_eq!(panel.selection(), [short], "{by} from the long clip's end");
        panel.clear();
        panel.fixture.drag_hold_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        let first = panel.clip_events().iter().find_map(|event| event.value().cloned());
        assert!(matches!(&first, Some(ClipEdit::Move { clips, .. }) if *clips == [short]), "{by} from the long clip's end: {first:?}");
        panel.fixture.release_at(at);
    }
    // One point of gap, two of the short clip and five of gap: nearer the first clip's end, but past the short clip.
    panel.set(|sequence| sequence.clips = vec![(long, V1, span(2.0, 12.0)), (short, V1, span(12.05, 12.15)), (later, V1, span(12.4, 22.0))]);
    panel.clear();
    panel.fixture.drag_at(panel.at(V1, 12.0) + Vec2::new(3.5, 0.0), Vec2::new(TRIM_TRAVEL, 0.0));
    let first = panel.clip_events().iter().find_map(|event| event.value().cloned());
    assert!(matches!(first, Some(ClipEdit::Trim { clip, edge: ClipEdge::In, .. }) if clip == later), "{first:?}");
}

/// Where two short clips overlap, the one painted over the other is picked up, clicked and opened, also nearer the other
/// one's middle; with Cmd held its edge that lies under the other takes no press, as it shows no pointer.
#[trial]
fn the_upper_of_two_overlapping_short_clips_takes_the_pointer() {
    let (under, over) = (ClipId(1), ClipId(3));
    for by in [0.0, 1.0] {
        let mut panel = panel();
        panel.set(|sequence| {
            sequence.clips = vec![(under, V1, span(11.0, 11.6)), (over, V1, span(11.4, 12.0))];
            sequence.move_short_clips = true;
        });
        let at = panel.at(V1, 11.4) + Vec2::new(by, 0.0);
        panel.fixture.click_at(at);
        assert_eq!(panel.selection(), [over], "a click picks it");
        panel.fixture.click_at(at);
        let opened: Vec<ClipId> =
            panel.edits().into_iter().filter_map(|edit| if let TimelineEdit::OpenClip(clip) = edit { Some(clip) } else { None }).collect();
        assert_eq!(opened, [over], "a double click opens it");
        panel.set(|sequence| sequence.selection.clear());
        panel.fixture.key(Key::Space, Modifiers::NONE).settle();
        assert_eq!(panel.selection(), [over], "the keyboard goes on from the clip that was clicked");

        panel.clear();
        panel.fixture.hold(Modifiers::COMMAND);
        panel.fixture.frame(vec![moved(at)]);
        panel.fixture.frame(Vec::new());
        assert_ne!(panel.fixture.cursor_icon(), CursorIcon::ResizeHorizontal);
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        panel.fixture.hold(Modifiers::NONE);
        assert_eq!(panel.committed_move(), Some(vec![over]), "the press moves the clip");
    }
}

/// Clips narrower than the least size of a target, side by side: a click picks the one under the pointer, the keyboard
/// goes on from it, and a drag moves it, also beside two that overlap.
#[trial]
fn a_click_between_touching_narrow_clips_picks_the_one_under_the_pointer() {
    let rows = [
        vec![(ClipId(1), V1, span(11.0, 11.2)), (ClipId(3), V1, span(11.2, 11.4))],
        vec![(ClipId(1), V1, span(11.0, 11.2)), (ClipId(3), V1, span(11.2, 11.4)), (ClipId(5), V1, span(11.3, 11.6))],
    ];
    for row in rows {
        let overlap = row.len() > 2;
        let mut panel = panel();
        panel.set(|sequence| {
            sequence.clips = row;
            sequence.move_short_clips = true;
        });
        let at = panel.at(V1, 11.0) + Vec2::new(3.0, 0.0);
        panel.fixture.click_at(at);
        assert_eq!(panel.selection(), [ClipId(1)], "a click, overlap: {overlap}");
        if !overlap {
            panel.set(|sequence| sequence.selection.clear());
            panel.fixture.key(Key::Space, Modifiers::NONE).settle();
            assert_eq!(panel.selection(), [ClipId(1)], "the keyboard");
        }
        panel.clear();
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        assert_eq!(panel.committed_move(), Some(vec![ClipId(1)]), "a drag, overlap: {overlap}");
    }
}

/// A short clip that lies in the middle of a long one takes the click and the keyboard, also nearer the long one's middle.
#[trial]
fn a_short_clip_over_a_long_one_takes_the_keyboard_too() {
    let (long, short) = (ClipId(1), ClipId(3));
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(long, V1, span(10.0, 13.0)), (short, V1, span(11.45, 11.95))];
        sequence.move_short_clips = true;
    });
    panel.fixture.click_at(panel.at(V1, 11.5));
    assert_eq!(panel.selection(), [short]);
    panel.set(|sequence| sequence.selection.clear());
    panel.fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(panel.selection(), [short], "the keyboard goes on from the clip that was clicked");
}

/// Where clips overlap, a click, the keyboard after it and a drag take one clip: the one painted on top under the pointer,
/// also just beside a narrow one and where no clip is short.
#[trial]
fn a_click_and_a_drag_take_the_same_of_overlapping_clips() {
    let (under, over) = (ClipId(1), ClipId(3));
    let layouts = [
        ("beside a narrow clip", span(10.0, 13.0), span(11.2, 11.4), 11.475, under),
        ("on a narrow clip", span(10.0, 13.0), span(11.2, 11.4), 11.35, over),
        ("two long clips", span(10.0, 20.0), span(14.0, 30.0), 15.0, over),
    ];
    for (layout, first, second, at, expected) in layouts {
        let mut panel = panel();
        panel.set(|sequence| {
            sequence.clips = vec![(under, V1, first), (over, V1, second)];
            sequence.move_short_clips = true;
        });
        let at = panel.at(V1, at);
        panel.fixture.click_at(at);
        assert_eq!(panel.selection(), [expected], "a click {layout}");
        panel.set(|sequence| sequence.selection.clear());
        panel.fixture.key(Key::Space, Modifiers::NONE).settle();
        assert_eq!(panel.selection(), [expected], "the keyboard {layout}");
        panel.clear();
        panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
        assert_eq!(panel.committed_move(), Some(vec![expected]), "a drag {layout}");
    }
}

/// A click picks the clip the button went down on, also when the clips under the pointer change before it comes up: the
/// Razor has cut there, or the view has scrolled in playback.
#[trial]
fn a_click_picks_the_clip_the_button_went_down_on() {
    let (first, second) = (ClipId(1), ClipId(3));
    for tool in [TimelineTool::Razor, TimelineTool::Selection] {
        let mut panel = panel();
        panel.set(|sequence| {
            sequence.clips = vec![(first, V1, span(2.0, 12.0)), (second, V1, span(12.0, 22.0))];
            sequence.move_short_clips = true;
            sequence.tool = tool;
        });
        let at = panel.at(V1, 11.0);
        panel.fixture.frame(vec![moved(at)]);
        panel.fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
        panel.set(|sequence| match tool {
            TimelineTool::Razor => {
                sequence.clips = vec![(first, V1, span(2.0, 10.9)), (ClipId(5), V1, span(10.9, 12.0)), (second, V1, span(12.0, 22.0))]
            }
            _ => sequence.view = TimeView::new(secs(1.5), PANEL_POINTS_PER_SECOND),
        });
        panel.fixture.frame(vec![craft_ui::testing::pointer::release(at)]);
        panel.fixture.frame(Vec::new());
        assert_eq!(panel.selection(), [first], "{tool:?}");
    }
}

/// A long clip painted over a short one hides it: a click and a drag there both take the long one.
#[trial]
fn a_long_clip_over_a_short_one_takes_the_pointer() {
    let (short, long) = (ClipId(1), ClipId(3));
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(short, V1, span(11.2, 11.7)), (long, V1, span(10.0, 20.0))];
        sequence.move_short_clips = true;
    });
    let at = panel.at(V1, 11.4);
    panel.fixture.click_at(at);
    assert_eq!(panel.selection(), [long]);
    panel.clear();
    panel.fixture.drag_at(at, Vec2::new(TRIM_TRAVEL, 0.0));
    assert_eq!(panel.committed_move(), Some(vec![long]));
}

/// A short clip painted over the edge of another clip is picked by a click there, as a drag from there moves it.
#[trial]
fn a_click_on_an_edge_under_a_short_clip_picks_the_short_clip() {
    let (under, over) = (ClipId(1), ClipId(3));
    for (end, by, held) in [(20.0, 4.0, Modifiers::NONE), (11.5, 4.0, Modifiers::COMMAND)] {
        let mut panel = panel();
        panel.set(|sequence| {
            sequence.clips = vec![(under, V1, span(11.0, end)), (over, V1, span(11.1, 11.7))];
            sequence.move_short_clips = true;
        });
        panel.fixture.hold(held);
        let at = panel.at(V1, 11.0) + Vec2::new(by, 0.0);
        panel.fixture.frame(vec![moved(at)]);
        panel.fixture.frame(Vec::new());
        assert_ne!(panel.fixture.cursor_icon(), CursorIcon::ResizeHorizontal, "over a clip that ends at {end}");
        panel.fixture.click_at(at);
        panel.fixture.hold(Modifiers::NONE);
        assert_eq!(panel.selection(), [over], "over a clip that ends at {end}");
    }
}

/// The zone of an edge ends where the nearest short clip before it does, which need not be the one that starts last.
#[trial]
fn an_edges_zone_ends_at_the_nearest_of_overlapping_short_clips() {
    let (wide, narrow, long) = (ClipId(1), ClipId(3), ClipId(5));
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(wide, V1, span(11.0, 11.8)), (narrow, V1, span(11.4, 11.5)), (long, V1, span(11.9, 22.0))];
        sequence.move_short_clips = true;
    });
    let at = panel.at(V1, 11.75);
    panel.fixture.frame(vec![moved(at)]);
    panel.fixture.frame(Vec::new());
    assert_ne!(panel.fixture.cursor_icon(), CursorIcon::ResizeHorizontal);
    panel.fixture.click_at(at);
    assert_eq!(panel.selection(), [wide]);
}

/// A clip of one frame is short, not zoomed out: it keeps its edge handles, also at a rate whose frame is no whole
/// number of ticks.
#[trial]
fn a_clip_of_one_frame_keeps_its_edge_handles() {
    for rate in [RATE, FrameRate::new(11, 1)] {
        let mut panel = panel();
        let frame = TimeRange::from_bounds(Tick::ZERO, rate.tick_of(1));
        panel.set(|sequence| {
            // Zoomed in until one frame is wide enough to aim at, and still short on screen.
            sequence.view = TimeView::new(Tick::ZERO, 24.0 * rate.as_f64());
            sequence.clips = vec![(ClipId(1), V1, frame)];
            sequence.move_short_clips = true;
            sequence.rate = rate;
        });
        panel.fixture.idle(ZOOM_EASE_FRAMES);
        let edge = panel.at(V1, frame.end().seconds()) - Vec2::new(1.0, 0.0);
        panel.fixture.drag_at(edge, Vec2::new(TRIM_TRAVEL, 0.0));
        let first = panel.clip_events().iter().find_map(|event| event.value().cloned());
        assert!(first.as_ref().and_then(started).is_some(), "{rate:?}: its end trims: {first:?}");
    }
}

/// A click on an edge picks its edit point (Shift adds), a wobble inside the click threshold is still a click and
/// trims nothing, and a click on the empty space between clips picks the gap there and clears the clip selection.
#[trial]
fn edge_clicks_pick_edit_points_and_gap_clicks_pick_the_gap() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0)), (ClipId(3), V1, span(8.0, 12.0))];
        sequence.selection = vec![ClipId(1)];
    });
    let picked = |panel: &Panel| -> Vec<(ClipId, ClipEdge, bool)> {
        panel
            .edits()
            .into_iter()
            .filter_map(|edit| match edit {
                TimelineEdit::EditPoint { point, add, .. } => Some((point.clip, point.edge, add)),
                _ => None,
            })
            .collect()
    };
    let out_edge = panel.at(V1, 6.0) - Vec2::new(EDGE_INSET, 0.0);
    let in_edge = panel.at(V1, 8.0) + Vec2::new(EDGE_INSET, 0.0);

    panel.clear();
    panel.fixture.click_at(out_edge);
    assert_eq!(picked(&panel), vec![(ClipId(1), ClipEdge::Out, false)], "a click on clip 1's end picks that edit point");

    panel.clear();
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.click_at(in_edge);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(picked(&panel), vec![(ClipId(3), ClipEdge::In, true)], "Shift adds clip 3's start");

    panel.clear();
    panel.fixture.drag_at(out_edge, Vec2::new(WOBBLE, 0.0));
    assert_eq!(picked(&panel), vec![(ClipId(1), ClipEdge::Out, false)], "a wobble inside the click threshold is a click");
    assert_eq!(panel.commits(), 0, "a click trims nothing");

    panel.set(|sequence| {
        sequence.selection = vec![ClipId(1)];
        sequence.edits.clear();
    });
    let between = panel.at(V1, 7.0);
    panel.fixture.click_at(between);
    let gaps: Vec<(TrackId, Tick)> = panel
        .edits()
        .into_iter()
        .filter_map(|edit| match edit {
            TimelineEdit::Gap { track, at, .. } => Some((track, at)),
            _ => None,
        })
        .collect();
    assert!(
        matches!(gaps.as_slice(), [(track, at)] if *track == V1 && *at > secs(6.0) && *at < secs(8.0)),
        "the click between the clips picks V1's gap there: {gaps:?}"
    );
    assert!(panel.selection().is_empty(), "the gap click clears the clip selection");

    // With no clip selected, the click still clears: an edit point may be.
    panel.set(|sequence| {
        sequence.picked = vec![EditPointInfo::new(ClipId(1), ClipEdge::Out, TrimKind::Trim)];
        sequence.edits.clear();
    });
    panel.fixture.click_at(between);
    assert!(panel.edits().iter().any(|edit| matches!(edit, TimelineEdit::Select { change: SelectionChange::Clear, .. })), "it clears the edit point");
}

/// A double click on an edge opens its edit point, not the clip; one on the clip's body opens the clip.
#[trial]
fn a_double_click_on_an_edge_opens_its_edit_point() {
    let mut panel = panel();
    panel.set(|sequence| sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0))]);
    let opened = |panel: &mut Panel, at: Pos2| -> Vec<String> {
        panel.clear();
        panel.fixture.click_at(at);
        panel.fixture.click_at(at);
        let edits = panel.edits().into_iter();
        edits
            .filter_map(|edit| match edit {
                TimelineEdit::OpenEditPoint(point) => Some(format!("{:?} of {:?}", point.edge, point.clip)),
                TimelineEdit::OpenClip(clip) => Some(format!("{clip:?}")),
                _ => None,
            })
            .collect()
    };
    let (edge, body) = (panel.at(V1, 6.0) - Vec2::new(EDGE_INSET, 0.0), panel.at(V1, 4.0));
    assert_eq!(opened(&mut panel, edge), vec!["Out of ClipId(1)"]);
    assert_eq!(opened(&mut panel, body), vec!["ClipId(1)"]);
}

/// The target of a secondary click at `at`.
fn context_at(panel: &mut Panel, at: Pos2) -> Option<ContextTarget> {
    panel.clear();
    panel.secondary_click(at);
    panel.menus().into_iter().find_map(|(_, target)| target)
}

/// Under `TimelineLook::Video`, a secondary click in the time area's empty room above the top video row asks for the panel's menu with no track and
/// the room as its target, where production opened the selection's clip menu; one in the header column's room beside
/// it asks with no target, for the track menu.
#[trial]
fn a_secondary_click_above_the_top_row_asks_for_the_rooms_menu() {
    let mut panel = panel();
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).settle();
    let v2 = panel.row("V2");
    let above = v2.top() - SLACK.max(2.0);
    panel.clear();
    panel.secondary_click(Pos2::new(v2.right() - v2.width() / 4.0, above));
    assert_eq!(panel.menus(), vec![(None, Some(ContextTarget::Room))], "the time area above {v2:?} asks for the room's menu");
    panel.clear();
    panel.secondary_click(Pos2::new(v2.left() + SLACK.max(2.0), above));
    assert_eq!(panel.menus(), vec![(None, None)], "the header column above {v2:?} asks for the track menu");
}

/// AccessKit's context-menu action on a clip's node asks for that clip's menu, as a secondary click on the clip does:
/// the node offers the action, and the request reaches the lane with the part it was made on.
#[trial]
fn the_context_menu_action_on_a_clips_node_asks_for_that_clips_menu() {
    let mut panel = panel();
    let clip = keyed_target(&panel.fixture, "timeline.clip.1");
    assert!(
        panel.fixture.tree().declares_key(clip.node, craft_ui::runtime::egui::access::Declared::ContextMenu),
        "the clip's node offers its context menu"
    );
    panel.clear();
    panel.fixture.access(craft_ui::testing::focus::AccessActionKind::ShowContextMenu, &clip).settle();
    let menus = panel.menus();
    assert!(menus.iter().any(|(_, target)| *target == Some(ContextTarget::Clip(ClipId(1)))), "the request targets the clip: {menus:?}");
}

/// A secondary click resolves edge (inside the clip), then body, then gap, and a narrow gap beats the outer edge zones
/// of the clips beside it. An edge's kind is the trim a press there starts: Roll under Rolling (Trim with nothing
/// behind the edge), Ripple under Ripple, and under every other tool the Selection tool's kind with no modifiers,
/// whatever is held.
#[trial]
fn a_secondary_click_in_a_narrow_gap_targets_the_gap() {
    let mut panel = panel();
    // A cut at 6 s, and a gap of half a second (10 pt) from 10 s, narrower than either clip's edge zone reaches out.
    panel.set(|sequence| {
        sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0)), (ClipId(3), V1, span(6.0, 10.0)), (ClipId(4), V1, span(10.5, 14.0))];
    });
    let (narrow, body) = (panel.at(V1, 10.25), panel.at(V1, 4.0));
    let target = context_at(&mut panel, narrow);
    assert!(
        matches!(target, Some(ContextTarget::Gap { track, at, .. }) if track == V1 && at > secs(10.0) && at < secs(10.5)),
        "the narrow gap's middle targets the gap: {target:?}"
    );
    assert_eq!(context_at(&mut panel, body), Some(ContextTarget::Clip(ClipId(1))), "a body targets its clip");

    let cut = panel.at(V1, 6.0) - Vec2::new(EDGE_INSET, 0.0);
    let lone = panel.at(V1, 2.0) + Vec2::new(EDGE_INSET, 0.0);
    let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let cases = [
        (TimelineTool::Selection, false, Modifiers::NONE, lone, (ClipEdge::In, TrimKind::Trim)),
        (TimelineTool::Rolling, false, Modifiers::NONE, cut, (ClipEdge::Out, TrimKind::Roll)),
        (TimelineTool::Rolling, false, Modifiers::NONE, lone, (ClipEdge::In, TrimKind::Trim)),
        (TimelineTool::Ripple, false, Modifiers::NONE, lone, (ClipEdge::In, TrimKind::Ripple)),
        (TimelineTool::Slip, false, command_shift, cut, (ClipEdge::Out, TrimKind::Trim)),
        (TimelineTool::Slip, true, Modifiers::NONE, cut, (ClipEdge::Out, TrimKind::Roll)),
        (TimelineTool::Slip, true, Modifiers::NONE, lone, (ClipEdge::In, TrimKind::Ripple)),
    ];
    for (tool, no_modifier_trims, mods, at, want) in cases {
        panel.set(|sequence| {
            sequence.tool = tool;
            sequence.no_modifier_trims = no_modifier_trims;
        });
        panel.fixture.hold(mods);
        let target = context_at(&mut panel, at);
        panel.fixture.hold(Modifiers::NONE);
        let got = match target {
            Some(ContextTarget::Edge { clip: ClipId(1), edge, kind, .. }) => Some((edge, kind)),
            _ => None,
        };
        assert_eq!(got, Some(want), "{tool:?} (no-modifier trims {no_modifier_trims}) with {mods:?}: {target:?}");
    }
}

/// A slip moves the clip's source In against the drag and stops where the media ends: a drag far to the right stops
/// with the In at the media's start, one far to the left with the Out at the media's end.
#[trial]
fn a_slip_far_past_the_media_stops_at_its_ends() {
    let mut panel = panel();
    let (clip, media) = (span(4.0, 6.0), span(3.0, 9.0));
    panel.set(|sequence| {
        sequence.clips = vec![(ClipId(1), V1, clip)];
        sequence.media = vec![(ClipId(1), media)];
        sequence.tool = TimelineTool::Slip;
    });
    let body = panel.at(V1, 5.0);
    let far = Vec2::new((PANEL_POINTS_PER_SECOND * 20.0) as f32, 0.0);
    panel.fixture.drag_at(body, far);
    assert_eq!(panel.committed_slip(), Some(media.start - clip.start), "a slip to the right stops with the In at the media's start");
    panel.clear();
    panel.fixture.drag_at(body, -far);
    assert_eq!(panel.committed_slip(), Some(media.end() - clip.end()), "a slip to the left stops with the Out at the media's end");
}

/// A clip dragged with the command key held drops as an insert; without it, as an overwrite.
#[trial]
fn a_move_with_the_command_key_inserts() {
    let mut panel = panel();
    panel.set(|sequence| sequence.clips = vec![(ClipId(1), V1, span(2.0, 6.0))]);
    let inserts = |panel: &Panel| {
        panel.clip_events().into_iter().rev().find_map(|event| match event {
            EditEvent::Commit { after: ClipEdit::Move { insert, .. }, .. } => Some(insert),
            _ => None,
        })
    };
    let on_clip = panel.at(V1, 4.0);
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    panel.fixture.drag_at(on_clip, by);
    assert_eq!(inserts(&panel), Some(false), "a plain drag overwrites");
    panel.clear();
    panel.fixture.hold(Modifiers::COMMAND);
    panel.fixture.drag_at(on_clip, by);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(inserts(&panel), Some(true), "a drag with the command key inserts");
}

/// Track Select Forward picks, at the press, the clips from the press on across the tracks, skipping locked tracks,
/// and that set moves with the drag; Shift limits it to the pressed track. The set is the press's: a release or an
/// Escape forgets it, so the next press picks its own.
#[trial]
fn track_select_picks_across_tracks_and_skips_locked_ones() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips = vec![
            (ClipId(1), V1, span(2.0, 6.0)),
            (ClipId(3), V1, span(8.0, 12.0)),
            (ClipId(5), V2, span(9.0, 13.0)),
            (ClipId(2), A1, span(2.0, 6.0)),
            (ClipId(6), A1, span(10.0, 14.0)),
        ];
        sequence.locked = vec![V2];
        sequence.tool = TimelineTool::TrackSelectForward;
    });
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    let on_v1 = panel.at(V1, 8.5);
    panel.fixture.drag_at(on_v1, by);
    assert_eq!(panel.committed_move(), Some(vec![ClipId(3), ClipId(6)]), "the clips from 8.5 s on, but the locked V2's, move");
    assert_move_origin(&panel, V1);

    panel.clear();
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.drag_at(on_v1, by);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(panel.committed_move(), Some(vec![ClipId(3)]), "with Shift only V1's clips move, not the set of the press before");

    panel.clear();
    panel.fixture.drag_hold_at(on_v1, by);
    panel.escape();
    panel.fixture.release_at(on_v1 + by);
    assert_eq!(panel.committed_move(), None, "Escape moves nothing");
    let on_a1 = panel.at(A1, 10.5);
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.drag_at(on_a1, by);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(panel.committed_move(), Some(vec![ClipId(6)]), "after a cancel the next press picks its own set");
}

/// A middle drag pans whatever the tool: the time by its horizontal part and the pane it began in by its vertical
/// part, the content following the pointer; the other pane stays and no clip edit is made.
#[trial]
fn a_middle_drag_pans_the_time_and_the_pane_it_began_in_whatever_the_tool() {
    for tool in [TimelineTool::Selection, TimelineTool::Razor] {
        let mut panel = panel_with(many(2, SCROLLED_TRACKS), None);
        panel.set(|sequence| sequence.tool = tool);
        let from = panel.at(audio(2), 10.0);
        let start = panel.sequence.borrow().view.start;
        let (v1, a3) = (panel.shown_row(V1).rect, panel.shown_row(audio(3)).rect);
        panel.middle_drag(from, Vec2::new(-PAN_TRAVEL, -PAN_TRAVEL));
        panel.fixture.settle();
        assert!(panel.sequence.borrow().view.start > start, "{tool:?}: a drag to the left shows later time");
        assert!(panel.shown_row(audio(3)).rect.top() < a3.top(), "{tool:?}: the audio pane's rows follow the pointer up");
        assert!((panel.shown_row(V1).rect.top() - v1.top()).abs() < SLACK, "{tool:?}: the video pane stays");
        assert!(panel.clip_events().is_empty(), "{tool:?}: a middle drag edits no clip");
    }
}

/// Under `TimelineLook::Video` a pane's scroll bar is as wide as the zoom bar: a drag too far in from the pane's end edge
/// for the standard look's thin bar takes it and scrolls the pane, over the clip that runs under it.
#[trial]
fn the_video_look_gives_the_panes_a_wide_scroll_bar() {
    for (look, scrolls) in [(craft_timeline::ui::TimelineLook::Standard, false), (craft_timeline::ui::TimelineLook::Video, true)] {
        let mut panel = panel_with(many(2, TALL_SCROLLED_TRACKS), None);
        panel.fixture.root_value(look).settle();
        panel.set(|sequence| sequence.clips = vec![(ClipId(8), A1, span(0.0, 600.0))]);
        let a1 = panel.shown_row(A1).rect;
        let on = Pos2::new(a1.right() - WIDE_BAR_REACH, a1.top() + a1.height() / 2.0);
        panel.fixture.drag_at(on, Vec2::new(0.0, PAN_TRAVEL));
        panel.fixture.settle();
        let up = panel.sequence.borrow().rows.iter().find(|row| row.track == A1).map_or(f32::INFINITY, |row| a1.top() - row.rect.top());
        assert_eq!(up > SLACK, scrolls, "{look:?}: the drag moved the rows up by {up}");
        assert_eq!(panel.clip_events().is_empty(), scrolls, "{look:?}: the bar, not the clip, takes the press only where it shows");
    }
}

/// Under `TimelineLook::Video` dragging an end of a pane's scroll bar toward its middle makes that pane's tracks taller,
/// and away from it shorter; Escape puts them back, and the other pane's tracks stay as they are.
#[trial]
fn an_end_of_a_panes_scroll_bar_zooms_its_tracks() {
    let mut panel = panel_with(many(2, TALL_SCROLLED_TRACKS), None);
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).settle();
    let a1 = panel.shown_row(A1).rect;
    // The pane is scrolled to its start, so the thumb's first end is at the pane's top.
    let end = Pos2::new(a1.right() - BAR_MIDDLE, a1.top() + BAR_MIDDLE);
    let drag = |panel: &mut Panel, by: f32| {
        panel.clear();
        panel.fixture.drag_hold_at(end, Vec2::new(0.0, by));
        panel.heights()
    };
    let taller = drag(&mut panel, DRAG_TRAVEL);
    let is_audio =
        |panel: &Panel, track: TrackId| panel.sequence.borrow().tracks.iter().any(|(id, kind, _)| *id == track && *kind == TrackKind::Audio);
    assert!(
        !taller.is_empty() && taller.iter().all(|(track, height)| is_audio(&panel, *track) && *height > a1.height()),
        "{taller:?} from {}",
        a1.height()
    );

    // The host shows the height it was told, and the tracks go on from the press rather than from there.
    let shown = taller.last().map(|(_, height)| *height);
    panel.set(|sequence| sequence.height = shown);
    // The thumb's other end held the pane's bottom where it was, so the tracks grew up out of it.
    let rows = panel.sequence.borrow().rows.clone();
    let audio_rows: Vec<_> = rows.iter().filter(|row| is_audio(&panel, row.track)).collect();
    assert!(!audio_rows.is_empty() && audio_rows.iter().all(|row| (row.rect.height() - shown.unwrap_or(0.0)).abs() < SLACK), "{audio_rows:?}");
    assert!(!audio_rows.iter().any(|row| row.track == A1), "the first track went up out of view");
    panel.clear();
    panel.escape();
    let back: Vec<f32> = panel
        .edits()
        .into_iter()
        .filter_map(|edit| match edit {
            TimelineEdit::TrackHeight { height: craft_timeline::ui::DragEvent::Cancel, from, .. } => Some(from),
            _ => None,
        })
        .collect();
    assert!(!back.is_empty() && back.iter().all(|from| (from - a1.height()).abs() < SLACK), "Escape goes back to {}: {back:?}", a1.height());
    panel.fixture.release_at(end);
}

/// The edge of a pane away from the pointer stays on the row it was on while an end of the scroll bar zooms the tracks,
/// also past a track that is as tall as a track gets and grows no more.
#[trial]
fn a_scroll_bar_zoom_keeps_the_far_edge_on_its_row_past_a_track_that_is_full() {
    for at_start in [false, true] {
        let mut panel = panel_with(many(2, SCROLLED_TRACKS), None);
        panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).room(TALL_ROOM).settle();
        panel.set(|sequence| {
            // The first track and the last are at their most; the panel clamps them.
            sequence.heights = vec![(A1, TALLEST), (audio(SCROLLED_TRACKS), TALLEST)];
            sequence.scroll = Some([0.0, 0.0]);
        });
        let full = panel.shown_row(A1).rect.height();
        let pane =
            panel.sequence.borrow().rows.iter().filter(|row| row.kind == TrackKind::Audio).fold(Rect::NOTHING, |all, row| all.union(row.visible));
        let least = panel.sequence.borrow().rows.iter().find(|row| row.track == audio(2)).map(|row| row.rect.height());
        let least = least.unwrap_or_else(|| panic!("premise: the pane {pane:?} shows more than its first track, {full} tall"));
        let extent = 2.0 * full + (SCROLLED_TRACKS - 2) as f32 * least;
        // The edge that is to stay is a little past the full track's: into A2 from the top, or into the last but one.
        let into = least / 2.0;
        let scroll = if at_start { extent - full - into - pane.height() } else { full + into };
        panel.set(|sequence| sequence.scroll = Some([0.0, scroll]));
        let still = if at_start { audio(SCROLLED_TRACKS - 1) } else { audio(2) };
        // How far down its height the row is at the pane's edge.
        let share = |panel: &Panel| {
            let row = panel.shown_row(still).rect;
            let edge = if at_start { pane.bottom() } else { pane.top() };
            (edge - row.top()) / row.height()
        };
        assert!((share(&panel) - 0.5).abs() < 0.05, "premise: the edge is in the middle of {still:?}: {}", share(&panel));

        let end = if at_start { scroll } else { scroll + pane.height() } * pane.height() / extent;
        let grip = Pos2::new(pane.right() - BAR_MIDDLE, pane.top() + end + if at_start { BAR_MIDDLE } else { -BAR_MIDDLE });
        panel.clear();
        panel.fixture.drag_hold_at(grip, Vec2::new(0.0, if at_start { DRAG_TRAVEL } else { -DRAG_TRAVEL }));
        let mut heights = panel.heights();
        heights.reverse();
        assert!(
            heights.iter().find(|(track, _)| *track == still).is_some_and(|(_, height)| *height > least),
            "premise: {still:?} grows: {heights:?}"
        );
        panel.set(|sequence| sequence.heights = heights);
        assert!((share(&panel) - 0.5).abs() < 0.05, "from the start {at_start}: the edge stays in the middle of {still:?}: {}", share(&panel));
        panel.fixture.release_at(grip);
    }
}

/// When a zoom by a pane's scroll bar ends, the pane stays on the row it held while the host puts the last heights in
/// place: Escape shows the rows where they were, and a release leaves them as the drag showed them.
#[trial]
fn a_pane_stays_on_its_row_when_a_scroll_bar_zoom_ends() {
    let cases = [(false, true), (true, true), (false, false), (true, false)];
    for (kind, (at_start, cancels)) in [TrackKind::Video, TrackKind::Audio].into_iter().flat_map(|kind| cases.map(|case| (kind, case))) {
        let video = kind == TrackKind::Video;
        let (videos, audios) = if video { (TALL_SCROLLED_TRACKS, 2) } else { (2, TALL_SCROLLED_TRACKS) };
        let mut panel = panel_with(many(videos, audios), None);
        panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).room(TALL_ROOM).settle();
        panel.set(|sequence| (sequence.sizes_tracks, sequence.scroll) = (true, Some([0.0, 0.0])));
        let rows = |panel: &Panel| -> Vec<_> {
            panel.sequence.borrow().rows.iter().filter(|row| row.kind == kind && row.visible.height() > 0.0).cloned().collect()
        };
        let pane = rows(&panel).into_iter().fold(Rect::NOTHING, |all, row| all.union(row.visible));
        let tall = rows(&panel)[0].rect.height();
        // Scrolled to its start, the video pane shows the empty room over its first track.
        if video {
            panel.set(|sequence| sequence.scroll = Some([TALLEST, 0.0]));
        }
        let extent = tall * TALL_SCROLLED_TRACKS as f32 + rows(&panel)[0].rect.top() - pane.top();
        // The view stands in the middle of the rows, its edges inside a row; the video pane's scroll is from its end.
        let scroll = (extent - pane.height()) / 2.0;
        panel.set(|sequence| sequence.scroll = Some(if video { [scroll, 0.0] } else { [0.0, scroll] }));
        let before = rows(&panel);
        let end = if at_start { scroll } else { scroll + pane.height() } * pane.height() / extent;
        let grip = Pos2::new(pane.right() - BAR_MIDDLE, pane.top() + end + if at_start { BAR_MIDDLE } else { -BAR_MIDDLE });
        let by = Vec2::new(0.0, if at_start { DRAG_TRAVEL } else { -DRAG_TRAVEL });
        panel.fixture.drag_hold_at(grip, by);
        panel.fixture.settle();
        let zoomed = rows(&panel);
        assert!(zoomed[0].rect.height() > tall + SLACK, "premise: the tracks grew: {zoomed:?}");
        if cancels {
            panel.escape();
        }
        panel.fixture.release_at(grip + by);
        panel.fixture.settle();
        let kept = if cancels { before } else { zoomed };
        let ends: Vec<_> = rows(&panel).iter().map(|row| (row.track, row.rect.top())).collect();
        let same = |row: &TimelineRow| ends.iter().any(|(track, top)| *track == row.track && (top - row.rect.top()).abs() < SLACK);
        assert!(kept.iter().all(same), "{kind:?}, start {at_start}, Escape {cancels}: the rows stay at {kept:?}, not {ends:?}");
    }
}

/// A pane scrolled to its end keeps its top row while the bar's end at its bottom zooms the tracks, rather than follow the
/// end.
#[trial]
fn a_pane_at_its_end_keeps_its_top_row_while_a_scroll_bar_zooms_it() {
    let mut panel = panel_with(many(TALL_SCROLLED_TRACKS, 2), None);
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).room(TALL_ROOM).settle();
    panel.set(|sequence| (sequence.sizes_tracks, sequence.scroll) = (true, Some([0.0, 0.0])));
    let pane = panel.sequence.borrow().rows.iter().filter(|row| row.kind == TrackKind::Video).fold(Rect::NOTHING, |all, row| all.union(row.visible));
    let top = |panel: &Panel| -> (TrackId, f32, f32) {
        let sequence = panel.sequence.borrow();
        let row = sequence.rows.iter().find(|row| row.visible.contains(pane.center_top() + Vec2::new(0.0, SLACK))).expect("a row at the top");
        (row.track, (pane.top() - row.rect.top()) / row.rect.height(), row.rect.height())
    };
    let before = top(&panel);
    let grip = pane.right_bottom() - Vec2::splat(BAR_MIDDLE);
    let by = Vec2::new(0.0, -DRAG_TRAVEL);
    panel.fixture.drag_hold_at(grip, by);
    panel.fixture.settle();
    let after = top(&panel);
    assert!(after.2 > before.2 + SLACK, "premise: the tracks grew: {before:?} {after:?}");
    assert!(after.0 == before.0 && (after.1 - before.1).abs() * after.2 < 2.0 * SLACK, "the top row stays: {before:?}, not {after:?}");
    panel.fixture.release_at(grip + by);
}

/// A look without the panes' zoom bars, taken up while one is dragged, puts the tracks back, and a later drag on the
/// other pane's bar begins anew with that pane's tracks.
#[trial]
fn a_scroll_bar_zoom_ends_with_the_look_that_gives_it() {
    let mut panel = panel_with(many(TALL_SCROLLED_TRACKS, TALL_SCROLLED_TRACKS), None);
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).settle();
    let a1 = panel.shown_row(A1).rect;
    let audio_end = Pos2::new(a1.right() - BAR_MIDDLE, a1.top() + BAR_MIDDLE);
    panel.fixture.drag_hold_at(audio_end, Vec2::new(0.0, DRAG_TRAVEL));
    let dragged: Vec<TrackId> = panel.heights().into_iter().map(|(track, _)| track).collect();
    assert!(!dragged.is_empty(), "premise: the drag zooms the audio tracks");
    panel.clear();
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Standard).settle();
    let back =
        panel.edits().iter().filter(|edit| matches!(edit, TimelineEdit::TrackHeight { height: craft_timeline::ui::DragEvent::Cancel, .. })).count();
    assert!(back > 0, "the tracks go back to their heights");
    panel.fixture.release_at(audio_end);
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).settle();
    panel.clear();
    // Both panes stand at their start, so the thumb's first end is at the pane's top.
    let video_end = panel
        .sequence
        .borrow()
        .rows
        .iter()
        .filter(|row| row.kind == TrackKind::Video)
        .fold(Rect::NOTHING, |all, row| all.union(row.visible))
        .right_top()
        + Vec2::new(-BAR_MIDDLE, BAR_MIDDLE);
    panel.fixture.drag_hold_at(video_end, Vec2::new(0.0, DRAG_TRAVEL));
    let video = panel.heights();
    assert!(!video.is_empty() && video.iter().all(|(track, _)| !dragged.contains(track)), "the video tracks alone zoom: {video:?}");
    panel.fixture.release_at(video_end);
}

/// A grip drawn at the end of a thumb as short as a bar's grips let it be takes the press, where a thumb without grips
/// would be shorter.
#[trial]
fn a_grip_of_a_short_scroll_bar_thumb_takes_the_press() {
    let mut panel = panel_with(many(2, 4 * TALL_SCROLLED_TRACKS), None);
    panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video).root_value(craft_ui::style::ZoomEnds::Grips).settle();
    let a1 = panel.shown_row(A1).rect;
    panel.clear();
    let grip = Pos2::new(a1.right() - BAR_MIDDLE, a1.top() + SHORT_THUMB_GRIP);
    panel.fixture.drag_hold_at(grip, Vec2::new(0.0, -DRAG_TRAVEL));
    assert!(!panel.heights().is_empty(), "the thumb's last grip zooms the tracks");
    panel.fixture.release_at(grip);
}

/// A marquee's fixed corner stays on the content it began on while its pane scrolls under it, so the clip of the row
/// it began in stays picked.
#[trial]
fn a_marquee_stays_on_the_content_of_the_pane_it_began_in_when_panes_scroll() {
    let mut panel = panel_with(many(2, TALL_SCROLLED_TRACKS), None);
    panel.fixture.room(TALL_ROOM);
    panel.set(|sequence| sequence.clips = vec![(ClipId(8), audio(3), span(2.0, 6.0)), (ClipId(9), audio(4), span(2.0, 6.0))]);
    let from = panel.at(audio(3), 1.0);
    let to = panel.at(audio(4), 4.0);
    let a3 = panel.shown_row(audio(3)).rect;
    panel.fixture.drag_hold_at(from, to - from);
    assert!(panel.selection().contains(&ClipId(8)), "premise: the marquee covers the clip of the row it began in");
    panel.fixture.frame(vec![moved(to), wheel(-a3.height() * MARQUEE_SCROLL_ROWS)]);
    panel.fixture.frame(vec![moved(to)]);
    let scrolled = a3.top() - panel.shown_row(audio(3)).rect.top();
    // Past half a row, a corner left where it was on screen would lie below A3; under two rows A3 is still in the pane.
    assert!(scrolled > a3.height() / 2.0 && scrolled < a3.height() * 2.0, "premise: the wheel scrolled the pane by about a row: {scrolled}");
    panel.fixture.release_at(to);
    assert!(panel.selection().contains(&ClipId(8)), "the marquee still begins on A3: {:?}", panel.selection());
}

/// A running lane drag keeps its grab cursor when the pointer leaves the part it grabbed, where no press shows
/// another; a locked lane's clip shows not-allowed.
#[trial]
fn a_lane_drag_keeps_its_cursor_off_the_part() {
    let mut panel = panel();
    let body = panel.at(V1, 4.0);
    let off = panel.at(V1, 12.0);
    panel.fixture.frame(vec![moved(off)]);
    let resting = panel.fixture.cursor_icon();
    panel.fixture.drag_hold_at(body, Vec2::new(DRAG_TRAVEL, 0.0));
    let grabbing = panel.fixture.cursor_icon();
    assert_ne!(grabbing, CursorIcon::Default, "a running move shows its grab cursor");
    panel.fixture.frame(vec![moved(off)]);
    assert_eq!(panel.fixture.cursor_icon(), grabbing, "the grab cursor stays off the clip");
    assert_ne!(grabbing, resting, "with no press the same place shows another cursor");
    panel.escape();
    panel.fixture.release_at(off);

    panel.set(|sequence| sequence.locked = vec![V1]);
    panel.fixture.frame(vec![moved(body)]);
    panel.fixture.frame(Vec::new());
    assert_eq!(panel.fixture.cursor_icon(), CursorIcon::NotAllowed, "a locked lane's clip shows not-allowed");
}

/// A transition's end shows the resize cursor under the pointer, keeps it while its drag runs off the end, and lets it
/// go with the button.
#[trial]
fn a_transition_ends_resize_cursor_holds_through_its_drag_and_goes_on_release() {
    let mut panel = panel();
    panel.set(|sequence| sequence.transitions = vec![craft_timeline::ui::TransitionInfo::new(1, span(5.0, 6.0), secs(6.0)).name("Dissolve")]);
    let end = keyed_target(&panel.fixture, "timeline.transition.1.out");
    let from = end.rect.center();
    let to = from + Vec2::new(end.rect.width() + DRAG_TRAVEL, 0.0);
    panel.fixture.frame(vec![moved(from)]);
    panel.fixture.frame(Vec::new());
    let resize = panel.fixture.cursor_icon();
    assert!(matches!(resize, CursorIcon::ResizeColumn | CursorIcon::ResizeHorizontal), "the end shows a resize cursor: {resize:?}");
    panel.fixture.drag_hold_at(from, to - from);
    assert!(!end.rect.contains(to), "premise: the pointer has left the end");
    assert_eq!(panel.fixture.cursor_icon(), resize, "the resize cursor stays while the end is dragged off it");
    panel.fixture.release_at(to);
    panel.fixture.frame(Vec::new());
    assert_ne!(panel.fixture.cursor_icon(), resize, "the cursor goes with the button");
}

/// An app's transition painter draws each transition in place of the panel's own box, where a drag shows it, and is told
/// the whole span of one that runs out of view.
#[trial]
fn an_apps_transition_painter_replaces_the_panels_box() {
    let mut panel = panel();
    let transition = craft_timeline::ui::TransitionInfo::new(1, span(4.0, 8.0), secs(6.0)).name("Dissolve").selected(true);
    panel.set(|sequence| sequence.transitions = vec![transition]);
    let named = |panel: &Panel| panel.fixture.texts().iter().any(|text| text.text.contains("Dissolve"));
    assert!(named(&panel), "premise: the panel's own box shows the name");

    let places = Places::default();
    panel.set(|sequence| sequence.places = Some(places.clone()));
    let last = || places.borrow().last().cloned().expect("the painter runs");
    let node = keyed_target(&panel.fixture, "timeline.transition.1");
    let (place, info) = last();
    assert!(!named(&panel), "nothing of the panel's own box is left");
    assert!(info.selected, "the painter is handed the transition as it is");
    assert!((place.span.left() - node.rect.left()).abs() < 0.5 && (place.span.right() - node.rect.right()).abs() < 0.5, "{place:?}");
    assert_eq!(place.visible, place.span, "all of it is in view");
    assert!((place.cut - place.span.center().x).abs() < 0.5, "the cut is in the middle: {place:?}");

    let end = keyed_target(&panel.fixture, "timeline.transition.1.out").rect.center();
    let by = Vec2::new(-place.span.width() / 4.0, 0.0);
    panel.fixture.drag_hold_at(end, by);
    let dragged = last().0;
    assert!((dragged.span.left() - place.span.left()).abs() < 0.5, "the other end stays");
    assert!(dragged.span.right() < place.span.right() - 1.0, "the end follows the drag: {dragged:?}");
    panel.escape();
    panel.fixture.release_at(end + by);

    let zoom = panel.sequence.borrow().view.points_per_second;
    panel.set(|sequence| sequence.view = TimeView::new(secs(5.5), zoom));
    panel.fixture.settle();
    let cut_off = last().0;
    assert!(cut_off.span.left() < cut_off.visible.left(), "it runs out of view: {cut_off:?}");
    assert!((cut_off.span.width() - place.span.width()).abs() < 0.5, "and keeps its whole span");
}

/// A host can apply roll updates to its model while the pointer is still held.
#[trial]
fn a_transition_roll_preview_tracks_the_pointer_after_host_feedback() {
    let mut panel = panel();
    let places = Places::default();
    panel.set(|sequence| {
        sequence.transitions = vec![craft_timeline::ui::TransitionInfo::new(1, span(4.0, 8.0), secs(6.0))];
        sequence.places = Some(places.clone());
    });
    let grip = keyed_target(&panel.fixture, "timeline.transition.1.cut").rect.center();
    let zoom = panel.sequence.borrow().view.points_per_second;
    let by = Vec2::new(zoom as f32, 0.0);
    panel.fixture.drag_hold_at(grip, by);
    let (_, preview) = places.borrow().last().unwrap().clone();
    assert!(preview.cut > secs(6.9) && preview.cut < secs(7.1));
    panel.set(|sequence| sequence.transitions[0] = preview.clone());
    let (place, shown) = places.borrow().last().unwrap().clone();
    assert_eq!((shown.cut, shown.span), (preview.cut, preview.span));
    assert!((place.cut - (grip.x + by.x)).abs() < 1.0);
    panel.fixture.release_at(grip + by);
}

/// A held move reports an update when it changes, not in every frame it rests: a host that redraws on each update
/// would run every frame of a still drag twice. It reports again once the pointer moves on.
#[trial]
fn a_resting_move_reports_no_new_update_until_it_moves() {
    let mut panel = panel();
    let body = panel.at(V1, 4.0);
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    panel.fixture.drag_hold_at(body, by);
    assert!(panel.updates() > 0, "premise: the move runs");
    panel.clear();
    for _ in 0..4 {
        panel.fixture.frame(vec![moved(body + by)]);
    }
    assert_eq!(panel.updates(), 0, "a resting move reports no update");
    panel.fixture.frame(vec![moved(body + by * 2.0)]);
    assert!(panel.updates() > 0, "the move reports again once the pointer moves on");
    panel.fixture.release_at(body + by * 2.0);
    assert_eq!(panel.commits(), 1, "the release commits the move");
}

/// Each move of a track's clips is a gesture of its own, that the release ends: also when the host's preview carries
/// the clip off its row as it moves, and when the same row was dragged from before.
#[trial]
fn a_second_move_from_a_row_ends_at_its_release_as_the_first_did() {
    let mut panel = panel();
    for drag in 1..=2 {
        let body = panel.at(V1, 4.0);
        let by = panel.at(V2, 4.0) - body + Vec2::new(MOVE_TRAVEL, 0.0);
        panel.fixture.drag_hold_at(body, by);
        // The host previews the move: the clip is on the row under the pointer.
        panel.set(|sequence| sequence.clips[0].1 = V2);
        panel.fixture.frame(vec![moved(body + by * 1.1)]);
        panel.fixture.release_at(body + by * 1.1);
        let begun: Vec<_> = panel.clip_events().iter().filter(|event| matches!(event, EditEvent::Begin { .. })).map(EditEvent::id).collect();
        let ended: Vec<_> = panel
            .clip_events()
            .iter()
            .filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }))
            .map(EditEvent::id)
            .collect();
        assert_eq!(begun.len(), drag, "drag {drag} is a gesture of its own");
        assert_eq!(panel.commits(), drag, "the release commits drag {drag}");
        assert_eq!(begun, ended, "every gesture ends once");
        panel.set(|sequence| sequence.clips[0].1 = V1);
    }
}

/// A move whose button goes up in the pass its drag starts in is committed, however often the row is flicked so.
#[trial]
fn a_move_let_go_as_it_starts_is_committed() {
    let mut panel = panel();
    for flick in 1..=2 {
        let body = panel.at(V1, 4.0);
        panel.fixture.frame(vec![moved(body)]);
        panel.fixture.drag_hold_at(body, Vec2::ZERO);
        panel.fixture.release_at(body + Vec2::new(MOVE_TRAVEL, 0.0));
        panel.fixture.settle();
        assert_eq!(panel.commits(), flick, "flick {flick} is committed");
    }
}

/// The release can supply the last change of speed even if no intermediate move arrived.
#[trial]
fn a_stretch_returned_to_its_origin_on_release_commits_no_change() {
    let mut panel = panel();
    panel.set(|s| s.tool = TimelineTool::RateStretch);
    let edge = panel.at(V1, 6.0) - Vec2::new(EDGE_INSET, 0.0);
    panel.fixture.drag_hold_at(edge, Vec2::new(-TRIM_TRAVEL, 0.0));
    assert!(panel.clip_events().iter().any(|event| {
        matches!(event, EditEvent::Update { value: ClipEdit::Trim { kind: TrimKind::Stretch, delta, .. }, .. } if *delta < Tick::ZERO)
    }));
    panel.fixture.release_at(edge);
    assert_eq!(panel.commits(), 1);
    assert!(panel.clip_events().iter().any(|event| {
        matches!(event, EditEvent::Commit { after: ClipEdit::Trim { kind: TrimKind::Stretch, delta, .. }, .. } if *delta == Tick::ZERO)
    }));
}

/// A trim goes on to its release though its preview carries the clip out of the time in view, where the host lists it no
/// more.
#[trial]
fn a_trim_whose_clip_leaves_the_view_still_ends_at_its_release() {
    let mut panel = panel();
    let edge = panel.at(V1, 6.0) - Vec2::new(2.0, 0.0);
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    panel.fixture.drag_hold_at(edge, by);
    assert!(panel.updates() > 0, "premise: the trim runs");
    panel.set(|sequence| sequence.clips.retain(|(id, ..)| *id != ClipId(1)));
    panel.fixture.release_at(edge + by);
    assert_eq!(panel.commits(), 1, "the release commits the trim");
}

/// An edit the model does not allow (a linked partner on a locked track) reports no update and shows not-allowed.
#[trial]
fn a_refused_edit_reports_no_update_and_shows_not_allowed() {
    let mut panel = panel();
    let body = panel.at(V1, 4.0);
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    panel.fixture.drag_hold_at(body, by);
    assert!(panel.updates() > 0, "premise: an allowed move reports its updates");
    panel.fixture.release_at(body + by);

    panel.set(|sequence| {
        sequence.refused = vec![ClipId(1)];
        sequence.edits.clear();
    });
    panel.fixture.drag_hold_at(body, by);
    assert_eq!(panel.updates(), 0, "a refused move reports no update");
    assert_eq!(panel.fixture.cursor_icon(), CursorIcon::NotAllowed, "a refused move shows not-allowed");
    panel.fixture.release_at(body + by);
    assert_eq!(panel.updates(), 0, "nor at its release");
}

/// The rows of `kind` the panel showed in its latest pass.
fn shown_of(panel: &Panel, kind: TrackKind) -> Vec<(TrackId, Rect)> {
    let sequence = panel.sequence.borrow();
    let of_kind = |track: TrackId| sequence.tracks.iter().any(|(id, of, _)| *id == track && *of == kind);
    sequence.rows.iter().filter(|row| of_kind(row.track)).map(|row| (row.track, row.rect)).collect()
}

/// The tops of the rows both `before` and `after` show, pairwise.
fn common_tops(before: &[(TrackId, Rect)], after: &[(TrackId, Rect)]) -> Vec<(f32, f32)> {
    before.iter().filter_map(|(track, was)| after.iter().find(|(id, _)| id == track).map(|(_, now)| (was.top(), now.top()))).collect()
}

/// Every row shown before and after stands where it stood, and there is one.
fn stayed(before: &[(TrackId, Rect)], after: &[(TrackId, Rect)]) -> bool {
    let tops = common_tops(before, after);
    !tops.is_empty() && tops.iter().all(|(was, now)| (was - now).abs() < SLACK)
}

/// A row shown before and after stands elsewhere.
fn shifted(before: &[(TrackId, Rect)], after: &[(TrackId, Rect)]) -> bool {
    common_tops(before, after).iter().any(|(was, now)| (was - now).abs() >= SLACK)
}

/// The saved per-sequence scroll of each pane restores into that pane, a user scroll is written back to the pane it
/// scrolled only, and a reload of the model over the written values shows the panes as they were.
#[trial]
fn a_bound_pane_scroll_reads_and_writes_back_per_pane() {
    let bound = |saved: [f32; 2]| {
        let mut panel = panel_with(many(SCROLLED_TRACKS, SCROLLED_TRACKS), None);
        panel.fixture.root_value(craft_timeline::ui::TimelineLook::Video);
        panel.set(|sequence| sequence.scroll = Some(saved));
        panel
    };
    let base = bound([SAVED_SCROLL, SAVED_SCROLL]);
    let (video_rows, audio_rows) = (shown_of(&base, TrackKind::Video), shown_of(&base, TrackKind::Audio));

    let audio_restored = bound([SAVED_SCROLL, SAVED_SCROLL + RESTORED_STEP]);
    assert!(shifted(&audio_rows, &shown_of(&audio_restored, TrackKind::Audio)), "the saved audio scroll restores into the audio pane");
    assert!(stayed(&video_rows, &shown_of(&audio_restored, TrackKind::Video)), "the saved audio scroll leaves the video pane");
    let video_restored = bound([SAVED_SCROLL + RESTORED_STEP, SAVED_SCROLL]);
    assert!(shifted(&video_rows, &shown_of(&video_restored, TrackKind::Video)), "the saved video scroll restores into the video pane");
    assert!(stayed(&audio_rows, &shown_of(&video_restored, TrackKind::Audio)), "the saved video scroll leaves the audio pane");

    let mut panel = audio_restored;
    let saved = panel.sequence.borrow().scroll.expect("the panes are bound");
    let (over, _) = shown_of(&panel, TrackKind::Audio)[0];
    let over = panel.at(over, 10.0);
    panel.fixture.frame(vec![moved(over), wheel(-WHEEL_STEP)]);
    panel.fixture.settle();
    let written = panel.sequence.borrow().scroll.expect("the panes are bound");
    assert!((written[1] - saved[1]).abs() >= SLACK, "the wheel's scroll of the audio pane is written back: {saved:?} to {written:?}");
    assert_eq!(written[0], saved[0], "the video pane's value stays");

    let reloaded = bound(written);
    assert!(stayed(&shown_of(&panel, TrackKind::Audio), &shown_of(&reloaded, TrackKind::Audio)), "the audio pane reloads where it was");
    assert!(stayed(&shown_of(&panel, TrackKind::Video), &shown_of(&reloaded, TrackKind::Video)), "the video pane reloads where it was");
}

/// A secondary click on a header switch, the source patch among them, reports the row's context menu and toggles
/// nothing; on a host button it toggles nothing either.
#[trial]
fn a_secondary_click_on_a_switch_reports_the_rows_context_menu_and_toggles_nothing() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.source_patch = Some(V1);
        sequence.actions = vec![(V1, PLAIN_ACTIONS)];
    });
    let v1 = panel.row("V1");
    for switch in ["Toggle track targeting", "Source patch"] {
        panel.clear();
        let cell = panel.in_row(switch, v1);
        panel.secondary_click(cell.center());
        assert!(panel.menus().contains(&(Some(V1), None)), "a secondary click on {switch} reports V1's menu: {:?}", panel.menus());
        assert_eq!(panel.switches(), 0, "a secondary click on {switch} toggles nothing");
    }
    // A secondary click on an action button with no menu reports `TrackAction { secondary: true }`, not the row's
    // menu; the action trial checks that report, so here the action cell only toggles nothing.
    panel.clear();
    let action = panel.in_row(KEYFRAMES_LABEL, v1);
    panel.secondary_click(action.center());
    assert_eq!(panel.switches(), 0, "a secondary click on a host button toggles nothing");
}

/// A click on a track's source patch reaches the app as that switch turned off, as the other switches' clicks do.
#[trial]
fn a_click_on_the_source_patch_reports_the_patch_switch() {
    let mut panel = panel();
    panel.set(|sequence| sequence.source_patch = Some(V1));
    let v1 = panel.row("V1");
    let cell = panel.in_row("Source patch", v1);
    panel.clear();
    panel.fixture.click_at(cell.center());
    let patched: Vec<bool> = panel
        .edits()
        .into_iter()
        .filter_map(|edit| match edit {
            TimelineEdit::Switch { track: V1, switch: TrackSwitch::SourcePatch, value, .. } => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(patched, vec![false], "the click turns V1's source patch off");
}

/// A secondary click on a track header asks for the track's menu at the pointer, where a context menu opens, not at a
/// corner of the row.
#[trial]
fn a_secondary_click_on_a_track_header_asks_for_its_menu_at_the_pointer() {
    let mut panel = panel();
    panel.set(|sequence| sequence.source_patch = Some(V1));
    let v1 = panel.row("V1");
    let cell = panel.in_row("Source patch", v1);
    panel.clear();
    panel.secondary_click(cell.center());
    let pointers: Vec<Option<Pos2>> = panel
        .edits()
        .into_iter()
        .filter_map(|edit| match edit {
            TimelineEdit::ContextMenu { track: Some(V1), target: None, pointer, .. } => Some(pointer),
            _ => None,
        })
        .collect();
    assert!(
        matches!(pointers.as_slice(), [Some(at)] if at.distance(cell.center()) <= 1.0),
        "the menu opens where the click was, {:?}: {pointers:?}",
        cell.center()
    );
}

/// AccessKit's context-menu action on a header switch's node, the source patch's, asks for the row's menu as a
/// secondary click on the switch does: the node offers the action, and the switch stays as it was.
#[trial]
fn the_context_menu_action_on_a_switchs_node_asks_for_the_rows_menu() {
    let mut panel = panel();
    panel.set(|sequence| sequence.source_patch = Some(V1));
    let patch = keyed_target(&panel.fixture, "timeline.track.V1.sourcePatch");
    assert!(
        panel.fixture.tree().declares_key(patch.node, craft_ui::runtime::egui::access::Declared::ContextMenu),
        "the source patch's node offers its row's context menu"
    );
    panel.clear();
    panel.fixture.access(craft_ui::testing::focus::AccessActionKind::ShowContextMenu, &patch).settle();
    assert!(panel.menus().contains(&(Some(V1), None)), "the request asks for V1's menu: {:?}", panel.menus());
    assert_eq!(panel.switches(), 0, "the request toggles nothing");
}

/// A secondary click on a host button with a menu opens its entries, keyed under the button's track, and the chosen
/// one is reported with the button's rect; with no menu the click reports the button itself as secondary, and a
/// primary click reports the button.
#[trial]
fn a_secondary_click_on_an_action_with_a_menu_opens_its_entries_and_reports_the_chosen_one() {
    let mut panel = panel();
    panel.set(|sequence| sequence.actions = vec![(V1, MENU_ACTIONS), (A1, PLAIN_ACTIONS)]);
    let button = panel.in_row(VOICEOVER_LABEL, panel.row("V1"));
    panel.secondary_click(button.center());
    let entry = panel.fixture.by_label(VOICEOVER_SETTINGS_LABEL).expect("the secondary click opens the button's entries");
    assert!(panel.track_actions().is_empty(), "opening the entries reports nothing");
    let tree = panel.fixture.tree();
    let button_key = tree.key_of(button.node).map(str::to_owned).expect("the button has a key");
    let entry_key = tree.key_of(entry.node).map(str::to_owned).expect("the entry has a key");
    let track_key = button_key.strip_suffix(".voiceover").unwrap_or_else(|| panic!("the button is keyed <track key>.voiceover: {button_key}"));
    assert_eq!(entry_key.strip_suffix(".voiceover.settings"), Some(track_key), "the entry is keyed under the button's track: {entry_key}");

    panel.fixture.click(&entry);
    let got = panel.track_actions();
    assert!(
        matches!(got.as_slice(), [(track, action, anchor, false)] if *track == V1 && *action == VOICEOVER_SETTINGS && anchor.contains(button.center())),
        "the chosen entry is reported, anchored at the button: {got:?}"
    );

    panel.clear();
    let keyframes = panel.in_row(KEYFRAMES_LABEL, panel.row("A1"));
    panel.secondary_click(keyframes.center());
    let got = panel.track_actions();
    assert!(
        matches!(got.as_slice(), [(track, action, _, true)] if *track == A1 && *action == KEYFRAMES),
        "with no menu a secondary click reports the button as secondary: {got:?}"
    );

    panel.clear();
    panel.fixture.click(&button);
    let got = panel.track_actions();
    assert!(
        matches!(got.as_slice(), [(track, action, _, false)] if *track == V1 && *action == VOICEOVER),
        "a primary click reports the button: {got:?}"
    );
}

/// A track's switches are keyed under its track, as its host buttons are, so a script finds a track's targeting switch
/// by the track's key alone.
#[trial]
fn a_tracks_switches_are_keyed_under_its_track_as_its_host_buttons_are() {
    let mut panel = panel();
    panel.set(|sequence| sequence.actions = vec![(V1, MENU_ACTIONS)]);
    let v1 = panel.row("V1");
    let button = panel.in_row(VOICEOVER_LABEL, v1);
    let target = panel.in_row("Toggle track targeting", v1);
    let tree = panel.fixture.tree();
    let button_key = tree.key_of(button.node).map(str::to_owned).expect("the button has a key");
    let track_key = button_key.strip_suffix(".voiceover").unwrap_or_else(|| panic!("the button is keyed <track key>.voiceover: {button_key}"));
    assert_eq!(tree.key_of(target.node), Some(format!("{track_key}.target").as_str()), "the targeting switch is keyed under the track");
}

/// Under the lettered look an audio track's Mute and Solo show their letters on faces that take their measured column,
/// wider than an icon switch's square, so the letter is not cut to an ellipsis; each keeps its full name.
#[trial]
fn lettered_mute_and_solo_faces_are_wider_than_an_icon_switch() {
    let mut panel = panel();
    let shown = panel.sequence.clone();
    panel.fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(SwitchFaces::Letters);
            },
            |ui| show(&shown, ui),
        );
    });
    panel.fixture.room(PANEL_ROOM);
    panel.fixture.settle();
    let a1 = panel.row("A1");
    let lock = panel.in_row("Toggle Track Lock", a1);
    for name in ["Mute Track", "Solo Track"] {
        let face = panel.in_row(name, a1);
        assert!(
            face.rect.width() > lock.rect.width() + 0.5,
            "{name}'s lettered face is wider than the lock's square: {:?} against {:?}",
            face.rect,
            lock.rect
        );
    }
}

/// Under `TimelineLook::Video` the buttons on a track's header line stand one control height apart, as a video
/// editor's header puts them: the lettered Mute and Solo take a glyph switch's column, not their measured width. The
/// standard look keeps its measured lettered faces.
#[trial]
fn the_video_look_stands_the_header_faces_at_one_pitch() {
    let faces = |video: bool| {
        let mut panel = panel();
        let shown = panel.sequence.clone();
        panel.fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(SwitchFaces::Letters);
                    if video {
                        overrides.values.set(craft_timeline::ui::TimelineLook::Video);
                    }
                },
                |ui| show(&shown, ui),
            );
        });
        panel.fixture.room(PANEL_ROOM);
        panel.fixture.settle();
        let a1 = panel.row("A1");
        ["Toggle Track Lock", "Mute Track", "Solo Track"].map(|name| panel.in_row(name, a1).rect)
    };
    let [_, mute, _] = faces(false);
    let [lock, video_mute, video_solo] = faces(true);
    let pitch = video_solo.center().x - video_mute.center().x;
    assert!((video_mute.width() - lock.width()).abs() < 0.01, "a lettered switch is as wide as a glyph switch: {video_mute:?} against {lock:?}");
    assert!(video_mute.width() < mute.width(), "narrower than the measured lettered face: {video_mute:?} against {mute:?}");
    assert!((pitch - video_mute.width()).abs() < 0.01, "Mute and Solo stand one switch apart: {pitch} against {video_mute:?}");
}

/// Under the labelled layout the track's name moves onto its targeting switch, and the header's name column (its
/// height toggle) follows the switches; the switch keeps its key under the track and its name.
#[trial]
fn labelled_targets_keep_their_key_and_name_and_the_name_column_follows_the_switches() {
    let mut panel = panel();
    let shown = panel.sequence.clone();
    panel.fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(HeaderLayout::LabelTarget);
            },
            |ui| show(&shown, ui),
        );
    });
    panel.fixture.room(PANEL_ROOM);
    panel.fixture.settle();
    let v1 = panel.row("V1");
    let target = panel.in_row("Toggle track targeting", v1);
    let tree = panel.fixture.tree();
    let key = tree.key_of(target.node).map(str::to_owned).expect("the targeting switch has a key");
    assert!(key.ends_with(".target"), "the targeting switch keeps its key under the track: {key}");
    let header = tree
        .keys()
        .into_iter()
        .filter(|node| tree.name_of(*node) == Some("V1"))
        .filter_map(|node| panel.fixture.target(node))
        .map(|node| node.rect)
        .find(|rect| rect.width() < v1.width() && v1.contains(rect.center()))
        .expect("the header keeps its node named for the track");
    assert!(header.left() >= target.rect.right() - 0.5, "the name column follows the targeting switch: {header:?} against {:?}", target.rect);
}

/// Under the labelled layout each pane's first line holds only its own tracks' switches: the video pane declares no
/// empty Mute and Solo cells, so its name column begins where the audio pane's Mute does, and both panes' lanes still
/// begin at one x.
#[trial]
fn a_labelled_pane_lines_up_only_its_own_switches() {
    let mut panel = panel();
    let shown = panel.sequence.clone();
    panel.fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(HeaderLayout::LabelTarget);
            },
            |ui| show(&shown, ui),
        );
    });
    panel.fixture.room(PANEL_ROOM);
    panel.fixture.settle();
    let (v1, a1) = (panel.row("V1"), panel.row("A1"));
    let mute = panel.in_row("Mute Track", a1);
    let tree = panel.fixture.tree();
    let name = tree
        .keys()
        .into_iter()
        .filter(|node| tree.name_of(*node) == Some("V1"))
        .filter_map(|node| panel.fixture.target(node))
        .map(|node| node.rect)
        .find(|rect| rect.width() < v1.width() && v1.contains(rect.center()) && rect.left() > panel.in_row("Toggle track targeting", v1).rect.right())
        .expect("V1's name column has its node");
    assert!(name.left() <= mute.rect.left() + 0.5, "V1's name column begins where A1's Mute does: {name:?} against {:?}", mute.rect);
    assert!((panel.shown_row(V1).lane_left - panel.shown_row(A1).lane_left).abs() < 0.01, "both panes' lanes begin at one x");
}

/// The labelled headers fit their widest name with its digits as the widest digit: renumbering a track leaves the lanes
/// where they were, so a sequence opened with other track numbers keeps the fit of the one it replaced.
#[trial]
fn renumbering_a_track_leaves_the_labelled_lanes_in_place() {
    let lane_left = |name: &str| {
        let mut panel = panel_with(named(&[(V1, TrackKind::Video, name), (A1, TrackKind::Audio, "A1")]), None);
        let shown = panel.sequence.clone();
        panel.fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(HeaderLayout::LabelTarget);
                },
                |ui| show(&shown, ui),
            );
        });
        panel.fixture.room(PANEL_ROOM);
        panel.fixture.settle();
        panel.shown_row(V1).lane_left
    };
    let (short, one, eight) = (lane_left("V1"), lane_left("Dialogue 1"), lane_left("Dialogue 8"));
    assert!(one > short + 1.0, "a long name widens the labelled headers: {one} against {short}");
    assert!((one - eight).abs() < 0.01, "renumbering the track keeps the lanes in place: {one} against {eight}");
}

/// A row scrolled partly out of its pane is over a point only inside the pane: its `visible` part stays in the pane
/// while its laid-out rect reaches past it, under the ruler.
#[trial]
fn a_row_scrolled_out_of_its_pane_is_visible_only_inside_it() {
    let mut panel = panel_with(many(8, 1), None);
    panel.set(|sequence| sequence.height = Some(80.0));
    let rows = panel.sequence.borrow().rows.clone();
    let video: Vec<_> = rows.iter().filter(|row| row.kind == TrackKind::Video).collect();
    let pane_top = video.iter().map(|row| row.visible.top()).fold(f32::INFINITY, f32::min);
    let cut = video.iter().find(|row| row.rect.top() < pane_top - 0.5).expect("a video row reaches past the top of its pane");
    assert!(cut.visible.height() < cut.rect.height(), "only part of the row is visible: {:?} of {:?}", cut.visible, cut.rect);
    assert!(cut.rect.contains_rect(cut.visible), "the visible part lies inside the row: {:?} of {:?}", cut.visible, cut.rect);
    let whole = video.iter().find(|row| row.rect.top() >= pane_top).expect("a video row lies wholly in its pane");
    assert_eq!(whole.visible, whole.rect, "a row wholly in its pane is visible whole");
}

/// The divider shares the room under the ruler with the Mix row on the audio side (FilmCraft `timeline.rs:326`): the
/// Mix row takes its height from the audio pane, and the video pane keeps the height it has without one.
#[trial]
fn the_mix_row_takes_its_room_from_the_audio_pane() {
    let extents = |master: Option<f32>| {
        let panel = panel_with(many(SCROLLED_TRACKS, SCROLLED_TRACKS), master);
        let rows = panel.sequence.borrow().rows.clone();
        let extent = |kind: TrackKind| {
            let shown = rows.iter().filter(|row| row.kind == kind && row.visible.height() > 0.0);
            let (top, bottom) =
                shown.fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), row| (top.min(row.visible.top()), bottom.max(row.visible.bottom())));
            bottom - top
        };
        (extent(TrackKind::Video), extent(TrackKind::Audio))
    };
    let (video, audio) = extents(Some(0.0));
    let (plain_video, plain_audio) = extents(None);
    assert!(audio < plain_audio - 1.0, "the Mix row takes room from the audio pane: {audio} with it, {plain_audio} without");
    assert!((video - plain_video).abs() < 1.0, "the video pane keeps its height beside a Mix row: {video} with it, {plain_video} without");
}

/// A drop just above the audio pane, over the divider or the video pane, lands on no audio row scrolled up out of its
/// pane: that row's laid-out rect reaches there, but only its visible part takes a point.
#[trial]
fn a_drop_lands_on_no_row_scrolled_out_of_its_pane() {
    let mut panel = panel_with(many(SCROLLED_TRACKS, SCROLLED_TRACKS), None);
    panel.set(|sequence| {
        sequence.scroll = Some([0.0, 0.0]);
        sequence.drops = true;
    });
    // A row and a half down, so the audio pane's top cuts a row.
    let row = panel.shown_row(A1).rect.height();
    panel.set(|sequence| sequence.scroll = Some([0.0, row * 1.5]));
    let rows = panel.sequence.borrow().rows.clone();
    let audio_top = rows
        .iter()
        .filter(|row| row.kind == TrackKind::Audio && row.visible.height() > 0.0)
        .map(|row| row.visible.top())
        .fold(f32::INFINITY, f32::min);
    let video_bottom = rows.iter().filter(|row| row.kind == TrackKind::Video).map(|row| row.visible.bottom()).fold(f32::NEG_INFINITY, f32::max);
    assert!(video_bottom < audio_top, "premise: the divider stands between the panes: {video_bottom} to {audio_top}");
    // On the divider, where no row is visible.
    let y = f32::midpoint(video_bottom, audio_top);
    let hidden = rows
        .iter()
        .find(|row| row.kind == TrackKind::Audio && row.rect.y_range().contains(y))
        .expect("premise: an audio row scrolled up past its pane reaches over the point");
    assert!(!hidden.visible.y_range().contains(y), "premise: the point is outside the row's visible part");
    let item = panel.fixture.by_label(ITEM_LABEL).expect("the bin item shows over the panel").center();
    let over = Pos2::new(panel.at(V1, 8.0).x, y);
    panel.fixture.drag_at(item, over - item);
    let drops = dropped(&panel.sequence.borrow());
    assert!(drops.iter().all(|drop| drop.track != Some(hidden.track)), "no drop lands on the hidden {:?}: {drops:?}", hidden.track);
}

const RECORD_ON: &[TrackAction<'static>] = &[TrackAction::new(VOICEOVER, "mic", VOICEOVER_LABEL).on(true).kind(ActionKind::Record)];
const PLAIN_ON: &[TrackAction<'static>] = &[TrackAction::new(VOICEOVER, "mic", VOICEOVER_LABEL).on(true)];

/// An armed record button in a track's header lights as a record switch does under the status look: its on
/// toggle resolves a look no plain on toggle in the same header resolves.
#[trial]
fn an_armed_record_action_lights_apart_from_a_plain_one_under_the_status_look() {
    let toggle = std::any::type_name::<ToggleButton<'static>>();
    let styles = |actions: &'static [TrackAction<'static>]| {
        let mut panel = panel();
        panel.set(|sequence| sequence.actions = vec![(A1, actions)]);
        let shown = panel.sequence.clone();
        panel.fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(SwitchTones::Status);
                },
                |ui| show(&shown, ui),
            );
        });
        panel.fixture.room(PANEL_ROOM);
        panel.fixture.settle();
        let _ = panel.in_row(VOICEOVER_LABEL, panel.row("A1"));
        panel.fixture.styles_of(toggle)
    };
    let plain = styles(PLAIN_ON);
    let record = styles(RECORD_ON);
    assert!(
        record.iter().any(|seen| !plain.iter().any(|other| other.looks.same_as(&seen.looks))),
        "the armed record button resolves a look of its own"
    );
}

/// A host that names its own part for a switch column finds that column's switches by it, still under the track: an
/// app keeps the ids its scripts used (FilmCraft's `.locked`), whatever the column's key.
#[trial]
fn a_switch_column_the_host_names_keys_its_switches_by_the_hosts_part() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.actions = vec![(V1, MENU_ACTIONS)];
        sequence.switch_parts = vec![(stack::TARGET, "targeted")];
    });
    let v1 = panel.row("V1");
    let button = panel.in_row(VOICEOVER_LABEL, v1);
    let target = panel.in_row("Toggle track targeting", v1);
    let tree = panel.fixture.tree();
    let button_key = tree.key_of(button.node).map(str::to_owned).expect("the button has a key");
    let track_key = button_key.strip_suffix(".voiceover").unwrap_or_else(|| panic!("the button is keyed <track key>.voiceover: {button_key}"));
    assert_eq!(tree.key_of(target.node), Some(format!("{track_key}.targeted").as_str()), "the switch is keyed by the host's part");
}

/// Escape cancels a lane move, a trim and a marquee: the gestures report their cancel, the release after it commits
/// nothing, and the marquee puts back the selection it began with.
#[trial]
fn a_lane_move_trim_or_marquee_cancels_on_escape_and_commits_nothing() {
    let mut panel = panel();
    let by = Vec2::new(MOVE_TRAVEL, 0.0);
    let body = panel.at(V1, 4.0);
    let edge = panel.at(V1, CLIP_START_SECONDS) + Vec2::new(EDGE_INSET, 0.0);
    for (what, from) in [("move", body), ("trim", edge)] {
        panel.clear();
        panel.fixture.drag_hold_at(from, by);
        assert!(panel.updates() > 0, "premise: the {what} runs");
        panel.escape();
        panel.fixture.release_at(from + by);
        assert!(panel.clip_events().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "Escape cancels the {what}");
        assert_eq!(panel.commits(), 0, "the release after Escape commits no {what}");
    }

    panel.set(|sequence| sequence.selection.clear());
    panel.clear();
    let from = panel.at(V1, 9.0) - Vec2::new(0.0, MARQUEE_RISE);
    let to = panel.at(V1, 4.0) + Vec2::new(0.0, MARQUEE_RISE);
    panel.fixture.drag_hold_at(from, to - from);
    assert_eq!(panel.selection(), vec![ClipId(1)], "premise: the marquee picks the clip it covers");
    panel.escape();
    panel.fixture.release_at(to);
    assert!(panel.selection().is_empty(), "Escape puts back the selection the marquee began with");
    assert_eq!(panel.commits(), 0, "the marquee commits no clip edit");
}

/// A Shift marquee adds to the selection held at the press: pulled back off a clip it covered, the clip drops out
/// again, though the host had taken it into the selection meanwhile.
#[trial]
fn a_shift_marquee_adds_to_the_selection_the_press_began_with() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips.push((ClipId(3), V1, span(9.0, 12.0)));
        sequence.selection = vec![ClipId(3)];
    });
    let rise = Vec2::new(0.0, MARQUEE_RISE);
    let from = panel.at(V1, 0.5) - rise;
    let over = panel.at(V1, 4.0) + rise;
    let back = panel.at(V1, 1.0) + rise;
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.drag_hold_at(from, over - from);
    assert_eq!(panel.selection(), vec![ClipId(1), ClipId(3)], "premise: a Shift marquee adds the clip it covers");
    panel.fixture.frame(vec![moved(back)]);
    panel.fixture.release_at(back);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(panel.selection(), vec![ClipId(3)], "the marquee adds to the selection of its press only");
}

/// A compact clip body (too short for a picture under its name band) gives the picture the whole body, the name band inside it; a
/// tall one gives the picture the part of the body below the name band.
#[trial]
fn a_compact_clip_face_gives_the_picture_the_whole_body_and_a_tall_one_the_part_below_the_name_band() {
    let faces: Faces = Rc::default();
    let mut panel = panel();
    let face_at = |panel: &mut Panel, height: f32| -> (ClipFace, Rect) {
        faces.borrow_mut().clear();
        panel.set(|sequence| {
            sequence.faces = Some(faces.clone());
            sequence.height = Some(height);
        });
        let face =
            faces.borrow().iter().rev().find(|(clip, _)| *clip == ClipId(1)).map(|(_, face)| face.clone()).expect("the content painted clip 1");
        (face, panel.shown_row(V1).rect)
    };

    let (face, row) = face_at(&mut panel, SHORTEST);
    assert!(row.height() < 2.0 * face.name_band.height(), "premise: the least track height is compact: {row:?}, {face:?}");
    assert!(face.picture.expand(HAIRLINE_SLACK).contains_rect(face.name_band), "a compact picture holds the name band: {face:?}");

    let (face, row) = face_at(&mut panel, TALLEST);
    assert!(row.height() >= 2.0 * face.name_band.height(), "premise: the most track height is tall: {row:?}, {face:?}");
    assert!(face.picture.top() >= face.name_band.bottom() - SLACK, "a tall picture lies below the name band: {face:?}");
    assert!(row.expand(SLACK).contains_rect(face.picture), "a tall picture lies inside the body: {row:?}, {face:?}");
    assert!(face.picture.height() > 0.0, "a tall picture has room: {face:?}");
}

/// While a zoom eases, a clip's face reports the picture's width at the zoom the view settled at before the ease, so
/// thumbnails laid out there stretch with the clip; once the zoom settles it is the picture's own width again.
#[trial]
fn a_clip_face_keeps_the_settled_zooms_width_while_a_zoom_eases() {
    let faces: Faces = Rc::default();
    let mut panel = panel();
    panel.set(|sequence| sequence.faces = Some(faces.clone()));
    let latest = |faces: &Faces| faces.borrow().iter().rev().find(|(clip, _)| *clip == ClipId(1)).map(|(_, face)| face.clone()).expect("clip 1");
    let rest = latest(&faces);
    assert_eq!(rest.settled_width, rest.picture.width(), "at rest the settled width is the picture's");

    // The ease starts in the frame that sees the new zoom and moves in the frames after it.
    panel.sequence.borrow_mut().view.points_per_second *= 2.0;
    panel.fixture.frame(Vec::new());
    panel.fixture.advance(0.05).frame(Vec::new());
    let easing = latest(&faces);
    assert!(easing.picture.width() > rest.picture.width(), "premise: the zoom in has begun: {rest:?}, {easing:?}");
    assert!(
        (easing.settled_width - rest.picture.width()).abs() < SLACK,
        "the face keeps the width the picture had at the settled zoom: {rest:?}, {easing:?}"
    );

    // Past the ease's end.
    panel.fixture.advance(2.0).settle();
    let settled = latest(&faces);
    assert!(settled.picture.width() > easing.picture.width(), "premise: the zoom went on: {easing:?}, {settled:?}");
    assert_eq!(settled.settled_width, settled.picture.width(), "once the zoom settles the width is the picture's again: {settled:?}");
}

/// An access Click on the Mix row's level opens it with the whole value selected, as a click on any inline number
/// does, so the first typed number replaces the level rather than joining it.
#[trial]
fn an_access_click_on_the_mix_level_selects_its_value_for_typing() {
    let mut panel = panel_with(named(&[(V1, TrackKind::Video, "V1"), (A1, TrackKind::Audio, "A1")]), Some(-3.0));
    let level = keyed_target(&panel.fixture, "timeline.mix.volume");
    panel.fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &level).settle();
    panel.fixture.type_text("7").settle();
    panel.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let typed = panel.sequence.borrow().edits.iter().rev().find_map(|edit| match edit {
        TimelineEdit::MasterVolume(event) => event.value().copied(),
        _ => None,
    });
    assert_eq!(typed, Some(7.0), "the typed number replaced the selected level");
}

/// Where V1's clip name stands under `look`, and V1's row.
fn clip_name_in(look: craft_timeline::ui::TimelineLook) -> (Rect, Rect) {
    let mut panel = panel();
    panel.fixture.root_value(look);
    panel.set(|sequence| sequence.height = Some(60.0));
    let row = panel.shown_row(V1).rect;
    let name = panel
        .fixture
        .texts()
        .iter()
        .find(|run| run.text == "Clip" && row.contains(run.rect.center()))
        .map(|run| run.rect)
        .expect("V1's clip name is painted");
    (name, row)
}

/// A clip's name stands a pad in from its top, in the middle of the rest of its height; under
/// `TimelineLook::Video` it stands in the band at the clip's top, over the picture below.
#[trial]
fn a_clips_name_sits_in_its_body_or_in_the_video_looks_top_band() {
    let (standard, row) = clip_name_in(craft_timeline::ui::TimelineLook::Standard);
    assert!(standard.center().y > row.top() + row.height() / 3.0, "the standard name stands down the clip: {standard:?} in {row:?}");
    let standard_inset = standard.top() - row.top();
    let (video, row) = clip_name_in(craft_timeline::ui::TimelineLook::Video);
    let video_inset = video.top() - row.top();
    assert!(video_inset < standard_inset - 2.0, "the video name stands higher in its clip: {video_inset} against {standard_inset}");
    assert!(video.center().y < row.top() + row.height() / 3.0, "in the clip's top band: {video:?} in {row:?}");
}

/// A locked track's clips take no press: a click does not pick one. Under `LockedClips::Pickable` the click still
/// picks it, and its drag is still refused.
#[trial]
fn a_locked_clip_is_picked_only_where_the_app_lets_locked_clips_be_picked() {
    for (pickable, picked) in [(false, false), (true, true)] {
        let mut panel = panel();
        if pickable {
            panel.fixture.root_value(craft_timeline::ui::LockedClips::Pickable);
        }
        panel.set(|sequence| sequence.locked = vec![V1]);
        let body = panel.at(V1, 4.0);
        panel.fixture.click_at(body);
        panel.fixture.settle();
        assert_eq!(panel.selection().contains(&ClipId(1)), picked, "pickable {pickable}: the click picked the locked clip");
        panel.fixture.drag_hold_at(body, Vec2::new(DRAG_TRAVEL, 0.0));
        panel.fixture.release_at(body + Vec2::new(DRAG_TRAVEL, 0.0));
        assert_eq!(panel.committed_move(), None, "pickable {pickable}: the locked clip does not move");
    }
}

/// A wheel turn every frame is a new zoom every frame: the view keeps zooming under it, and does not wait for the wheel
/// to stop.
#[trial]
fn a_zoom_follows_a_wheel_that_keeps_turning() {
    let mut panel = panel();
    let shown = |panel: &Panel| panel.sequence.borrow().axis.expect("the panel ran its body").view.points_per_second;
    let rest = shown(&panel);
    for _ in 0..20 {
        panel.sequence.borrow_mut().view.points_per_second *= 1.05;
        panel.fixture.advance(1.0 / 60.0).frame(Vec::new());
    }
    let asked = panel.sequence.borrow().view.points_per_second;
    assert!(shown(&panel) > (rest * asked).sqrt(), "more than half way after a third of a second: {rest} to {asked}, now {}", shown(&panel));
    panel.fixture.advance(2.0).settle();
    assert!((shown(&panel) - asked).abs() / asked < 1e-3, "it arrives: {asked}, now {}", shown(&panel));
}

/// A zoom the app sets after the timeline rested eases from the zoom at rest: the time at rest is no part of the ease.
#[trial]
fn a_zoom_set_after_a_rest_eases() {
    let mut panel = panel();
    let shown = |panel: &Panel| panel.sequence.borrow().axis.expect("the panel ran its body").view.points_per_second;
    let rest = shown(&panel);
    panel.sequence.borrow_mut().view.points_per_second *= 2.0;
    panel.fixture.advance(1.0).frame(Vec::new());
    assert!((shown(&panel) - rest).abs() / rest < 1e-3, "the ease starts at the zoom at rest: {rest}, now {}", shown(&panel));
    panel.fixture.advance(1.0 / 60.0).frame(Vec::new());
    let easing = shown(&panel);
    assert!(easing > rest * 1.01 && easing < rest * 1.99, "it eases: {rest} to {}, now {easing}", rest * 2.0);
    panel.fixture.advance(2.0).settle();
    assert!((shown(&panel) - rest * 2.0).abs() / rest < 1e-3, "it arrives, now {}", shown(&panel));
}

/// While a zoom in eases, the panel still shows the clips on both sides that will be out of view at its end.
#[trial]
fn a_zoom_in_keeps_the_clips_in_view_while_it_eases() {
    let mut panel = panel();
    let faces: Faces = Rc::default();
    let ends = [(ClipId(1), 5.0, 7.2), (ClipId(4), 26.5, 29.0)];
    panel.set(|sequence| {
        sequence.cull = true;
        sequence.faces = Some(faces.clone());
        sequence.clips = ends.iter().map(|&(clip, from, to)| (clip, V1, span(from, to))).collect();
    });
    let middle = panel.at(V1, 15.0);
    panel.fixture.frame(vec![moved(middle)]);
    let turn = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::Y * 100.0,
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::ALT,
        source: egui::MouseWheelSource::Wheel,
    };
    panel.fixture.hold(Modifiers::ALT).frame(vec![turn]).hold(Modifiers::NONE);
    let mut eased = [0, 0];
    for _ in 0..30 {
        faces.borrow_mut().clear();
        panel.fixture.advance(1.0 / 60.0).frame(Vec::new());
        let (axis, row) = (panel.sequence.borrow().axis.expect("the panel ran its body"), panel.shown_row(V1));
        for (count, (clip, from, to)) in eased.iter_mut().zip(ends) {
            let (from, to) = (axis.x_of(secs(from), row.lane_left), axis.x_of(secs(to), row.lane_left));
            if to > row.lane_left + SLACK && from < row.rect.right() - SLACK {
                *count += 1;
                assert!(faces.borrow().iter().any(|(shown, _)| *shown == clip), "{clip:?} is in view, {from} to {to}, and not shown");
            }
        }
    }
    assert!(eased.iter().all(|frames| (1..30).contains(frames)), "premise: both clips left the view as the zoom eased: {eased:?}");
}

/// A drag of a transition ends the gesture it began, also when a zoom under it takes the transition out of view
/// and the host no longer lists it.
#[trial]
fn a_transition_drag_ends_when_the_zoom_takes_the_transition_out_of_view() {
    for escape in [false, true] {
        let mut panel = panel();
        let dissolve = craft_timeline::ui::TransitionInfo::new(1, span(32.0, 35.0), secs(33.5)).name("Dissolve");
        panel.set(|sequence| {
            sequence.cull = true;
            sequence.transitions = vec![dissolve];
        });
        let body = keyed_target(&panel.fixture, "timeline.transition.1").rect;
        let from = body.left_center() + Vec2::new(body.width() * 0.3, 0.0);
        panel.fixture.drag_hold_at(from, Vec2::new(-DRAG_TRAVEL, 0.0));
        panel.sequence.borrow_mut().view.points_per_second *= 1.5;
        panel.fixture.frame(Vec::new()).advance(2.0).settle();
        let view = panel.sequence.borrow().view;
        let asked = TimeRange::from_bounds(view.start, view.time_at(panel.shown_row(V1).rect.width(), 0.0));
        assert!(!asked.overlaps(&span(32.0, 35.0)), "premise: the host lists the transition no longer: {asked:?}");
        if escape {
            panel.escape();
        }
        panel.fixture.release_at(from - Vec2::new(DRAG_TRAVEL, 0.0));
        panel.fixture.settle();
        let events: Vec<_> =
            panel.edits().into_iter().filter_map(|edit| if let TimelineEdit::Transition(event) = edit { Some(event) } else { None }).collect();
        let begun: Vec<_> = events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).map(EditEvent::id).collect();
        assert_eq!(begun.len(), 1, "premise: the drag began one gesture: {events:?}");
        let ends: Vec<_> = events.iter().filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).collect();
        assert!(
            matches!(ends[..], [end] if end.id() == begun[0] && matches!(end, EditEvent::Cancel { .. }) == escape),
            "escape {escape}: the gesture ends once, as the press does: {events:?}"
        );
    }
}

/// The time shift and track shift of the last committed move.
fn committed_shift(panel: &Panel) -> Option<(Tick, i32)> {
    panel.clip_events().into_iter().rev().find_map(|event| match event {
        EditEvent::Commit { after: ClipEdit::Move { delta, track_delta, .. }, .. } => Some((delta, track_delta)),
        _ => None,
    })
}

/// From clip 1's body on V1 to V2's row, two seconds later.
fn up_and_later(panel: &Panel) -> (Pos2, Pos2) {
    (panel.at(V1, CLIP_START_SECONDS + 1.0), panel.at(V2, CLIP_START_SECONDS + 3.0))
}

#[trial]
fn a_drag_to_another_track_moves_the_clip_in_time_as_well() {
    let mut panel = panel();
    let (from, to) = up_and_later(&panel);
    panel.fixture.drag_hold_at(from, to - from);
    panel.fixture.release_at(to);
    let (delta, track_delta) = committed_shift(&panel).expect("the drag commits a move");
    assert_ne!(track_delta, 0, "premise: the drag reaches another track");
    assert_ne!(delta, Tick::ZERO, "premise: without Shift the pointer's time counts");
}

fn assert_move_origin(panel: &Panel, expected: TrackId) {
    let events = panel.clip_events();
    let updates: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Update { value: ClipEdit::Move { origin_track, .. }, .. } => Some(*origin_track),
            _ => None,
        })
        .collect();
    assert!(!updates.is_empty(), "the move has a preview");
    assert!(updates.iter().all(|origin| *origin == Some(expected)), "{updates:?}");
    assert!(
        events.iter().any(|event| {
            matches!(event, EditEvent::Commit { after: ClipEdit::Move { origin_track, .. }, .. } if *origin_track == Some(expected))
        })
    );
}

#[trial]
fn a_clip_move_keeps_its_origin_track_over_a_different_track() {
    let mut panel = panel();
    // The origin is the pressed row, not the first selected clip or the drop row.
    panel.set(|sequence| sequence.selection = vec![ClipId(2), ClipId(1)]);
    let (from, to) = up_and_later(&panel);
    panel.fixture.drag_hold_at(from, to - from);
    panel.fixture.release_at(to);
    assert_move_origin(&panel, V1);
}

#[trial]
fn a_shift_drag_moves_a_clip_to_another_track_without_changing_its_time() {
    let mut panel = panel();
    let (from, to) = up_and_later(&panel);
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.drag_hold_at(from, to - from);
    panel.fixture.release_at(to);
    panel.fixture.hold(Modifiers::NONE);
    let (delta, track_delta) = committed_shift(&panel).expect("the drag commits a move");
    assert_ne!(track_delta, 0, "the clip changes track");
    assert_eq!(delta, Tick::ZERO, "and keeps its time");
}

#[trial]
fn releasing_shift_during_a_drag_frees_the_time_again() {
    let mut panel = panel();
    let (from, to) = up_and_later(&panel);
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.drag_hold_at(from, to - from);
    panel.fixture.hold(Modifiers::NONE);
    let on = to + Vec2::new(8.0, 0.0);
    panel.fixture.frame(vec![moved(on)]);
    panel.fixture.release_at(on);
    let (delta, _) = committed_shift(&panel).expect("the drag commits a move");
    assert_ne!(delta, Tick::ZERO, "with Shift up, the pointer's time counts again");
}

#[trial]
fn a_shift_drag_never_changes_the_selection() {
    for selected in [vec![ClipId(3)], vec![ClipId(1), ClipId(3)]] {
        let mut panel = panel();
        let held = selected.clone();
        panel.set(move |sequence| {
            sequence.clips.push((ClipId(3), V1, span(9.0, 12.0)));
            sequence.selection = held;
        });
        let (from, to) = up_and_later(&panel);
        panel.fixture.hold(Modifiers::SHIFT);
        panel.fixture.drag_hold_at(from, to - from);
        panel.fixture.release_at(to);
        panel.fixture.hold(Modifiers::NONE);
        assert_eq!(panel.selection(), selected, "a drag with Shift held selects and deselects nothing");
        assert!(panel.committed_move().is_some_and(|clips| clips.contains(&ClipId(1))), "and still moves the pressed clip");
    }
}

#[trial]
fn a_shift_click_still_adds_to_the_selection() {
    let mut panel = panel();
    panel.set(|sequence| {
        sequence.clips.push((ClipId(3), V1, span(9.0, 12.0)));
        sequence.selection = vec![ClipId(3)];
    });
    let on = panel.at(V1, CLIP_START_SECONDS + 1.0);
    panel.fixture.hold(Modifiers::SHIFT);
    panel.fixture.click_at(on);
    panel.fixture.hold(Modifiers::NONE);
    assert_eq!(panel.selection(), vec![ClipId(1), ClipId(3)]);

    // Both selected clip buttons report pressed, including the one without focus.
    panel.fixture.settle();
    let tree = panel.fixture.tree();
    for id in [ClipId(1), ClipId(2), ClipId(3)] {
        let clip = keyed_target(&panel.fixture, &format!("timeline.clip.{}", id.0));
        assert_eq!(tree.toggled_of(clip.node), Some(craft_behavior::Mixed::Same(panel.selection().contains(&id))), "{id:?}");
    }
}

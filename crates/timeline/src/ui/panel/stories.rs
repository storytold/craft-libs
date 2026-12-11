//! Stories of `Timeline`: a 30 s sequence at 29.97 drop-frame over an in-memory model: V1 and V2 with four clips (one
//! selected, one disabled), A1 and A2 with two, a marker, In and Out set and the playhead at 5 s. The titled stories add
//! transitions, picked edit points and a gap, value lines, a tool chooser, a locked track and drops to that sequence.

use super::{Timeline, TimelineEdit, TopStrip};
use crate::clips::{ClipEdge, ClipEdit, TrimKind};
use crate::markers::{Marker, MarkerColor, MarkerId};
use crate::model::{ClipId, ClipInfo, EditPointInfo, TimelineModel, TrackId, TrackInfo, TrackKind, ValueKey, ValueLineInfo};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::clips::TimelineTool;
use crate::ui::drops::{DropHover, DropPreview};
use crate::ui::transition::{TransitionEdit, TransitionEnds, TransitionInfo};
use craft_behavior::{ColumnWidth, IconId, Proposal, Selection, SelectionModel as _};
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::drag::OsFiles;
use craft_ui::style::DataColor;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, Rect, Ui};
use std::cell::Cell;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const RATE: FrameRate = FrameRate::FPS_29_97;
const SEQUENCE_SECONDS: f64 = 30.0;
/// The seconds the panel shows when the story starts.
const SHOWN_SECONDS: f64 = 32.0;

const V1: TrackId = TrackId(1);
const V2: TrackId = TrackId(2);
const A1: TrackId = TrackId(3);
const A2: TrackId = TrackId(4);

fn secs(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

fn span(from: f64, to: f64) -> TimeRange {
    TimeRange::from_bounds(secs(from), secs(to))
}

struct TrackData {
    id: TrackId,
    kind: TrackKind,
    name: &'static str,
    locked: bool,
    muted: bool,
}

struct ClipData {
    id: ClipId,
    track: TrackId,
    range: TimeRange,
    name: &'static str,
    label: u8,
    enabled: bool,
}

/// The points and keys of a value line.
struct LineData {
    points: Vec<(Tick, f32)>,
    keys: Vec<ValueKey>,
}

impl LineData {
    /// A line through `points` with a key at each inner point.
    fn through(points: &[(f64, f32)]) -> Self {
        let points: Vec<(Tick, f32)> = points.iter().map(|&(at, position)| (secs(at), position)).collect();
        let inner = points.len().saturating_sub(1);
        let keys = points.iter().take(inner).skip(1).map(|&(at, position)| ValueKey::new(at, position)).collect();
        LineData { points, keys }
    }

    fn info(&self, key: &'static str) -> ValueLineInfo<'_> {
        ValueLineInfo::new(&self.points, &self.keys, key).name("Volume")
    }
}

/// A clip a story drags onto the tracks.
#[derive(Clone, Debug)]
struct MediaItem(&'static str);

/// How long a dropped item's clip is.
const MEDIA_SECONDS: f64 = 4.0;

/// The sample sequence: the model the panel reads and the edits are applied to, and the model the pattern's
/// registration probe names.
pub(super) struct Sequence {
    tracks: Vec<TrackData>,
    clips: Vec<ClipData>,
    markers: Vec<Marker>,
    selection: Selection<ClipId>,
    view: TimeView,
    playhead: Tick,
    header_width: Option<ColumnWidth>,
    divider: Option<f32>,
    transitions: Vec<(TrackId, TransitionInfo)>,
    edit_picks: Vec<EditPointInfo>,
    gap: Option<(TrackId, TimeRange)>,
    clip_level: Option<(ClipId, LineData)>,
    track_level: Option<(TrackId, LineData)>,
}

impl TimelineModel for Sequence {
    fn duration(&self) -> Tick {
        secs(SEQUENCE_SECONDS)
    }

    fn format(&self) -> TimeFormat {
        TimeFormat::timecode(RATE).drop_frame(true)
    }

    fn playhead(&self) -> Tick {
        self.playhead
    }

    fn view(&mut self) -> &mut TimeView {
        &mut self.view
    }

    fn tracks(&self) -> Vec<TrackInfo<'_>> {
        self.tracks
            .iter()
            .map(|t| {
                let audio = t.kind == TrackKind::Audio;
                TrackInfo {
                    id: t.id,
                    kind: t.kind,
                    name: t.name,
                    height: None,
                    depth: 0,
                    label: None,
                    locked: Some(t.locked),
                    targeted: Some(true),
                    sync_lock: None,
                    enabled: Some(true),
                    muted: audio.then_some(t.muted),
                    solo: audio.then_some(false),
                    source_patch: None,
                    actions: &[],
                    detail: None,
                }
            })
            .collect()
    }

    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
        self.clips
            .iter()
            .filter(|c| c.track == track && c.range.overlaps(&visible))
            .map(|c| ClipInfo {
                id: c.id,
                track: c.track,
                range: c.range,
                name: c.name,
                label: Some(MarkerColor(c.label)),
                enabled: c.enabled,
                source: Some(span((c.range.start.seconds() - 3.0).max(0.0), c.range.end().seconds() + 3.0)),
                ..Default::default()
            })
            .collect()
    }

    fn selection(&self) -> &[ClipId] {
        &self.selection.items
    }

    fn markers(&self) -> &[Marker] {
        &self.markers
    }

    fn edit_points(&self) -> Vec<Tick> {
        let mut points: Vec<Tick> = self.clips.iter().flat_map(|c| [c.range.start, c.range.end()]).collect();
        points.sort();
        points.dedup();
        points
    }

    fn in_out(&self) -> (Option<Tick>, Option<Tick>) {
        (Some(secs(2.0)), Some(secs(22.0)))
    }

    fn edit_point_selection(&self) -> Vec<EditPointInfo> {
        self.edit_picks.clone()
    }

    fn selected_gap(&self) -> Option<(TrackId, TimeRange)> {
        self.gap
    }

    fn clip_line(&self, clip: ClipId) -> Option<ValueLineInfo<'_>> {
        let (_, line) = self.clip_level.as_ref().filter(|(id, _)| *id == clip)?;
        Some(line.info("clip.volume"))
    }

    fn track_line(&self, track: TrackId) -> Option<ValueLineInfo<'_>> {
        let (_, line) = self.track_level.as_ref().filter(|(id, _)| *id == track)?;
        Some(line.info("track.volume"))
    }

    fn transitions(&self, track: TrackId, visible: TimeRange) -> Vec<TransitionInfo> {
        self.transitions.iter().filter(|(on, t)| *on == track && t.span.overlaps(&visible)).map(|(_, t)| t.clone()).collect()
    }
}

fn sample_sequence(points_per_second: f64) -> Sequence {
    let track = |id, kind, name| TrackData { id, kind, name, locked: false, muted: false };
    let clip = |id: u64, track, name, from, to, label: u8, enabled| ClipData { id: ClipId(id), track, range: span(from, to), name, label, enabled };
    Sequence {
        tracks: vec![
            track(V2, TrackKind::Video, "V2"),
            track(V1, TrackKind::Video, "V1"),
            track(A1, TrackKind::Audio, "A1"),
            track(A2, TrackKind::Audio, "A2"),
        ],
        clips: vec![
            clip(1, V1, "Interview A-cam", 0.0, 12.0, 1, true),
            clip(2, V1, "City b-roll", 12.0, 26.0, 5, true),
            clip(3, V2, "Title card", 2.0, 9.0, 7, true),
            clip(4, V2, "Logo sting", 14.0, 20.0, 3, false),
            clip(5, A1, "Voice-over", 0.0, 22.0, 2, true),
            clip(6, A2, "Music bed", 1.0, 29.0, 10, true),
        ],
        markers: vec![Marker {
            id: MarkerId(1),
            start: secs(12.0),
            duration: Tick::ZERO,
            name: "Check this cut".into(),
            comment: String::new(),
            color: MarkerColor(0),
            custom: None,
        }],
        selection: Selection::single(ClipId(2)),
        view: TimeView::new(Tick::ZERO, points_per_second),
        playhead: secs(5.0),
        header_width: None,
        divider: None,
        transitions: Vec::new(),
        edit_picks: Vec::new(),
        gap: None,
        clip_level: None,
        track_level: None,
    }
}

/// The sample with a dissolve across V1's cut and a selected dip at the end of V2's title.
fn with_transitions(points_per_second: f64) -> Sequence {
    let mut sequence = sample_sequence(points_per_second);
    sequence.transitions = vec![
        (V1, TransitionInfo::new(1, span(11.0, 13.0), secs(12.0)).name("Cross Dissolve")),
        (
            V2,
            TransitionInfo::new(2, span(8.0, 9.0), secs(9.0))
                .name("Dip to Black")
                .ends(TransitionEnds::NoIncoming)
                // design: allow[raw-colour/const](the colour a dip goes through is data, as a clip's label is)
                .dip(Some(DataColor::new(Color32::BLACK)))
                .selected(true),
        ),
    ];
    sequence
}

/// The sample with V1's cut picked as a roll and the gap between V2's clips picked.
fn with_edit_points(points_per_second: f64) -> Sequence {
    let mut sequence = sample_sequence(points_per_second);
    sequence.edit_picks =
        vec![EditPointInfo::new(ClipId(1), ClipEdge::Out, TrimKind::Roll), EditPointInfo::new(ClipId(2), ClipEdge::In, TrimKind::Roll)];
    sequence.gap = Some((V2, span(9.0, 14.0)));
    sequence
}

/// The sample with a volume line on A1's clip and one on the A2 track.
fn with_lines(points_per_second: f64) -> Sequence {
    let mut sequence = sample_sequence(points_per_second);
    sequence.clip_level = Some((ClipId(5), LineData::through(&[(0.0, 0.6), (10.0, 0.6), (12.0, 0.3), (22.0, 0.3)])));
    sequence.track_level = Some((A2, LineData::through(&[(1.0, 0.5), (15.0, 0.7), (29.0, 0.5)])));
    sequence
}

/// The sample with V2 locked.
fn with_locked_track(points_per_second: f64) -> Sequence {
    let mut sequence = sample_sequence(points_per_second);
    for track in sequence.tracks.iter_mut().filter(|track| track.id == V2) {
        track.locked = true;
    }
    sequence
}

impl Sequence {
    /// Applies an edit as an app would: the settled value of a gesture, a switch, a width, a share.
    fn apply(&mut self, edit: &TimelineEdit) {
        match edit {
            TimelineEdit::Playhead(event) => {
                if let Some(&t) = event.value() {
                    self.playhead = t.clamp(Tick::ZERO, secs(SEQUENCE_SECONDS));
                }
            }
            TimelineEdit::Select { change, .. } => self.selection.apply(change.clone()),
            TimelineEdit::HeaderWidth(event) => self.header_width = event.value().copied(),
            TimelineEdit::Divider(event) => self.divider = event.value().copied(),
            TimelineEdit::Clip(event) => {
                if let Some(ClipEdit::Move { clips, delta, .. }) = event.value() {
                    for id in clips {
                        if let Some(clip) = self.clips.iter_mut().find(|c| c.id == *id) {
                            clip.range.start = (clip.range.start + *delta).max(Tick::ZERO);
                        }
                    }
                }
            }
            TimelineEdit::Transition(event) => {
                if let Some(TransitionEdit::Span { id, span, .. }) = event.value()
                    && let Some((_, transition)) = self.transitions.iter_mut().find(|(_, t)| t.id == *id)
                {
                    transition.span = *span;
                }
            }
            TimelineEdit::EditPoint { point, add, .. } => {
                if !*add {
                    self.edit_picks.clear();
                }
                self.edit_picks.push(point.clone());
            }
            TimelineEdit::Drop(drop) => {
                // The story's own items become clips where they land; the OS's files are only shown as a placeholder.
                if let (Some(item), Some(track)) = (drop.payload.downcast_ref::<MediaItem>(), drop.track) {
                    let id = ClipId(self.clips.iter().map(|c| c.id.0).max().unwrap_or(0) + 1);
                    let range = TimeRange::from_bounds(drop.at, drop.at + secs(MEDIA_SECONDS));
                    self.clips.push(ClipData { id, track, range, name: item.0, label: 4, enabled: true });
                }
            }
            _ => {}
        }
    }
}

/// The sequence as story data, compared by identity.
#[derive(Clone)]
struct Shared(Arc<Mutex<Sequence>>);

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The stage the panel fills, as its dock pane would, and the story's sequence, made by `make` for the stage's width.
fn staged(ui: &mut Ui, data: &mut StoryData, make: fn(f64) -> Sequence) -> (Rect, Shared) {
    let room = craft_ui::testing::stage(ui);
    let width = f64::from(room.width());
    let shared = data.value("sequence", Shared(Arc::new(Mutex::new(make(width / SHOWN_SECONDS))))).clone();
    (room, shared)
}

fn lock(shared: &Shared) -> MutexGuard<'_, Sequence> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The panel over `sequence`, with the header width and the divider share the sequence keeps.
fn panel(sequence: &mut Sequence) -> Timeline<'_, Sequence> {
    let (header_width, divider) = (sequence.header_width, sequence.divider);
    let mut timeline = Timeline::new("Timeline", sequence);
    if let Some(width) = header_width {
        timeline = timeline.header_width(width);
    }
    if let Some(share) = divider {
        timeline = timeline.divider(share);
    }
    timeline
}

/// Applies the pass's edits as the app would.
fn apply_all(sequence: &mut Sequence, edits: &[TimelineEdit]) {
    for edit in edits {
        sequence.apply(edit);
    }
}

/// The panel over `make`'s sequence, as it comes.
fn plain_story(ui: &mut Ui, data: &mut StoryData, make: fn(f64) -> Sequence) -> StoryOutput {
    let (room, shared) = staged(ui, data, make);
    let mut sequence = lock(&shared);
    let out = panel(&mut sequence).show_at(ui, room);
    apply_all(&mut sequence, &out.edits);
    out.into()
}

#[story(Timeline<'static, Sequence>, covers = [Default, Many], drive = Drive::Never)]
fn timeline_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    plain_story(ui, data, sample_sequence)
}

/// A dissolve across V1's cut and a selected dip on V2; a drag of a span moves it.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Transitions")]
fn timeline_transitions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    plain_story(ui, data, with_transitions)
}

/// V1's cut picked on both sides as a roll, and the gap on V2 picked.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Edit points and gap")]
fn timeline_edit_points(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    plain_story(ui, data, with_edit_points)
}

/// A volume line on A1's clip and a track line on A2, which hides A2's clip lines.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Value lines (clip and track)")]
fn timeline_value_lines(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    plain_story(ui, data, with_lines)
}

/// The tools a press in the lanes changes with: each tool's name and icon. The catalog has no track-select or remix
/// glyph yet, so those three show the nearest catalog icons.
const TOOLS: [(TimelineTool, &str, &str); 6] = [
    (TimelineTool::TrackSelectForward, "Track Select Forward", "chevrons_right"),
    (TimelineTool::TrackSelectBackward, "Track Select Backward", "chevrons_left"),
    (TimelineTool::Remix, "Remix", "gauge"),
    (TimelineTool::Pen, "Pen", "pen_tool"),
    (TimelineTool::Hand, "Hand", "hand"),
    (TimelineTool::Zoom, "Zoom", "zoom_in"),
];

/// One icon toggle per tool in [`TOOLS`]; turning one on picks it.
fn tool_choice(ui: &mut Ui, chosen: &Cell<TimelineTool>) {
    for (tool, name, icon) in TOOLS {
        let shown = ToggleButton::new(name, Bind::given(chosen.get() == tool)).icon(IconSpec::svg(IconId::new(icon))).icon_only().show(ui);
        if shown.value() == Some(&true) {
            chosen.set(tool);
        }
    }
}

/// The tools beyond Selection over the sample with value lines: a row of tool toggles over the panel picks the tool,
/// as an app's tools panel does; the panel's own toolbar keeps only its own members.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Tools (Track Select, Remix, Pen, Hand, Zoom)")]
fn timeline_tools(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let chosen = Cell::new(*data.value("tool", TimelineTool::TrackSelectForward));
    Row::new().show(ui, |ui, _| tool_choice(ui, &chosen));
    let (room, shared) = staged(ui, data, with_lines);
    let mut sequence = lock(&shared);
    let out = panel(&mut sequence).tool(chosen.get()).show_at(ui, room);
    apply_all(&mut sequence, &out.edits);
    *data.value("tool", TimelineTool::TrackSelectForward) = chosen.get();
    out.into()
}

/// V2 locked: its clips are striped and take no drag.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Locked track")]
fn timeline_locked_track(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    plain_story(ui, data, with_locked_track)
}

/// The panes take the story's media items and the OS's files: an item over a track shows the clip it would make, files
/// show a placeholder, and a released item becomes a clip.
#[story(Timeline<'static, Sequence>, covers = [], drive = Drive::Never, title = "Drops over the tracks")]
fn timeline_drops(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (room, shared) = staged(ui, data, sample_sequence);
    let mut sequence = lock(&shared);
    let out = panel(&mut sequence)
        .drops(|hover: &DropHover<'_, MediaItem>| {
            let track = hover.track?;
            Some(DropPreview::outline(track, TimeRange::from_bounds(hover.at, hover.at + secs(MEDIA_SECONDS))))
        })
        .drops(|hover: &DropHover<'_, OsFiles>| Some(DropPreview::placeholder(hover.track, hover.at, "Import files")))
        .show_at(ui, room);
    apply_all(&mut sequence, &out.edits);
    out.into()
}

/// The strip over the headers and the time area: the head block in the first column, the ruler row in the second.
#[story(TopStrip, covers = [Default], drive = Drive::Never)]
fn top_strip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    // The head column is as wide as its text, as the panel's is as wide as the headers.
    let head = Text::new("Head").measure_in(ui, Proposal::Ideal).x;
    let out = TopStrip::new(head).show(ui, |ui, _| {
        Text::new("Head").show(ui);
        Text::new("Ruler").show(ui);
    });
    out.output.into()
}

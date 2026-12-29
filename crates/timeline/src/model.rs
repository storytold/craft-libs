//! [`TimelineModel`]: what the [`Timeline`](crate::ui::Timeline) panel reads from the app's
//! sequence. The app implements it on its document view; the panel never owns document state and
//! reports every change as an edit.

use std::ops::RangeInclusive;

use crate::clips::{ClipEdge, ClipEdit, TrimKind};
use crate::markers::{Marker, MarkerColor, Srgb8};
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
/// Identifies a track within a sequence.
pub struct TrackId(pub u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
/// Identifies a clip within a sequence.
pub struct ClipId(pub u64);

/// What a track holds; the panel groups video tracks above the divider (stacked upward from it,
/// as Premiere does), audio below, and caption tracks in their own area above the video tracks
/// (FilmCraft `timeline.rs:293-295`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TrackKind {
    #[default]
    /// A picture track.
    Video,
    /// A sound track.
    Audio,
    /// Captions, in their own area above the video tracks.
    Caption,
    /// An app row with its own content: an After Effects layer, a property row, an automation
    /// lane. Shown in the order the model gives.
    Other,
}

/// One track row as the panel shows it. The `Option<bool>` switches show in the header only
/// when `Some` (an EffectCraft layer has no sync lock).
#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo<'a> {
    /// The track's identity.
    pub id: TrackId,
    /// What the track holds.
    pub kind: TrackKind,
    /// "V1", "A2", a layer name.
    pub name: &'a str,
    /// Points, clamped to `style.track_height_min`…`style.track_height_max`; the user resizes it
    /// at the row's edge. `None` is the style's default for the kind.
    pub height: Option<f32>,
    /// Nesting under the track before it (SoundCraft folders): the header's name is indented by it.
    pub depth: u8,
    /// The track's colour label, if it has one.
    pub label: Option<MarkerColor>,
    /// Whether the track is locked against edits.
    pub locked: Option<bool>,
    /// Whether the track is targeted by paste and insert.
    pub targeted: Option<bool>,
    /// Whether the track moves with ripple edits on other tracks.
    pub sync_lock: Option<bool>,
    /// Track output (the eye on video, the speaker on audio).
    pub enabled: Option<bool>,
    /// Whether the track is muted (audio).
    pub muted: Option<bool>,
    /// Whether the track is soloed (audio).
    pub solo: Option<bool>,
    /// The source track this track receives.
    pub source_patch: Option<SourcePatch<'a>>,
    /// Host buttons in the header after the switches.
    pub actions: &'a [TrackAction<'a>],
    /// A second line under the name, when the row holds two lines.
    pub detail: Option<&'a str>,
    /// The track's own colour, drawn in place of its label's; none by default.
    pub custom: Option<Srgb8>,
}

/// The three panes the tracks stand in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackPane {
    /// The caption tracks.
    Caption,
    /// The video tracks.
    Video,
    /// The audio tracks.
    Audio,
}

/// The master volume the Mix row shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MasterVolume {
    /// The volume in dB.
    pub db: f32,
    /// The range the field takes.
    pub range: RangeInclusive<f32>,
    /// The step of a key or a scrub.
    pub step: f32,
}

impl MasterVolume {
    /// A master volume of `db` over `range`, stepping by `step`. A `const fn` so an app can keep
    /// its fixed range in a `const` item.
    pub const fn new(db: f32, range: RangeInclusive<f32>, step: f32) -> Self {
        MasterVolume { db, range, step }
    }
}

/// The source track a track receives, and whether it is patched on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourcePatch<'a> {
    /// The source track's name.
    pub source: &'a str,
    /// Whether the patch is on.
    pub on: bool,
}

impl<'a> SourcePatch<'a> {
    /// A patch from the source track `source`, on or off.
    pub const fn new(source: &'a str, on: bool) -> Self {
        SourcePatch { source, on }
    }
}

/// The id of a host header button or of an entry of its menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ActionId(pub &'static str);

impl ActionId {
    /// The id `id`.
    pub const fn new(id: &'static str) -> Self {
        ActionId(id)
    }
}

/// A host button in a track's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackAction<'a> {
    /// The button's id.
    pub id: ActionId,
    /// The catalogue name of the button's icon.
    pub icon: &'static str,
    /// The button's accessible name.
    pub label: &'a str,
    /// Whether the button is a toggle, and on.
    pub on: Option<bool>,
    /// The entries a secondary click opens: id and label. Empty: a secondary click reports the button's own id.
    pub menu: &'a [(ActionId, &'a str)],
    /// What the button does, where that sets how it lights.
    pub kind: ActionKind,
}

/// What a host button in a track's header does, where that sets how it lights while on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionKind {
    /// A plain button: on, it takes the header's on look.
    #[default]
    Plain,
    /// Arms the track for recording: on, it lights as a record switch does where the app asks for status tones.
    Record,
}

impl<'a> TrackAction<'a> {
    /// A plain button `id` with the icon `icon`, named `label`.
    pub const fn new(id: ActionId, icon: &'static str, label: &'a str) -> Self {
        TrackAction { id, icon, label, on: None, menu: &[], kind: ActionKind::Plain }
    }

    /// The button as a toggle, `on` or off.
    pub const fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }

    /// The entries a secondary click opens.
    pub const fn menu(mut self, menu: &'a [(ActionId, &'a str)]) -> Self {
        self.menu = menu;
        self
    }

    /// What the button does.
    pub const fn kind(mut self, kind: ActionKind) -> Self {
        self.kind = kind;
        self
    }
}

/// A selected edit point, drawn as brackets.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct EditPointInfo {
    /// The clip whose edge is selected.
    pub clip: ClipId,
    /// Which edge.
    pub edge: ClipEdge,
    /// The trim the edge takes.
    pub kind: TrimKind,
}

impl EditPointInfo {
    /// The edit point at `edge` of `clip`, trimmed as `kind`.
    pub const fn new(clip: ClipId, edge: ClipEdge, kind: TrimKind) -> Self {
        EditPointInfo { clip, edge, kind }
    }
}

/// A position line over a clip or a track: points of a 0 to 1 position over time, and its keys.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ValueLineInfo<'a> {
    /// The line's points: time and position.
    pub points: &'a [(Tick, f32)],
    /// The line's keys.
    pub keys: &'a [ValueKey],
    /// The line's accessible name.
    pub name: Option<&'a str>,
    /// The line's automation key.
    pub key: &'a str,
    /// The curve the host works out from the points and their bends, drawn (and pressed) in place of the straight
    /// segments between the points; none by default, which draws the segments.
    pub trace: Option<&'a [(Tick, f32)]>,
    /// The part of `trace` the signal has reached; with it set, `trace` is drawn in the muted line ink and this over it
    /// in the line ink. None by default.
    pub heard: Option<&'a [(Tick, f32)]>,
    /// The selected keys, each by its place in time order among `keys`, as the line's selection events name them;
    /// they take the selection look. None by default.
    pub selected: &'a [usize],
    /// The bends of the segments between points, each with its handle; none by default.
    pub bends: &'a [ValueBend],
    /// The ink of the line when it is a track's (it spans its lane); a clip's line keeps the clip line ink.
    pub ink: LineInk,
    /// The keys of the line's property that lie before the clip's start: the line does not list them, and the clip
    /// marks its top left corner with their number. Zero by default, and of no effect on a track's line.
    pub hidden_before: u32,
    /// As [`hidden_before`](Self::hidden_before), past the clip's end: the top right corner.
    pub hidden_after: u32,
}

/// The ink of a track's [`ValueLineInfo`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LineInk {
    /// A data mark apart from the clips' lines (`data.yellow`), as an automation lane draws its line.
    #[default]
    Data,
    /// The accent, as a music editor draws its tempo line.
    Accent,
    /// The text colour, line and keys, as an automation editor draws the one curve it edits: no clip or lane beside
    /// it to stand apart from.
    Text,
}

impl<'a> ValueLineInfo<'a> {
    /// A line through `points` with `keys`, automation key `key`.
    pub const fn new(points: &'a [(Tick, f32)], keys: &'a [ValueKey], key: &'a str) -> Self {
        ValueLineInfo {
            points,
            keys,
            name: None,
            key,
            trace: None,
            heard: None,
            selected: &[],
            bends: &[],
            ink: LineInk::Data,
            hidden_before: 0,
            hidden_after: 0,
        }
    }

    /// How many keys the clip's trim hides before its start and past its end (see
    /// [`hidden_before`](Self::hidden_before)): counted by the host, by the rule it picks [`keys`](Self::keys) with.
    pub const fn hidden_keys(mut self, before: u32, after: u32) -> Self {
        self.hidden_before = before;
        self.hidden_after = after;
        self
    }

    /// The ink of a track's line.
    pub const fn ink(mut self, ink: LineInk) -> Self {
        self.ink = ink;
        self
    }

    /// The curve drawn in place of the straight segments.
    pub const fn trace(mut self, trace: &'a [(Tick, f32)]) -> Self {
        self.trace = Some(trace);
        self
    }

    /// The part of the trace the signal has reached, drawn in the line ink over the muted trace.
    pub const fn heard(mut self, heard: &'a [(Tick, f32)]) -> Self {
        self.heard = Some(heard);
        self
    }

    /// The selected keys, by their places in time order.
    pub const fn selected(mut self, selected: &'a [usize]) -> Self {
        self.selected = selected;
        self
    }

    /// The bends of the segments, each with its handle.
    pub const fn bends(mut self, bends: &'a [ValueBend]) -> Self {
        self.bends = bends;
        self
    }

    /// The line's accessible name.
    pub const fn name(mut self, name: &'a str) -> Self {
        self.name = Some(name);
        self
    }
}

/// The bend of one segment of a [`ValueLineInfo`]: the handle the curve between two points passes through. The host
/// keeps the curve's shape and places the handle on it; the line moves the handle up and down.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ValueBend {
    /// The segment, counted from the first point: segment `n` runs from point `n` to point `n + 1`.
    pub segment: usize,
    /// The time of the bend handle.
    pub at: Tick,
    /// The handle's position, 0 to 1.
    pub position: f32,
}

impl ValueBend {
    /// A bend of `segment` with its handle at `at` and `position`.
    pub const fn new(segment: usize, at: Tick, position: f32) -> Self {
        ValueBend { segment, at, position }
    }
}

/// The gain and fade handles of a clip: the clip lane shows a gain line and a fade-length handle at each end.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ClipHandles {
    /// The gain as a 0 to 1 position over the clip's height.
    pub gain: f32,
    /// Supply the host value to edit relative to the press when the drawn position
    /// cannot represent the full gain range. The default edits the normalized position.
    pub gain_origin: Option<f32>,
    /// The length of the fade at the start.
    pub fade_in: Tick,
    /// The length of the fade at the end.
    pub fade_out: Tick,
}

impl ClipHandles {
    /// Handles at `gain` with fades of `fade_in` and `fade_out`.
    pub const fn new(gain: f32, fade_in: Tick, fade_out: Tick) -> Self {
        ClipHandles { gain, gain_origin: None, fade_in, fade_out }
    }
}

/// A key on a [`ValueLineInfo`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ValueKey {
    /// The key's time.
    pub at: Tick,
    /// The key's position, 0 to 1.
    pub position: f32,
}

impl ValueKey {
    /// A key at `at` with `position`.
    pub const fn new(at: Tick, position: f32) -> Self {
        ValueKey { at, position }
    }
}

/// One clip on a track, within the visible time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipInfo<'a> {
    /// The clip's identity.
    pub id: ClipId,
    /// The track that holds the clip.
    pub track: TrackId,
    /// The clip's place on the timeline.
    pub range: TimeRange,
    /// The clip's display name.
    pub name: &'a str,
    /// The clip's colour label, if it has one.
    pub label: Option<MarkerColor>,
    /// Disabled clips are drawn dimmed (Premiere's Enable off).
    pub enabled: bool,
    /// The whole media under the clip, on the timeline: a slip shows it as a ghost, and a trim
    /// stops at it.
    pub source: Option<TimeRange>,
    /// The ghost of the copy a copying drag will make of this clip: drawn outlined where the copy lands, over the
    /// clips there, keyed `<timeline key>.clip.<id>.copy`, and taking no input; the clip itself stays at home.
    pub copy: bool,
    /// The clip's gain and fade handles, when it shows them.
    pub handles: Option<ClipHandles>,
    /// The clip's own colour, drawn in place of its label's; none by default.
    pub custom: Option<Srgb8>,
}

/// The sequence the timeline panel shows.
///
/// ```ignore
/// impl TimelineModel for SequenceView<'_> {
///     fn duration(&self) -> Tick { self.seq.duration() }
///     fn format(&self) -> TimeFormat { TimeFormat::timecode(self.seq.rate).drop_frame(self.seq.drop_frame) }
///     fn playhead(&self) -> Tick { self.session.playhead() }
///     fn view(&mut self) -> &mut TimeView { &mut self.ui.views.entry(self.id).or_default().time }
///     fn tracks(&self) -> Vec<TrackInfo<'_>> { /* V3, V2, V1, A1, A2 */ }
///     fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> { /* items overlapping `visible` */ }
/// }
/// ```
pub trait TimelineModel {
    /// The end of the content.
    fn duration(&self) -> Tick;

    /// How times are shown and typed (rate, drop-frame, display).
    fn format(&self) -> TimeFormat;

    /// The playhead position.
    fn playhead(&self) -> Tick;

    /// Which playhead [`playhead`](Self::playhead) is: a host that shows several sequences, each with its own playhead,
    /// returns the shown sequence's key. A change of key is a different playhead, not a jump of one, so it does not
    /// scroll the view to reveal it. Hosts with one playhead keep the default.
    fn playhead_scope(&self) -> u64 {
        0
    }

    /// The view (zoom and scroll) the panel shows and changes directly: view changes are not
    /// document edits and never undo steps.
    fn view(&mut self) -> &mut TimeView;

    /// Top to bottom.
    fn tracks(&self) -> Vec<TrackInfo<'_>>;

    /// The clips of `track` that overlap `visible`, in paint order: a later clip covers an earlier one where they meet,
    /// so a host lists the clips a running gesture carries last.
    fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>>;

    /// The selected clips; the panel draws them selected and reports changes as
    /// `TimelineEdit::Select` (in `craft_timeline::ui`).
    fn selection(&self) -> &[ClipId];

    /// Sequence markers, in the ruler.
    fn markers(&self) -> &[Marker] {
        &[]
    }

    /// The edit points (cuts on targeted tracks) Up and Down move the playhead to, in time
    /// order; Premiere's Go to Previous / Next Edit Point.
    fn edit_points(&self) -> Vec<Tick> {
        Vec::new()
    }

    /// Mark In and Mark Out. Each names a frame, and both frames are in the marked span, so the span ends one frame
    /// after the Out mark, at the [`format`](Self::format)'s frame rate: return the Out mark itself, not the span's
    /// end. The ruler shades the span, the lanes wash it while both marks are set, and snapping lands on In and on the
    /// span's end.
    fn in_out(&self) -> (Option<Tick>, Option<Tick>) {
        (None, None)
    }

    /// The work area (After Effects; Premiere's work area bar when shown).
    fn work_area(&self) -> Option<TimeRange> {
        None
    }

    /// The vertical scroll of `pane`, in points: with `Some`, the panel binds the pane's scroll to
    /// it instead of keeping it in its own memory. The video pane's scroll is its distance from its
    /// end (0 shows V1 against the divider); the other panes' is their offset from the start.
    fn pane_scroll(&mut self, pane: TrackPane) -> Option<&mut f32> {
        let _ = pane;
        None
    }

    /// The master volume: with `Some`, the panel draws the Mix row at the bottom of the rows,
    /// naming it and showing the value in `range` (FilmCraft `timeline.rs:387-396`).
    fn master_volume(&self) -> Option<MasterVolume> {
        None
    }

    /// The selected edit points, drawn as brackets.
    fn edit_point_selection(&self) -> Vec<EditPointInfo> {
        Vec::new()
    }

    /// The selected gap, drawn filled.
    fn selected_gap(&self) -> Option<(TrackId, TimeRange)> {
        None
    }

    /// The position line of `clip`.
    fn clip_line(&self, clip: ClipId) -> Option<ValueLineInfo<'_>> {
        let _ = clip;
        None
    }

    /// The keys of `clip` that its trim hides before its start and past its end, for a clip that shows no value
    /// line (a picture clip, or any clip of a track that shows its own line): the clip marks its top corners with
    /// their numbers. A clip that shows a line takes the line's [`ValueLineInfo::hidden_keys`] instead. The panel
    /// asks once a pass for each listed clip that shows no line, so answer from data at hand. None by default.
    fn clip_hidden_keys(&self, clip: ClipId) -> (u32, u32) {
        let _ = clip;
        (0, 0)
    }

    /// The position line of `track`; a `Some` hides that track's clip lines.
    fn track_line(&self, track: TrackId) -> Option<ValueLineInfo<'_>> {
        let _ = track;
        None
    }

    /// The transitions over the cuts of `track` in `visible`.
    #[cfg(feature = "ui")]
    fn transitions(&self, track: TrackId, visible: TimeRange) -> Vec<crate::ui::TransitionInfo> {
        let _ = (track, visible);
        Vec::new()
    }

    /// The clips of `track` in `visible` whose start is a through edit, a cut between continuous pieces of one clip: the
    /// lane marks each at that clip's start. Hosts that do not show through edits keep the default, none.
    fn through_edits(&self, track: TrackId, visible: TimeRange) -> Vec<ClipId> {
        let _ = (track, visible);
        Vec::new()
    }

    /// Whether the edit is allowed: with `false` the panel shows not-allowed and reports no `Update`.
    fn allows(&self, edit: &ClipEdit) -> bool {
        let _ = edit;
        true
    }
}

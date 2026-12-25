//! The timeline widgets, for egui. The look follows Premiere Pro (FilmCraft); After Effects' (EffectCraft) and Pro
//! Tools' (SoundCraft) differences are options.
//!
//! - [`view`] has [`TimelineView`], the container that owns the time axis and publishes it as [`TimeAxis`] to the
//!   ruler, the tracks, the marker strip and the graph editor.
//! - [`panel`] has the [`Timeline`] panel over a [`TimelineModel`](crate::TimelineModel): track headers, rows, clips,
//!   the ruler and the playhead; edits out as [`TimelineEdit`]s. [`stack`] has its [`TrackStack`].
//! - [`ruler`] has [`TimelineRuler`] (ticks, timecode labels, scrubbing, work area, cache bars).
//! - [`clips`] has the clips of one track with trims and moves.
//! - [`drops`] has [`TimelineDrop`], where a drag of media or clips lands on the tracks, and its [`DropPreview`].
//! - [`value_line`] has [`ValueLine`], the position line drawn over a clip or a track.
//! - [`transition`] has [`TransitionLane`], the transitions over the cuts of one track.
//! - [`keyframes`] has [`KeyframeLane`], [`KeyframeNavigator`] and [`AnimationToggle`].
//! - [`property_rows`] has [`PropertyRows`], the effect property rows beside their keyframe lanes.
//! - [`graph`] has the [`GraphEditor`] (value and speed graphs).
//! - [`waveform`] has [`WaveformStrip`], an audio waveform over time.
//! - [`slip`] has [`SlipMonitor`], the frames either side of a slip.
//! - [`angles`] has [`AngleGrid`], the camera angles of a multi-camera clip.
//! - [`trim`] has [`TrimMonitor`], the two sides of a trimmed cut.
//! - [`transport`] has [`TransportBar`] (a monitor's buttons) and [`MediaControls`] (a compact play / seek bar).
//! - [`timecode`] has [`TimecodeField`] and the [`TimecodePanel`].
//! - [`preview`] has [`FramePreview`], a frame fitted in a panel with a status line.
//! - [`markers`] has [`MarkerStrip`] and the [`MarkerDialog`].
//! - [`overview`] has [`TimelineOverview`], the whole timeline in miniature.
//! - [`render_queue`] has [`RenderQueueList`].
//! - [`script`] has [`LinedScript`], rows of script text beside the setups and the takes shot for them.
//!
//! The label colours are an app value, [`LabelPalette`]; a component reads them with [`label_palette`].
//! An app may give markers colours of their own, [`MarkerPalette`]; a component reads them with [`marker_palette`].

pub mod angles;
pub mod cell_cursor;
pub mod clips;
pub mod drops;
pub mod graph;
pub mod keyframes;
pub mod markers;
pub mod overview;
pub mod panel;
pub mod preview;
pub mod property_rows;
pub mod render_queue;
pub mod ruler;
pub mod script;
pub mod slip;
pub mod stack;
pub mod timecode;
pub mod transition;
pub mod transport;
pub mod trim;
pub mod value_line;
pub mod view;
pub mod waveform;

pub use angles::{AngleCell, AngleGrid, AngleGridOutput, AngleSecondary, AngleWords};
pub use cell_cursor::CellMove;
pub use clips::{
    ClipContent, ClipFace, ClipFill, ClipHandleEdit, ClipLane, ClipLaneEvents, ClipLaneOutput, ClipLaneStyle, ClipLook, ClipMenu, ContextTarget,
    FadeSnap, LaneHover, LineOwner, LockedClips, ThumbnailMode, TimelineTool, eased_thumbnail_tiles, edge_trim, thumbnail_tiles,
};
pub use drops::{DropBand, DropHover, DropPreview, TimelineDrop, TimelineDropLayer, TimelineDropOutput};
pub use graph::{
    GraphAction, GraphCurve, GraphEditor, GraphEditorOutput, GraphInks, GraphKey, GraphKeyDrag, GraphKeyMove, GraphLayout, GraphMode, GraphRange,
    GraphScale, HandleMove, HandleSide, auto_range, nice_step,
};
pub use keyframes::{
    AnimationToggle, KeyGroup, KeyframeId, KeyframeInterpolation, KeyframeLane, KeyframeLaneOutput, KeyframeLook, KeyframeMark, KeyframeNavigator,
    KeyframeNavigatorOutput, KeyframeWords,
};
pub use markers::{
    MARKER_POINT, MarkerDialog, MarkerDialogAction, MarkerDialogResult, MarkerDraft, MarkerEdit, MarkerFields, MarkerGestures, MarkerNames,
    MarkerPlacement, MarkerRow, MarkerSpan, MarkerStrip, MarkerStripOutput, MarkerWords, RulerWithMarkers,
};
pub use overview::{OverviewClip, OverviewRun, OverviewRuns, TimelineOverview, TimelineOverviewOutput, overview_runs};
pub use panel::{Timeline, TimelineEdit, TimelineOutput, TimelineRow, TimelineToolbar, ToolbarLead, TopStrip, TopStripStyle, TrackSwitch};
pub use preview::{FrameFit, FramePreview, Letterbox, OutlineAround, frame_rect};
pub use property_rows::{
    Cell, GateGlyph, KeyEvents, NavigatorState, PropertyRowInfo, PropertyRows, PropertyRowsOutput, PropertyRowsWords, RowEvent, RowKey, RowKind,
};
pub use render_queue::{
    JobCancelGlyph, RenderItemId, RenderQueueEvent, RenderQueueItem, RenderQueueList, RenderQueueListOutput, RenderQueueLook, RenderQueueStyle,
    RenderQueueWords, RenderStatus, format_eta,
};
pub use ruler::{
    InOutDrag, RangeGrab, RenderBarState, RenderSpan, RulerHead, RulerLook, RulerSpan, SplitMarks, SweepSnap, TimeTick, TimelineRuler,
    TimelineRulerResponse, ruler_ladder, ruler_ticks,
};
pub use script::{
    LinedScript, LinedScriptOutput, LinedScriptStyle, ScriptEditor, ScriptEvent, ScriptField, ScriptGeometry, ScriptHit, ScriptMargins,
    ScriptMarkInfo, ScriptMenu, ScriptRowInfo, ScriptSelection, ScriptSetupInfo, ScriptTakeInfo, ScriptTarget, ScriptView, ScriptWords,
};
pub use slip::{SlipFrame, SlipMonitor, SlipWords};
pub use stack::{GroupAction, HeaderColumns, HeaderLayout, SOURCE_PATCH, SwitchFaces, TrackGroup, TrackNameRole, TrackRow, TrackStack};
pub use timecode::{
    TimecodeCodec, TimecodeField, TimecodeFieldOutput, TimecodeLook, TimecodePanel, TimecodePanelOutput, TimecodePanelSettings, TimecodeRow,
    TimecodeRowKind, TimecodeScale, TimecodeShown, TimecodeSource, TimecodeText, TimecodeWords,
};
pub use transition::{
    TransitionContent, TransitionEdit, TransitionEnds, TransitionFace, TransitionInfo, TransitionKind, TransitionLane, TransitionLaneOutput,
    TransitionPlace, TransitionSpanEvents, TransitionSpans,
};
pub use transport::{
    MediaControls, MediaControlsOutput, TransportBar, TransportBarOutput, TransportBarSettings, TransportButton, TransportLook, TransportWords,
};
pub use trim::{TrimButton, TrimMonitor, TrimMonitorOutput, TrimPicture, TrimSide, TrimWords};
pub use value_line::{ValueLine, ValueLineEdit, ValueLineEvents, ValueLineLook, ValueTool, line_part_owner};
pub use view::{
    AltWheel, DivisionLook, Overlay, PressView, TimeAxis, TimeBand, TimeBandLook, TimeKeys, TimeMark, TimeMarkLook, TimelineLook, TimelineView,
    TimelineWords, WheelScroll, alt_wheel, time_axis, time_divisions, time_keys,
};
pub use waveform::{
    RegionLook, WaveContent, WaveData, WaveGrip, WaveInk, WaveRegion, WaveStroke, WaveTool, WaveformStrip, WaveformStripOutput, WaveformWords,
};

use craft_ui::runtime::env::{EnvValue, EnvView};
use craft_ui::style::DataColor;

use crate::time::{FrameRate, Tick, TimeRange};

/// The span Mark In and Mark Out mark, as every widget that draws it reads them: In and Out each name a frame and both
/// frames are in the span, so it runs from In (else the start) to one frame of `rate` after Out (else `end`, the
/// content's end); `None` with neither mark set.
pub(crate) fn marked_range(in_out: (Option<Tick>, Option<Tick>), rate: FrameRate, end: Tick) -> Option<TimeRange> {
    if in_out.0.is_none() && in_out.1.is_none() {
        return None;
    }
    let from = in_out.0.unwrap_or(Tick::ZERO);
    let to = in_out.1.map_or(end, |out| out + rate.frame_duration());
    Some(TimeRange::from_bounds(from, to.max(from)))
}

/// The times Mark In and Mark Out give a snap: In, and the end of the span Out closes, one frame of `rate` after Out,
/// where the band and the wash end. That end is worked out without In, so an In after Out doesn't move it.
pub(crate) fn marked_edges(in_out: (Option<Tick>, Option<Tick>), rate: FrameRate, end: Tick) -> impl Iterator<Item = Tick> {
    let out_end = marked_range((None, in_out.1), rate, end).map(|span| span.end());
    in_out.0.into_iter().chain(out_end)
}

/// One step of a drag a component reports without a value of its own to edit: a gesture's begin, its proposals, its
/// end, or a value that arrives in one step.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DragEvent<T> {
    /// The gesture began; the value is its first proposal.
    Begin(T),
    /// A proposed value of the running gesture.
    Update(T),
    /// The gesture ended with this value.
    Commit(T),
    /// The gesture ended without a commit.
    Cancel,
    /// A value that arrived as one step.
    Set(T),
}

impl<T> DragEvent<T> {
    /// The value the event carries.
    pub fn value(&self) -> Option<&T> {
        match self {
            DragEvent::Begin(value) | DragEvent::Update(value) | DragEvent::Commit(value) | DragEvent::Set(value) => Some(value),
            DragEvent::Cancel => None,
        }
    }
}

/// The colours of the sixteen labels ([`MarkerColor`](crate::MarkerColor) indices), the app's Label preferences. The
/// root value is Premiere's (FilmCraft `crates/project/src/label.rs:64`); an app sets its own through its app values.
#[derive(Clone, Debug, PartialEq, EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct LabelPalette(pub [egui::Color32; 16]);

impl Default for LabelPalette {
    fn default() -> Self {
        let rgb = [
            [0x38, 0x0e, 0xa7],
            [0x1d, 0x4a, 0x64],
            [0x35, 0x54, 0x18],
            [0x6b, 0x1c, 0x82],
            [0x23, 0x53, 0x5a],
            [0x40, 0x4a, 0x11],
            [0x80, 0x18, 0x36],
            [0x80, 0x3f, 0x17],
            [0x59, 0x0d, 0xb0],
            [0x19, 0x2d, 0x94],
            [0x1f, 0x4d, 0x45],
            [0x79, 0x1c, 0x56],
            [0x6c, 0x5b, 0x47],
            [0x29, 0x5c, 0x2d],
            [0x58, 0x3d, 0x14],
            [0x6e, 0x66, 0x28],
        ];
        Self(rgb.map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)))
    }
}

impl LabelPalette {
    /// A palette of sixteen label colours, in label order.
    pub fn new(colors: [egui::Color32; 16]) -> Self {
        Self(colors)
    }

    /// The colour of `label`; out-of-range indices wrap.
    pub fn color(&self, label: crate::MarkerColor) -> DataColor {
        DataColor::new(self.0[usize::from(label.0) % self.0.len()])
    }
}

/// The label palette of the app values `env` carries.
pub fn label_palette(env: &EnvView<'_>) -> LabelPalette {
    env.get::<LabelPalette>()
}

/// The colours markers show in and the names the Marker dialog gives them, by [`MarkerColor`](crate::MarkerColor)
/// index, when an app gives markers colours of their own, apart from the clip labels. Without it, the root value,
/// markers show in the label colours under the label names, and the dialog offers all sixteen.
#[derive(Clone, Debug, Default, PartialEq, EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct MarkerPalette {
    own: Option<OwnMarkerColors>,
}

#[derive(Clone, Debug, PartialEq, craft_ui::contract::MemoProps)]
struct OwnMarkerColors {
    colors: [egui::Color32; 16],
    names: Vec<std::sync::Arc<str>>,
    offered: Vec<u8>,
}

impl MarkerPalette {
    /// Markers' own colours and names, in [`MarkerColor`](crate::MarkerColor) order, and the indices the Marker
    /// dialog offers, in its order.
    pub fn new(colors: [egui::Color32; 16], names: Vec<String>, offered: Vec<u8>) -> Self {
        let names = names.into_iter().map(std::sync::Arc::from).collect();
        Self { own: Some(OwnMarkerColors { colors, names, offered }) }
    }

    /// The sixteen colours markers show in: the app's own, or `labels`'.
    pub fn colors_or(&self, labels: &LabelPalette) -> [egui::Color32; 16] {
        self.own.as_ref().map_or(labels.0, |own| own.colors)
    }

    /// The app's own sixteen colours, the label palette's root value without them.
    pub fn colors(&self) -> [egui::Color32; 16] {
        self.colors_or(&LabelPalette::default())
    }

    /// The name of `color`: the app's, or the label name `words` give it.
    pub fn name<'a>(&'a self, words: &'a TimelineWords, color: crate::MarkerColor) -> &'a str {
        self.own.as_ref().and_then(|own| own.names.get(usize::from(color.0))).map_or_else(|| words.label_name(color), |name| name)
    }

    /// The colours the Marker dialog offers, in order: the app's, or all sixteen.
    pub fn offered(&self) -> Vec<crate::MarkerColor> {
        self.own
            .as_ref()
            .map_or_else(|| (0..16).map(crate::MarkerColor).collect(), |own| own.offered.iter().copied().map(crate::MarkerColor).collect())
    }
}

/// The marker palette of the app values `env` carries.
pub fn marker_palette(env: &EnvView<'_>) -> MarkerPalette {
    env.get::<MarkerPalette>()
}

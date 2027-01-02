//! `TimelineRuler`: the time ruler across the top of a timeline (N1.01), a leaf that reads the `TimeAxis` of the
//! `TimelineView` around it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Axis, CursorIcon, HitLevel, HitPriority, Metrics, NavMove, PartKey, PointerButton, PressPhase, RulerUnits, Sense, Ticks};
use craft_theme::TypeTokens;
use craft_ui::canvas::{Rulers, StepLadder, TickRule};
use craft_ui::contract::Remember as _;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Meta as _, Name, Numeric, Outcome, PaintUi,
    PartsCx, Pointer as _, Props, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{PaintShape, RulerFace, StrokeWidth, TextRun, Tick as TickMark, TickEdge, TickRank};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, Flags, FocusLook, Stateful, StyleColor, StyleCx, TextLook, TypeRole, UiTokens, grown};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};
use std::ops::Deref;

use super::markers::{MarkerPlacement, MarkerStrip};
use super::view::{DivisionLook, TimeAxis, TimelineLook, division_look, time_axis, time_divisions};
use super::{DragEvent, marked_edges, marked_range};
use crate::clips::{SnapTargets, snap_floor, snap_nearest_cell};
use crate::grid::{Division, TimeDivisions};
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::{TimeFormat, format_time};
use craft_keymap::Mods;

/// Frames one arrow key steps, without and with Shift.
pub(crate) const STEP_FRAMES: i64 = 1;
pub(crate) const SHIFT_STEP_FRAMES: i64 = 5;

/// The scrub strip: the whole ruler.
pub const SCRUB: PartKey = PartKey::new("scrub");
/// The work-area bar's middle, which moves the work area.
pub const WORK_BAR: PartKey = PartKey::new("workBar");
/// The work area's start end.
pub const WORK_START: PartKey = PartKey::new("workStart");
/// The work area's end end.
pub const WORK_END: PartKey = PartKey::new("workEnd");
/// A stretch of the render bar: `RENDER.at(i)` for the `i`-th span.
pub const RENDER: PartKey = PartKey::new("render");
/// A split-edit mark: `SPLIT.at(i)` counted video in, video out, audio in, audio out.
const SPLIT: PartKey = PartKey::new("split");
/// The In end of a [`RulerLook::Monitor`] ruler's In/Out band, declared only while In is set.
pub const IN_END: PartKey = PartKey::new("inEnd");
/// The Out end of a [`RulerLook::Monitor`] ruler's In/Out band, declared only while Out is set.
pub const OUT_END: PartKey = PartKey::new("outEnd");
/// The middle of a [`RulerLook::Monitor`] ruler's In/Out band, which moves both marks; declared only while both are
/// set.
pub const IN_OUT_BAND: PartKey = PartKey::new("inOutBand");
/// The playhead's head and line, over the In/Out parts wherever they are declared: a press on it scrubs.
const HEAD: PartKey = PartKey::new("head");

/// The type role of the tick labels.
const LABEL_ROLE: TypeRole = TypeRole::Caption;
/// The type role of the label of a tick that starts a phrase.
const PHRASE_ROLE: TypeRole = TypeRole::Label;

/// The arm of a split-edit bracket as a share of its height, pointing into the span.
const SPLIT_ARM_SHARE: f32 = 0.6;
/// Where a split-edit tag sits from its bracket, in arms.
const SPLIT_TAG_ARMS: f32 = 2.0;
/// Labelled ticks are at least this many label heights apart.
const LABEL_GAP_LINES: f32 = 7.0;
/// Under [`TimelineLook::Video`]: room for a timecode label and the gap that keeps it apart from the next, as video
/// editors space their rulers.
const VIDEO_LABEL_GAP_LINES: f32 = 8.0;
/// Under [`RulerLook::Music`]: room for a bar number and the gap after it, so every bar is numbered until bars stand
/// closer than that, as music editors number their bars.
const MUSIC_LABEL_GAP_LINES: f32 = 3.0;
/// Under [`TimelineLook::Video`]: a minor tick's length as a share of a major one's.
const VIDEO_MINOR_SHARE: f32 = 0.4;
/// Ticks are at least this many label heights apart.
const TICK_GAP_LINES: f32 = 0.75;

craft_ui::words! {
    /// The ruler's parts, English by default.
    pub struct TimelineRulerWords {
        work_area: "timelineRuler.workArea" = "Work Area";
        work_area_start: "timelineRuler.workAreaStart" = "Work Area Start";
        work_area_end: "timelineRuler.workAreaEnd" = "Work Area End";
        video_tag: "timelineRuler.videoTag" = "V";
        audio_tag: "timelineRuler.audioTag" = "A";
        split_video_in: "timelineRuler.splitVideoIn" = "Split V In";
        split_video_out: "timelineRuler.splitVideoOut" = "Split V Out";
        split_audio_in: "timelineRuler.splitAudioIn" = "Split A In";
        split_audio_out: "timelineRuler.splitAudioOut" = "Split A Out";
        in_point: "timelineRuler.inPoint" = "In Point";
        out_point: "timelineRuler.outPoint" = "Out Point";
        in_out_range: "timelineRuler.inOutRange" = "In to Out";
    }
}

/// One ruler tick.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimeTick {
    /// The tick's time.
    pub at: Tick,
    /// The label of a major tick ("00:00:10:00"); minor ticks have none.
    pub label: Option<String>,
    /// The tick's rank: a major tick is the longest and may carry a label.
    pub rank: TickRank,
}

/// The step ladder of a ruler whose labels are `line` points high, over `base` frames to the timecode second.
pub fn ruler_ladder(base: i64, line: f32) -> StepLadder {
    spaced_ladder(base, line, LABEL_GAP_LINES)
}

/// The divisions of a ruler with none set: the timecode ticks of `format`'s timecode base, labelled ticks the label
/// room apart. A major tick is level 0 and carries its timecode, a mid tick level 1 and a minor tick level 2, so the
/// ruler draws them as it draws any divisions.
struct TimecodeDivisions {
    format: TimeFormat,
}

impl TimeDivisions for TimecodeDivisions {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, label_room: f32) -> Vec<Division> {
        let axis = TimeAxis::new(TimeView::new(range.start, points_per_second), self.format, range.end());
        let width = (range.duration.seconds() * points_per_second) as f32;
        let ladder = StepLadder::new(self.format.rate.timecode_base(), label_room, min_gap);
        ruler_ticks(&axis, width, ladder)
            .into_iter()
            .map(|tick| {
                let line = Division::new(tick.at, level_of(tick.rank));
                match tick.label {
                    Some(label) => line.label(label),
                    None => line,
                }
            })
            .collect()
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        let rate = self.format.rate.sane();
        let frame = rate.frame_at(t);
        TimeRange::from_bounds(rate.tick_of(frame), rate.tick_of(frame.saturating_add(1)))
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        let rate = self.format.rate.sane();
        let base = rate.timecode_base().max(1);
        let first = rate.frame_at(t).div_euclid(base).saturating_mul(base);
        TimeRange::from_bounds(rate.tick_of(first), rate.tick_of(first.saturating_add(base)))
    }
}

/// The division level of a tick of `rank`: a major tick is the coarsest.
fn level_of(rank: TickRank) -> u8 {
    match rank {
        TickRank::Major => 0,
        TickRank::Mid => 1,
        _ => 2,
    }
}

/// The tick rank a division of `level` is drawn at: level 0 major, level 1 mid, finer levels minor.
fn rank_of(level: u8) -> TickRank {
    match level {
        0 => TickRank::Major,
        1 => TickRank::Mid,
        _ => TickRank::Minor,
    }
}

/// The least room between two ticks of a ruler whose labels are `line` points high.
fn tick_gap(line: f32) -> f32 {
    line * TICK_GAP_LINES
}

/// The step ladder of a ruler whose labels are `line` points high and at least `gap` label heights apart.
fn spaced_ladder(base: i64, line: f32, gap: f32) -> StepLadder {
    StepLadder::new(base, line * gap, tick_gap(line))
}

/// The ticks over a view `width` points wide: one every ladder stride from the first one at or before the left edge,
/// labelled every label stride in the axis's format. The strides come from the one tick rule with the time ladder.
pub fn ruler_ticks(axis: &TimeAxis, width: f32, ladder: StepLadder) -> Vec<TimeTick> {
    // The frame width reads the same sane rate `frame_at` and `tick_of` count in, so a damaged rate keeps one stride.
    let (rate, pps) = (axis.format.rate.sane(), axis.view.points_per_second);
    if !(pps > 0.0 && pps.is_finite() && width.is_finite() && width > 0.0) {
        return Vec::new();
    }
    let first = rate.frame_at(axis.view.start).max(0);
    let last = rate.frame_at(axis.view.time_at(width, 0.0)).saturating_add(1);
    let frames = RulerUnits::new(1.0, Ticks::decimal(false));
    Rulers::ticks(&frames, TickRule::Steps(ladder), pps / rate.as_f64(), first as f64..=last as f64)
        .into_iter()
        .filter(|tick| tick.value >= 0.0)
        .map(|tick| {
            let at = rate.tick_of(tick.value as i64);
            TimeTick { at, label: matches!(tick.rank, TickRank::Major).then(|| format_time(at, &axis.format)), rank: tick.rank }
        })
        .collect()
}

/// What a stretch of the render bar says about its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenderBarState {
    /// A rendered preview (Premiere's green; After Effects' RAM cache).
    Rendered,
    /// Unrendered, but it should play in real time (yellow).
    RealTime,
    /// Unrendered, and it needs rendering to play in real time (red).
    NeedsRender,
    /// Frames on disk (After Effects' blue disk cache).
    OnDisk,
}

/// One stretch of the render bar along the ruler's bottom edge.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderSpan {
    /// The stretch of time.
    pub range: TimeRange,
    /// What the stretch says about its frames.
    pub state: RenderBarState,
    /// What hovering the stretch says ("Rendered preview"); no tooltip when empty.
    pub tooltip: String,
}

impl RenderSpan {
    /// A span over `range` with `tooltip` shown on hover.
    pub fn new(range: TimeRange, state: RenderBarState, tooltip: impl Into<String>) -> Self {
        Self { range, state, tooltip: tooltip.into() }
    }
}

/// The split-edit points of a sequence (Premiere's L and J cuts): where the video and the audio of a clip start and
/// end apart, drawn as brackets tagged V and A.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SplitMarks {
    /// Where the video starts, if it starts apart from the audio.
    pub video_in: Option<Tick>,
    /// Where the video ends, if it ends apart from the audio.
    pub video_out: Option<Tick>,
    /// Where the audio starts, if it starts apart from the video.
    pub audio_in: Option<Tick>,
    /// Where the audio ends, if it ends apart from the video.
    pub audio_out: Option<Tick>,
}

/// One split-edit bracket: its time, whether it starts a span, and whether it is the audio's.
#[derive(Clone, Copy)]
struct Bracket {
    time: Tick,
    is_in: bool,
    audio: bool,
}

impl SplitMarks {
    /// The marks in part order: video in, video out, audio in, audio out.
    fn listed(&self) -> [Option<Bracket>; 4] {
        let mark = |time: Option<Tick>, is_in: bool, audio: bool| time.map(|time| Bracket { time, is_in, audio });
        [mark(self.video_in, true, false), mark(self.video_out, false, false), mark(self.audio_in, true, true), mark(self.audio_out, false, true)]
    }
}

/// A range drag under way (the work area's or the In/Out band's; a press takes one part): which range, what was
/// grabbed, the range then and where the pointer went down. It lasts from the drag's start to its release or cancel.
#[derive(Clone, Copy, Debug)]
struct RangeHold {
    of: Moving,
    grab: RangeGrab,
    anchor: TimeRange,
    press_x: f32,
}

impl Default for RangeHold {
    fn default() -> Self {
        RangeHold { of: Moving::WorkArea, grab: RangeGrab::Move, anchor: TimeRange::default(), press_x: 0.0 }
    }
}

/// The range after dragging `grab` of it by `moved` from `anchor`; no end gets closer to the other than `frame`, and
/// `settle` snaps a moving time. The one rule of the work area and the In/Out band.
fn dragged_range(grab: RangeGrab, anchor: TimeRange, moved: Tick, frame: Tick, settle: impl Fn(Tick) -> Tick) -> TimeRange {
    match grab {
        RangeGrab::Move => TimeRange::new(settle((anchor.start + moved).max(Tick::ZERO)), anchor.duration),
        RangeGrab::Start => {
            // A settled time can lie past the last start that leaves a frame, when the end is off the frame grid.
            let latest = (anchor.end() - frame).max(Tick::ZERO);
            let start = settle((anchor.start + moved).clamp(Tick::ZERO, latest)).min(latest);
            TimeRange::from_bounds(start, anchor.end())
        }
        RangeGrab::End => {
            let earliest = anchor.start + frame;
            TimeRange::from_bounds(anchor.start, settle((anchor.end() + moved).max(earliest)).max(earliest))
        }
        // A sweep's anchor is the unsnapped time of its press: the range runs between it and the pointer, whichever
        // side the pointer is on, a frame at least.
        RangeGrab::Sweep => {
            let (from, to) = (settle(anchor.start), settle((anchor.start + moved).max(Tick::ZERO)));
            let (low, high) = (from.min(to), from.max(to));
            TimeRange::from_bounds(low, high.max(low + frame))
        }
    }
}

/// A sweep under way: the span it sets, the unsnapped time and the x of its press. It lasts from the press with a
/// sweep's mods to its release or cancel, so a press that began as a sweep stays one whatever is held later.
#[derive(Clone, Copy, Debug)]
struct SweepHold {
    span: RulerSpan,
    from: Tick,
    press_x: f32,
}

impl Default for SweepHold {
    fn default() -> Self {
        SweepHold { span: RulerSpan::WorkArea, from: Tick::ZERO, press_x: 0.0 }
    }
}

/// `event` with its range read as an In/Out drag of `grab`.
fn in_out_event(grab: RangeGrab, event: DragEvent<TimeRange>) -> DragEvent<InOutDrag> {
    let drag = |range| InOutDrag { grab, range };
    match event {
        DragEvent::Begin(range) => DragEvent::Begin(drag(range)),
        DragEvent::Update(range) => DragEvent::Update(drag(range)),
        DragEvent::Commit(range) => DragEvent::Commit(drag(range)),
        DragEvent::Set(range) => DragEvent::Set(drag(range)),
        DragEvent::Cancel => DragEvent::Cancel,
    }
}

/// What a drag moves, so its snap targets leave out its own times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moving {
    Playhead,
    WorkArea,
    InOut,
}

/// The style of the ruler.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TimelineRulerStyle {
    /// The least size. The rows are laid out from the rect's top: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The ruler's background: `surface.chrome`.
    pub fill: StyleColor,
    /// The shade from the In point to the Out point: `state.selected`.
    pub shade: StyleColor,
    /// The work-area bar: `text.muted`, or `text.faint` under [`TimelineLook::Video`].
    pub bar: StyleColor,
    /// The caps at the work-area bar's ends, and at the loop region's under [`RulerLook::Music`]: `accent.indicator`, or
    /// `text.normal` under [`TimelineLook::Video`].
    pub cap: StyleColor,
    /// Under [`RulerLook::Music`], the loop region's fill across the row: `accent.soft`.
    pub loop_fill: StyleColor,
    /// The split-edit brackets: `text.muted`.
    pub bracket: StyleColor,
    /// The playhead, and a monitor's In and Out braces: `data.playhead`, or `line.focus` under [`TimelineLook::Video`].
    pub head: StyleColor,
    /// The render bar over a rendered span: `data.green`.
    pub rendered: StyleColor,
    /// The render bar over a span that plays in real time: `data.yellow`.
    pub real_time: StyleColor,
    /// The render bar over a span that needs rendering: `data.red`.
    pub needs_render: StyleColor,
    /// The render bar over a span cached on disk: `data.blue`.
    pub on_disk: StyleColor,
    /// The tick labels and the split-edit tags.
    pub label: TextLook,
    /// The label of a major tick that starts a phrase, under the view's [`DivisionLook::Phrases`]: larger and in the
    /// full ink, so a phrase's first bar reads apart.
    pub phrase_label: TextLook,
    /// The tick row of a timeline's ruler: the label line over the split-mark row, or over the ticks under
    /// [`TimelineLook::Video`]. A higher line of the labels deepens it.
    pub body: f32,
    /// The work-area band above the body, a monitor's row over its In and Out band, and a lane header's room for ticks
    /// under its labels.
    pub band: f32,
    /// `band` by the tokens.
    #[style(closed = "it is what `band` starts from: a band an adjustment made higher shares no more of the marker row")]
    own_band: f32,
    /// The render bar under the body.
    pub render: f32,
    /// The width of the pentagon head.
    #[style(closed = "the view keeps room for the head at a fitted strip's ends from the same token; a `TokenAdjust` changes both")]
    head_width: f32,
    /// The height of the pentagon head (a monitor's, and [`TimelineLook::Video`]'s), from its top edge to its point.
    pub head_height: f32,
    /// The side of the standard look's triangular head. A ruler lower than a head an app enlarged grows to hold it.
    pub head_side: f32,
    /// The width of a cap at the work-area bar's ends.
    pub cap_width: f32,
    /// The width of the zone that grabs an end of the work area, or a monitor's In or Out.
    pub grab: f32,
    /// Between a tick and its label beside it; the labels stand over their ticks under [`TimelineLook::Video`].
    pub pad: f32,
    /// How far from a snap target a scrub still snaps to it.
    pub reach: f32,
    /// The label row's height, which a higher line of the labels deepens.
    #[style(closed = "it is the line of the caption role, which the labels are set in; a `TokenAdjust` changes both")]
    line: f32,
    /// The [`RulerLook::Music`] row's height: the label line, no thinner than a small icon. A higher line of the labels
    /// deepens it.
    pub music: f32,
    /// The height of a split-edit bracket: that of an audio edit rises from the marks into the labels when it is higher.
    pub bracket_height: f32,
    /// The marker row along the top under [`MarkerPlacement::InRuler`], as high as the marker strip; none beside.
    #[style(closed = "it is the height of the marker strip shown in it; an `Adjust` of `MarkerStripStyle` changes both")]
    markers: f32,
    /// How far the markers' hit areas reach below their row, over the work-area bar's top edge.
    #[style(closed = "the marker strip is shown in the room this adds, and its flags would stand over the work-area bar")]
    marker_reach: f32,
    /// How many label heights apart labelled ticks stand at least.
    pub label_gap: f32,
    /// Under [`TimelineLook::Video`]: the room over the marker row's flags (an empty row a marker strip high and a
    /// small inset, as production's ruler stood under the timecode's room). The other looks don't use it.
    pub marker_inset: f32,
    /// Under [`TimelineLook::Video`]: the major ticks' length, and the height of the row In and Out shade.
    #[style(closed = "the label line stands over the ticks in `body`, which keeps its height")]
    tick_depth: f32,
    /// Under [`TimelineLook::Video`]: between the ticks' lower ends and the render bar.
    #[style(closed = "the label line stands over the ticks in `body`, which keeps its height")]
    tick_gap: f32,
    /// The app's timeline look is [`TimelineLook::Video`]: the pentagon head on the tick row, In and Out shading the
    /// ticks under the labels' line. Else the head is a triangle at the top over a line through the ruler, and In and
    /// Out shade the whole tick row.
    #[style(closed = "the rows and colours beside it follow the same look: set `TimelineLook`")]
    video: bool,
}

impl TimelineRulerStyle {
    /// The line of the labels, a phrase's among them, where an app made one higher, else 0.
    fn grown_label(&self, sizes: &TypeTokens) -> f32 {
        self.label.grown_line(LABEL_ROLE, sizes).max(self.phrase_label.grown_line(PHRASE_ROLE, sizes))
    }

    /// The label row's height: `line`, or a higher line of the labels.
    fn label_row(&self, sizes: &TypeTokens) -> f32 {
        self.line.max(self.grown_label(sizes))
    }

    /// The tick row's height: `body`, deeper by what a taller line of the labels adds to its label row and, outside
    /// [`TimelineLook::Video`], to the split-mark row under it, which holds a line of the labels too.
    fn tick_body(&self, sizes: &TypeTokens) -> f32 {
        let rows = if self.video { 1.0 } else { 2.0 };
        self.body + rows * (self.label_row(sizes) - self.line)
    }

    fn height(&self, sizes: &TypeTokens) -> f32 {
        self.band + self.tick_body(sizes) + self.render
    }
}

/// `rect` less the marker row `row` high along its top: where the ruler's own rows stand.
fn under_markers(rect: Rect, row: f32) -> Rect {
    Rect::from_min_max(Pos2::new(rect.left(), (rect.top() + row).min(rect.bottom())), rect.max)
}

/// The tick body: the label line, as thick as its labels need and no thinner than a small icon, over the split-mark
/// row, one label line so a tag fits in it.
fn body_height(tokens: &UiTokens) -> f32 {
    label_line(tokens) + tokens.typography.get(LABEL_ROLE).line_height
}

/// The label line: as thick as its labels need and no thinner than a small icon.
fn label_line(tokens: &UiTokens) -> f32 {
    tokens.size.icon.sm.max(tokens.typography.get(LABEL_ROLE).line_height)
}

/// The split-mark row along the bottom of the tick body: video brackets hang from its top, audio brackets stand on its
/// bottom, and their tags stay inside it, clear of the tick labels above.
fn mark_row(body: Rect, style: &TimelineRulerStyle, sizes: &TypeTokens) -> Rect {
    if style.video {
        return tick_row(body, style);
    }
    Rect::from_min_max(Pos2::new(body.left(), body.bottom() - style.label_row(sizes)), body.max)
}

/// Under [`TimelineLook::Video`]: the row the ticks stand in along the bottom of the tick body, a gap over the render
/// bar, as deep as a major tick. The labels stand on its top, the In/Out shading and the split marks fill it, and the
/// playhead's head stands on the render bar across it.
fn tick_row(body: Rect, style: &TimelineRulerStyle) -> Rect {
    let bottom = (body.bottom() - style.tick_gap).max(body.top());
    Rect::from_min_max(Pos2::new(body.left(), (bottom - style.tick_depth).max(body.top())), Pos2::new(body.right(), bottom))
}

/// The rows of the ruler inside `rect`: the work-area band, the tick body and the render bar.
fn rows(rect: Rect, style: &TimelineRulerStyle, sizes: &TypeTokens) -> (Rect, Rect, Rect) {
    let band = Rect::from_min_size(rect.min, Vec2::new(rect.width(), style.band));
    let body = Rect::from_min_size(band.left_bottom(), Vec2::new(rect.width(), style.tick_body(sizes)));
    let render = Rect::from_min_size(body.left_bottom(), Vec2::new(rect.width(), style.render));
    (band, body, render)
}

/// The ruler across the top of a timeline: ticks and labels, the playhead's head, In and Out shading (inside the
/// span), the work-area bar, the render bar and split-edit marks.
///
/// - Press and drag scrubs the playhead (snapped to [`snap`](Self::snap) targets when given; Shift snaps when no
///   targets are given, as After Effects), reported as the playhead's edit; Esc during a scrub cancels it back to
///   where it began.
/// - The work-area bar drags by its middle (moves) or an end (moves that end), Shift snaps, reported as a
///   [`DragEvent<TimeRange>`] in [`TimelineRulerResponse::work_area`]; double-clicking it sets it to the visible span.
///   The three zones are pointer-only: the Work Area In and Out point commands set it by keyboard. They show
///   [`work_area_tooltip`](Self::work_area_tooltip), and a secondary click on the bar asks for the ruler's menu as one
///   on the strip does.
/// - [`RulerLook::Monitor`]: ticks without labels and the In/Out band with brace ends instead of the work, render and
///   split rows. An end drags where its mark is set and the band drags with both set, by the work area's rule,
///   reported in [`TimelineRulerResponse::in_out`]; Esc cancels. The playhead's head sits over them and scrubs. With
///   [`in_out_fixed`](Self::in_out_fixed) the band is drawn but nothing grabs it: a press there scrubs.
/// - [`RulerLook::Lane`]: the label line over the ticks, In and Out shading, no work, render or split rows: the header
///   of an inspector's keyframe lanes.
/// - Keyboard: one Tab stop. Left and Right step the playhead one frame (Shift: five), Home and End go to the start
///   and the end; each a `Set`.
/// - A secondary click reports the time under it in [`TimelineRulerResponse::context`]; the Menu key, Shift+F10 or
///   AccessKit's `ShowContextMenu` on the ruler's node report the playhead there.
/// - A vertical wheel over the ruler zooms the enclosing `TimelineView` about the pointer, focused or not.
/// - AccessKit: a slider named by the label, value the playhead's text, numeric value the playhead in seconds over
///   `0..=end`.
/// - Under the app's [`MarkerPlacement::InRuler`] the timeline and monitor looks keep a marker row along the top, on the
///   ruler's fill, which scrubs as the rest; [`RulerWithMarkers`](super::RulerWithMarkers) shows the
///   strip over it.
#[derive(Component, Props)]
#[component(content_painter)]
pub struct TimelineRuler<'a> {
    #[common]
    common: Common,
    playhead: Bind<'a, Tick>,
    /// Mark In and Mark Out. Each names a frame, and both frames are in the marked span, so the span ends one frame
    /// after the Out mark, at the axis's frame rate: pass the Out mark itself, not the span's end. The span is shaded;
    /// with one mark set it runs from the start or to the end. With no [`snap`](Self::snap) targets, Shift snaps to In
    /// and to the span's end, where the band ends.
    #[prop]
    in_out: (Option<Tick>, Option<Tick>),
    /// With [`RulerLook::Monitor`], the In/Out band and its braces are drawn but nothing grabs them: a press there scrubs
    /// the playhead as anywhere else on the ruler (a subclip's fixed range).
    #[prop]
    in_out_fixed: bool,
    /// Whether the monitor's In/Out body can move both marks. Defaults to true. When false, the band still draws,
    /// presses on its body scrub, and each endpoint remains independently editable unless the range is fixed.
    #[prop]
    in_out_body_movable: bool,
    /// The work area, drawn as a bar.
    #[prop]
    work_area: Option<TimeRange>,
    /// The render bar along the bottom edge: Premiere's per-stretch green, yellow and red with a tooltip each; After
    /// Effects' RAM and disk caches are `Rendered` and `OnDisk` stretches. Later stretches paint over earlier ones.
    #[prop]
    render_bar: &'a [RenderSpan],
    /// The split-edit brackets.
    #[prop]
    split_marks: SplitMarks,
    /// Scrubbing snaps to these targets (Premiere with Snap on). Without a quantising grid, a snapped scrub proposes
    /// the target's nearest whole frame while the snap line stays at the target time.
    #[prop]
    snap: Option<&'a SnapTargets>,
    /// What the playhead alone snaps to, and whether it does so without Shift ([`scrub_snap`](Self::scrub_snap)).
    scrub_snap: Option<(&'a SnapTargets, bool)>,
    /// The tooltip of the work-area parts.
    #[prop(into)]
    work_area_tooltip: Option<Label>,
    /// The key of the work-area bar's node, as a whole (a host's `<panel>.workArea`); the bar's parts are keyed under the
    /// ruler's own key otherwise.
    /// The work-area bar's full automation key.
    #[prop(into)]
    work_area_key: Option<std::sync::Arc<str>>,
    /// Names the playhead's head, the part a drag grabs, for automation with `key`, a whole key the host supplies (a
    /// host's `source.playhead`).
    #[prop(into)]
    playhead_key: Option<std::sync::Arc<str>>,
    /// The In and Out ends' whole automation keys (a host's `source.range.in` and `source.range.out`).
    range_keys: Option<(std::sync::Arc<str>, std::sync::Arc<str>)>,
    /// Names the body of the monitor look's marked range, the band between its In and Out ends that a drag moves
    /// whole, for automation with `key`, a whole key the host supplies, in place of `<key>.inOutBand`.
    #[prop(into)]
    range_body_key: Option<std::sync::Arc<str>>,
    /// How the ruler looks.
    #[prop]
    look: RulerLook,
    /// The spans a press sweeps instead of scrubbing: a press with exactly a listed `Mods` (`Mods::NONE` makes a plain
    /// drag sweep) sweeps its span from the press to the pointer, snapped as a scrub by default. A `WorkArea` sweep
    /// reports through [`TimelineRulerResponse::work_area`], an `InOut` one through
    /// [`TimelineRulerResponse::in_out`] with [`RangeGrab::Sweep`]; a press with the mods and no drag reports
    /// [`TimelineRulerResponse::sweep_click`]. A read-only or disabled ruler sweeps nothing and scrubs.
    #[prop]
    sweeps: &'a [(Mods, RulerSpan)],
    /// How a sweep snaps to the grid when no point target is in reach. Also applies to a click with the sweep's keys.
    #[prop]
    sweep_snap: SweepSnap,
    sweep_click: Option<(RulerSpan, Tick)>,
    work: Option<DragEvent<TimeRange>>,
    in_out_drag: Option<DragEvent<InOutDrag>>,
    snapped: Option<Tick>,
    context: Option<Tick>,
    /// The pentagon head as this pass painted it, where it reaches past the ruler's ends ([`RulerHead`]).
    overhang: Option<RulerHead>,
    /// The ruler shows no playhead (a view whose `follow` has none, as a music editor's pattern mode): no head, no line
    /// and no head part. A press still scrubs and reports the time, for the host to start a playhead from.
    #[prop]
    hide_playhead: bool,
}

/// The playhead's pentagon head where it reaches past an end of the ruler (the playhead at the sequence's start): the
/// ruler draws only the part inside it, and the view around it draws the head whole over the headers
/// ([`Overlay::head`](super::view::Overlay::head)), as a video editor's head stands whole at time zero.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RulerHead {
    /// The head's outline, in screen points.
    pub shape: Vec<Pos2>,
    /// Its fill.
    pub color: StyleColor,
}

impl<'a> TimelineRuler<'a> {
    /// A ruler named `label` that edits `playhead`. The time axis comes from the `TimelineView` around it.
    pub fn new(label: impl Into<Label>, playhead: Bind<'a, Tick>) -> Self {
        TimelineRuler {
            common: Common::new(),
            playhead,
            in_out: (None, None),
            in_out_fixed: false,
            in_out_body_movable: true,
            work_area: None,
            render_bar: &[],
            split_marks: SplitMarks::default(),
            snap: None,
            scrub_snap: None,
            work_area_tooltip: None,
            work_area_key: None,
            playhead_key: None,
            range_keys: None,
            range_body_key: None,
            look: RulerLook::Timeline,
            sweeps: &[],
            sweep_snap: SweepSnap::default(),
            sweep_click: None,
            work: None,
            in_out_drag: None,
            snapped: None,
            context: None,
            overhang: None,
            hide_playhead: false,
        }
        .label(label)
        .ltr_axis()
    }

    /// Snaps the playhead to `targets`, in place of [`snap`](Self::snap)'s: `always`, or else only while Shift is held,
    /// so it scrubs freely and stops at a cut on demand. They are what the playhead snaps to, so the playhead itself is
    /// not among them: every one of them counts, also one at the time the playhead is on. Without a quantising grid,
    /// a snapped scrub proposes the target's nearest whole frame while the snap line stays at the target time.
    #[must_use]
    pub fn scrub_snap(mut self, targets: &'a SnapTargets, always: bool) -> Self {
        self.scrub_snap = Some((targets, always));
        self
    }

    /// Names the In and Out ends of the monitor look's marked range for automation with `start` and `end`, whole keys
    /// the host supplies, in place of `<key>.inEnd` and `<key>.outEnd`.
    #[must_use]
    pub fn range_keys(mut self, start: impl Into<std::sync::Arc<str>>, end: impl Into<std::sync::Arc<str>>) -> Self {
        self.range_keys = Some((start.into(), end.into()));
        self
    }

    /// The span the marks give on `axis`, as the timeline's lanes and a waveform strip shade it.
    fn marked(&self, axis: &TimeAxis) -> Option<TimeRange> {
        marked_range(self.in_out, axis.format.rate, axis.end)
    }

    fn offers_in_out(&self, part: PartKey) -> bool {
        let (mark_in, mark_out) = self.in_out;
        match part {
            IN_OUT_BAND => self.in_out_body_movable && mark_in.is_some() && mark_out.is_some(),
            IN_END => mark_in.is_some(),
            OUT_END => mark_out.is_some(),
            _ => false,
        }
    }

    /// The times a drag of `moving` on `axis` snaps to: the app's targets (the playhead's own, when it has them), else
    /// with Shift what the ruler itself shows (the marked span's edges, the work area's ends and the playhead), less the
    /// dragged range's own times.
    fn targets(&self, shift: bool, playhead: Tick, moving: Moving, axis: &TimeAxis) -> Option<Vec<Tick>> {
        let scrubbed = self.scrub_snap.filter(|_| moving == Moving::Playhead);
        if scrubbed.is_some_and(|(_, always)| !always && !shift) {
            return None;
        }
        if let Some((targets, _)) = scrubbed {
            return Some(targets.times().collect());
        }
        if let Some(targets) = self.snap {
            let mut times: Vec<Tick> = targets.times().collect();
            // The playhead is one of the app's targets for everything else; dragging it, it would snap onto its own
            // position, so it moves only in jumps. One entry goes: a cut at the same time is listed on its own.
            if moving == Moving::Playhead
                && let Some(at) = times.iter().position(|t| *t == playhead)
            {
                times.remove(at);
            }
            return Some(times);
        }
        shift.then(|| {
            let mut times = Vec::new();
            if moving != Moving::InOut {
                times.extend(marked_edges(self.in_out, axis.format.rate, axis.end));
            }
            if moving != Moving::WorkArea {
                times.extend(self.work_area.into_iter().flat_map(|area| [area.start, area.end()]));
            }
            times.push(playhead);
            times
        })
    }

    /// This pass's event of a drag of `grab` of `range` through `key`: the held range moved by the pointer since the
    /// press, snapped as [`targets`](Self::targets) give. A click with no drag gives none (only `DragStart` begins), and
    /// the second press of a double click drags nothing.
    fn range_drag(
        &self,
        cx: &mut Cx<'_, Self>,
        key: PartKey,
        grab: RangeGrab,
        range: TimeRange,
        axis: &TimeAxis,
        moving: Moving,
    ) -> Option<(RangeGrab, DragEvent<TimeRange>)> {
        let tolerance = snap_reach(cx.style, axis);
        let press = cx.part(key).press;
        let start = press.phase.start().filter(|start| start.button == PointerButton::Primary)?;
        if start.clicks >= 2 {
            return None;
        }
        let playhead = cx.value().copied().unwrap_or(Tick::ZERO);
        // The hold begins with the drag: a press released within slop (`Release { click: false }` on an end, which
        // senses no click) finds none and reports nothing.
        let slot = cx.press_slot::<RangeHold>();
        if matches!(press.phase, PressPhase::DragStart { .. }) {
            *slot = Some(RangeHold { of: moving, grab, anchor: range, press_x: start.origin.x });
        }
        let held = (*slot)?;
        // The hold ends with the press, so a later press never reads it.
        if matches!(press.phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) {
            *slot = None;
        }
        let targets = self.targets(press.mods.shift, playhead, moving, axis);
        let rate = axis.format.rate;
        let next = |x: f32| {
            let moved = Tick::from_seconds_f64(f64::from(x - held.press_x) / axis.view.points_per_second);
            let settle = |t: Tick| nearest(targets.as_deref().unwrap_or(&[]), t, tolerance).unwrap_or_else(|| rate.snap_nearest(t));
            dragged_range(held.grab, held.anchor, moved, rate.frame_duration(), settle)
        };
        let event = match press.phase {
            PressPhase::DragStart { pos, .. } => DragEvent::Begin(next(pos.x)),
            PressPhase::Drag { pos, .. } => DragEvent::Update(next(pos.x)),
            PressPhase::Release { pos, click: false, .. } => DragEvent::Commit(next(pos.x)),
            PressPhase::Cancel { .. } => DragEvent::Cancel,
            _ => return None,
        };
        Some((held.grab, event))
    }

    /// Prefer a point target in reach, then a grid edge, then a frame. Only a point target draws a snap line.
    fn settled(&self, targets: Option<&[Tick]>, t: Tick, tolerance: Tick, axis: &TimeAxis, grid: SweepSnap) -> (Tick, Option<Tick>) {
        if let Some(hit) = targets.and_then(|targets| nearest(targets, t, tolerance)) {
            return (hit, Some(hit));
        }
        match self.snap.filter(|snap| snap.quantises()) {
            Some(snap) => {
                let edge = match grid {
                    SweepSnap::CellStart => snap_floor(snap, t),
                    SweepSnap::Nearest => snap_nearest_cell(snap, t),
                };
                (edge.max(Tick::ZERO), None)
            }
            None => (axis.format.rate.snap_nearest(t), None),
        }
    }

    /// The sweep of this pass's press on the scrub strip: a primary press with exactly a [`sweeps`](Self::sweeps)
    /// entry's mods holds that span from its `Down`; its drag reports the swept range, and a release
    /// within slop reports [`TimelineRulerResponse::sweep_click`] at the press's snapped time. Returns whether the press
    /// is a sweep, so the strip does not scrub with it. A pass applies only its own phase: the hold is the press's
    /// slot, set at `Down` and cleared at the release or cancel, so a second pass of a frame reads the same hold and
    /// reports nothing the first pass did not receive.
    fn sweep(&mut self, cx: &mut Cx<'_, Self>, axis: &TimeAxis, live: bool) -> bool {
        if self.sweeps.is_empty() || cx.part_if_declared(SCRUB).is_none() {
            return false;
        }
        let press = cx.part(SCRUB).press;
        let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { return false };
        let left = axis.time_rect(cx.rect).left();
        let slot = cx.press_slot::<SweepHold>();
        if matches!(press.phase, PressPhase::Down { .. })
            && live
            && let Some(&(_, span)) = self.sweeps.iter().find(|(mods, _)| *mods == press.mods)
        {
            *slot = Some(SweepHold { span, from: time_at(axis, start.origin.x, left), press_x: start.origin.x });
        }
        let Some(held) = *slot else { return false };
        if matches!(press.phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) {
            *slot = None;
        }
        let playhead = cx.value().copied().unwrap_or(Tick::ZERO);
        let moving = match held.span {
            RulerSpan::WorkArea => Moving::WorkArea,
            RulerSpan::InOut => Moving::InOut,
        };
        let targets = self.targets(false, playhead, moving, axis);
        let tolerance = snap_reach(cx.style, axis);
        let settle = |t: Tick| self.settled(targets.as_deref(), t, tolerance, axis, self.sweep_snap).0;
        let anchor = TimeRange::new(held.from, Tick::ZERO);
        let swept = |x: f32| {
            let moved = Tick::from_seconds_f64(f64::from(x - held.press_x) / axis.view.points_per_second);
            dragged_range(RangeGrab::Sweep, anchor, moved, axis.format.rate.frame_duration(), settle)
        };
        let event = match press.phase {
            PressPhase::DragStart { pos, .. } => DragEvent::Begin(swept(pos.x)),
            PressPhase::Drag { pos, .. } => DragEvent::Update(swept(pos.x)),
            PressPhase::Release { pos, click: false, .. } => DragEvent::Commit(swept(pos.x)),
            PressPhase::Release { click: true, .. } => {
                self.sweep_click = Some((held.span, settle(held.from)));
                return true;
            }
            PressPhase::Cancel { .. } => DragEvent::Cancel,
            _ => return true,
        };
        match held.span {
            RulerSpan::WorkArea => self.work = Some(event),
            RulerSpan::InOut => self.in_out_drag = Some(in_out_event(RangeGrab::Sweep, event)),
        }
        true
    }

    /// The playhead: a press or drag on the strip or the head scrubs from `playhead`, a release commits. The head edits
    /// no marks, and the strip does not scrub with a press that is `sweeping`.
    fn scrub(&mut self, cx: &mut Cx<'_, Self>, axis: &TimeAxis, playhead: Tick, sweeping: bool) {
        let left = axis.time_rect(cx.rect).left();
        let tolerance = snap_reach(cx.style, axis);
        for key in [SCRUB, HEAD] {
            if cx.part_if_declared(key).is_none() || (key == SCRUB && sweeping) {
                continue;
            }
            let press = cx.part(key).press;
            let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
            let at = match press.phase {
                PressPhase::Down { .. } => Some(start.origin.x),
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => Some(pos.x),
                _ => None,
            };
            if let Some(x) = at {
                let t = time_at(axis, x, left);
                let targets = self.targets(press.mods.shift, playhead, Moving::Playhead, axis);
                let (to, hit) = self.settled(targets.as_deref(), t, tolerance, axis, SweepSnap::CellStart);
                // Keep snapped scrubs on whole frames when no quantising grid is active, so a host that stores its
                // playhead on frames does not trigger `CancelReason::HostChanged`. The snap line keeps the target time.
                let to = if hit.is_some() && !self.snap.is_some_and(SnapTargets::quantises) {
                    axis.format.rate.snap_nearest(to).max(Tick::ZERO)
                } else {
                    to
                };
                self.snapped = hit;
                cx.propose(to);
            }
            if matches!(press.phase, PressPhase::Release { .. }) {
                cx.commit();
            }
        }
    }

    /// Closes with a cancel the begin the host received when a range or its gesture is disabled during its drag: the
    /// work area while the ruler is not `live` or has none, the In/Out while it is not `in_out_live` or its band stops
    /// moving, and a sweep while the ruler is not `live` (a sweep needs no range set before it).
    fn cancel_disabled_holds(&mut self, cx: &mut Cx<'_, Self>, live: bool, in_out_live: bool) {
        let held_on = cx.press_slot::<RangeHold>().map(|hold| (hold.of, hold.grab));
        match held_on {
            Some((Moving::WorkArea, _)) if !live || self.work_area.is_none() => {
                *cx.press_slot::<RangeHold>() = None;
                self.work = Some(DragEvent::Cancel);
            }
            Some((Moving::InOut, grab)) if !in_out_live || (grab == RangeGrab::Move && !self.in_out_body_movable) => {
                *cx.press_slot::<RangeHold>() = None;
                self.in_out_drag = Some(in_out_event(grab, DragEvent::Cancel));
            }
            _ => {}
        }
        let sweep_on = cx.press_slot::<SweepHold>().map(|hold| hold.span);
        if let (Some(span), false) = (sweep_on, live) {
            *cx.press_slot::<SweepHold>() = None;
            match span {
                RulerSpan::WorkArea => self.work = Some(DragEvent::Cancel),
                RulerSpan::InOut => self.in_out_drag = Some(in_out_event(RangeGrab::Sweep, DragEvent::Cancel)),
            }
        }
    }

    /// The assistive technology `SetValue` requests: the playhead, or the range part a node stands for, goes to the frame
    /// nearest the time asked for, or to a limit of its node's range or of a range's shortest length, on a frame or not.
    /// A request during a drag is dropped. A range part scrolled out of view keeps its node, and takes requests.
    fn run_set_value(&mut self, cx: &mut Cx<'_, Self>, axis: &TimeAxis, live: bool, in_out_live: bool) {
        let rate = axis.format.rate;
        let end = axis.end.max(Tick::ZERO);
        let own = cx.intents().take_set_value();
        let head = self.playhead_key.is_some() && cx.part_if_declared(HEAD).is_some();
        let asked = cx.intents().take_set_value_at(HEAD).filter(|_| head).or(own);
        let work = self.work_area.filter(|area| live && self.look == RulerLook::Timeline && !area.is_empty());
        let in_out = self.marked(axis).filter(|_| in_out_live && !self.in_out_fixed);
        let ranges = [
            (Moving::WorkArea, RangeGrab::Move, WORK_BAR, work),
            (Moving::WorkArea, RangeGrab::Start, WORK_START, work),
            (Moving::WorkArea, RangeGrab::End, WORK_END, work),
            (Moving::InOut, RangeGrab::Move, IN_OUT_BAND, in_out.filter(|_| self.offers_in_out(IN_OUT_BAND))),
            (Moving::InOut, RangeGrab::Start, IN_END, in_out.filter(|_| self.offers_in_out(IN_END))),
            (Moving::InOut, RangeGrab::End, OUT_END, in_out.filter(|_| self.offers_in_out(OUT_END))),
        ];
        let asked_range = ranges.into_iter().find_map(|(of, grab, key, range)| Some((of, grab, range?, cx.intents().take_set_value_at(key)?)));
        let held = cx.press_slot::<RangeHold>().is_some() || cx.press_slot::<SweepHold>().is_some();
        // A drag that ended in this pass has its own event to report.
        if held || cx.gesture().is_some() || self.work.is_some() || self.in_out_drag.is_some() {
            return;
        }
        if let Some(value) = asked {
            let shown = cx.value().copied().unwrap_or(Tick::ZERO);
            let to = Tick::from_seconds_f64(value).clamp(Tick::ZERO, end);
            let snapped = rate.snap_nearest(to).min(end);
            if value != shown.seconds() && to != shown && snapped != shown {
                cx.set(snapped);
            }
        }
        let Some((of, grab, range, value)) = asked_range else { return };
        let (from, highest) = match grab {
            RangeGrab::Move => (range.start, (end - range.duration).max(range.start)),
            RangeGrab::End => (range.end(), end.max(range.end())),
            RangeGrab::Start | RangeGrab::Sweep => (range.start, end.max(range.start)),
        };
        let to = Tick::from_seconds_f64(value).clamp(Tick::ZERO, highest);
        // The node still shows the same time, so a range off the frame grid stays where it is.
        if value == from.seconds() || to == from {
            return;
        }
        let next = dragged_range(grab, range, to - from, rate.frame_duration(), |t| rate.snap_nearest(t).min(highest));
        let position = if grab == RangeGrab::End { next.end() } else { next.start };
        if next == range || !(Tick::ZERO..=highest).contains(&position) {
            return;
        }
        match of {
            Moving::InOut => self.in_out_drag = Some(in_out_event(grab, DragEvent::Set(next))),
            _ => self.work = Some(DragEvent::Set(next)),
        }
    }

    /// The keys: a frame (Shift: five) either way, or the start or the end. The ruler keeps its axis (`ltr_axis`), so
    /// Forward is Right Arrow, a later time, in either direction.
    fn step_keys(cx: &mut Cx<'_, Self>, axis: &TimeAxis) {
        let rate = axis.format.rate;
        while let Some((mv, mods)) = cx.intents().take_move() {
            let frames = if mods.extend { SHIFT_STEP_FRAMES } else { STEP_FRAMES };
            let from = rate.frame_at(cx.value().copied().unwrap_or(Tick::ZERO));
            let to = match mv {
                NavMove::Back => Some(rate.tick_of(from.saturating_sub(frames))),
                NavMove::Forward => Some(rate.tick_of(from.saturating_add(frames))),
                NavMove::Start => Some(Tick::ZERO),
                NavMove::End => Some(axis.end),
                _ => None,
            };
            if let Some(to) = to {
                cx.set(to.max(Tick::ZERO));
            }
        }
    }

    /// The monitor look's In/Out parts: an end where its mark is set, the band between them with both set, and the
    /// playhead's head over all of them, so a press on the head scrubs even where it covers an end.
    fn in_out_parts(&self, rect: Rect, axis: &TimeAxis, cx: &mut PartsCx<'_, Self>) {
        let Some(range) = self.marked(axis) else { return };
        let (left, grab) = (rect.left(), cx.style.grab);
        let (a, b) = (axis.x_of(range.start, left), axis.x_of(range.end(), left));
        let mid = (a + b) / 2.0;
        let both = self.in_out.0.is_some() && self.in_out.1.is_some();
        // With both ends set they share the band's width at its middle, so a short band keeps a grab for each end.
        let (in_inner, out_inner) = if both { ((a + grab / 2.0).min(mid), (b - grab / 2.0).max(mid)) } else { (a + grab / 2.0, b - grab / 2.0) };
        let reason = "the Mark In and Mark Out commands set them";
        let column = |x0: f32, x1: f32| Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(x1, rect.bottom())).intersect(rect);
        if both && self.in_out_body_movable {
            let band = monitor_band(rect, cx.style);
            let body = Rect::from_min_max(Pos2::new(in_inner, band.top()), Pos2::new(out_inner, band.bottom())).intersect(rect);
            if body.width() > 0.0 {
                cx.part(IN_OUT_BAND, body)
                    .sense(Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .cursor(CursorIcon::Grab)
                    .pointer_only(reason);
            }
        }
        let ends = [
            (IN_END, self.in_out.0.is_some(), column(a - grab / 2.0, in_inner)),
            (OUT_END, self.in_out.1.is_some(), column(out_inner, b + grab / 2.0)),
        ];
        for (key, set, zone) in ends {
            if set && zone.width() > 0.0 {
                cx.part(key, zone)
                    .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 1))
                    .cursor(CursorIcon::ResizeHorizontal)
                    .pointer_only(reason);
            }
        }
        let playhead = cx.value().copied().unwrap_or(Tick::ZERO);
        let x = axis.x_of(playhead, left);
        let half = cx.style.head_width / 2.0;
        let head = column(x - half, x + half);
        if head.width() > 0.0 && !self.hide_playhead {
            cx.part(HEAD, head)
                .sense(Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 2))
                .cursor(CursorIcon::ResizeHorizontal)
                .pointer_only("the arrow keys step the playhead");
        }
    }
}

impl TimelineRuler<'_> {
    /// The ruler's ticks over the view's shown times ([`TimeAxis::visible`]), one path for every look: the lines of the
    /// divisions of the `TimelineView` around it, else of the timecode divisions of the axis. A level-0 line is a major
    /// tick and carries its label, level 1 a mid tick and finer levels minor ones. Also the times at which a phrase
    /// starts, under the view's [`DivisionLook::Phrases`]; none under [`DivisionLook::Lines`] or for divisions that
    /// group no phrases.
    fn ticks(&self, cx: &Cx<'_, Self>, axis: &TimeAxis) -> ShownTicks {
        let style = cx.style;
        let visible = axis.visible;
        let line = style.label_row(cx.env.type_sizes());
        let set = time_divisions(&cx.env);
        let timecode = TimecodeDivisions { format: axis.format };
        let divisions: &dyn TimeDivisions = set.as_deref().unwrap_or(&timecode);
        let label_gap = if self.look == RulerLook::Music { MUSIC_LABEL_GAP_LINES } else { style.label_gap };
        let ticks = divisions
            .lines(visible, axis.view.points_per_second, tick_gap(line), line * label_gap)
            .into_iter()
            .map(|line| TimeTick { at: line.at, label: line.label.filter(|_| line.level == 0), rank: rank_of(line.level) })
            .collect();
        let phrases = match division_look(&cx.env) {
            DivisionLook::Phrases => divisions.phrases(visible).into_iter().map(|phrase| phrase.range.start).collect(),
            _ => Vec::new(),
        };
        ShownTicks { ticks, phrases }
    }

    /// The marker row's height: the style's, but none for the lane look, which carries no markers.
    fn marker_row(&self, style: &TimelineRulerStyle) -> f32 {
        if self.look == RulerLook::Lane { 0.0 } else { style.markers }
    }

    /// Whether the playhead's head is the standard look's triangle.
    fn shows_triangle(&self, style: &TimelineRulerStyle) -> bool {
        !self.hide_playhead
            && match self.look {
                RulerLook::Music => true,
                RulerLook::Monitor => false,
                RulerLook::Timeline | RulerLook::Lane => !style.video,
            }
    }

    /// How far below the top the ruler's own rows start. The timeline look's work-area band and the monitor look's top
    /// row share the bottom of the marker row, as production's bars ran under their flags, so the markers make the
    /// ruler no taller than their row less the band: the monitor's In/Out band starts where the flags end. A band an app made
    /// higher shares what the shared one does, so the flags keep their room.
    ///
    /// Under [`TimelineLook::Video`] the timeline look's flags stand a small inset below its top and the work-area band
    /// starts under them, as production's: its flags were the marker row's whole height.
    fn rows_top(&self, style: &TimelineRulerStyle) -> f32 {
        let row = self.marker_row(style);
        match self.look {
            RulerLook::Timeline if style.video && row > 0.0 => row + style.marker_inset,
            RulerLook::Timeline | RulerLook::Monitor => (row - style.band.min(style.own_band)).max(0.0),
            RulerLook::Lane | RulerLook::Music => row,
        }
    }

    /// The [`RulerLook::Music`] row: the loop region and the marked range shaded across it, each loop end an accent
    /// cap, and a bar number a pad after each labelled line, centred in the row. Its labels are its only marks.
    fn paint_music(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, axis: &TimeAxis, rect: Rect) {
        let style = cx.style;
        let draw = ui.draw();
        let left = rect.left();
        let span = |range: TimeRange| {
            Rect::from_min_max(Pos2::new(axis.x_of(range.start, left), rect.top()), Pos2::new(axis.x_of(range.end(), left), rect.bottom()))
        };
        if let Some(range) = self.marked(axis) {
            draw.fill(&PaintShape::Rect(span(range).intersect(rect), CornerRadius::ZERO), style.shade);
        }
        if let Some(area) = self.shown_work_area().filter(|area| !area.is_empty()) {
            let bar = span(area);
            draw.fill(&PaintShape::Rect(bar.intersect(rect), CornerRadius::ZERO), style.loop_fill);
            for x in [bar.left(), bar.right()] {
                let cap = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(style.cap_width, rect.height())).intersect(rect);
                draw.fill(&PaintShape::Rect(cap, CornerRadius::ZERO), style.cap);
            }
        }
        let shown = self.ticks(cx, axis);
        for (tick, text) in shown.ticks.iter().filter_map(|tick| tick.label.as_ref().map(|text| (tick, text))) {
            let layout = draw.layout(&label_run(cx, tick, text, &shown.phrases), f32::INFINITY);
            let at = Pos2::new(axis.x_of(tick.at, left) + style.pad, rect.center().y - layout.size().y / 2.0);
            if rect.contains_rect(Rect::from_min_size(at, layout.size())) {
                draw.galley(at, &layout);
            }
        }
    }

    /// The work area as shown: as a drag of it gives it while the drag runs, else as the host set it.
    fn shown_work_area(&self) -> Option<TimeRange> {
        match self.work {
            Some(DragEvent::Begin(range) | DragEvent::Update(range) | DragEvent::Commit(range) | DragEvent::Set(range)) => Some(range),
            _ => self.work_area,
        }
    }

    /// The monitor look under the head: the In/Out band (as dragged, while a drag runs) with a brace at each set end,
    /// and the ticks along the bottom edge without labels.
    fn paint_monitor(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, axis: &TimeAxis, rect: Rect) {
        let style = cx.style;
        let left = rect.left();
        let band = monitor_band(rect, style);
        let dragged = self.in_out_drag.as_ref().and_then(DragEvent::value).map(|drag| drag.range);
        if let Some(range) = dragged.or_else(|| self.marked(axis)) {
            let draw = ui.draw();
            let (a, b) = (axis.x_of(range.start, left), axis.x_of(range.end(), left));
            let span = Rect::from_min_max(Pos2::new(a, band.top()), Pos2::new(b.max(a), band.bottom())).intersect(rect);
            draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), style.shade);
            let depth = style.head_width / 3.0;
            for (set, x, inward) in [(self.in_out.0.is_some(), a, 1.0), (self.in_out.1.is_some(), b, -1.0)] {
                if set {
                    draw.stroke(&PaintShape::Path(brace(x, inward, band, depth)), StrokeWidth::Thin, style.head);
                }
            }
        }
        // A monitor's scrub bar has two short tick lengths and no labels: a major tick, which would carry a label and run
        // the ruler's whole depth up through the marker lane, is the mid length here and the rest are minor, all
        // standing in the In/Out band under the markers.
        let marks: Vec<TickMark> = self
            .ticks(cx, axis)
            .ticks
            .iter()
            .map(|tick| {
                let rank = if matches!(tick.rank, TickRank::Major) { TickRank::Mid } else { TickRank::Minor };
                TickMark::new(axis.x_of(tick.at, left) - left, rank)
            })
            .collect();
        ui.content_painter(cx).ticks(band, TickEdge::Bottom, RulerFace::Edge, &marks);
    }

    /// The ticks and labels under [`TimelineLook::Video`]: short ticks in the tick row, a major one its depth and the
    /// rest a share of it, with no mid length, and each label centred over its major tick, standing on the row's top.
    /// A label cut by the ruler's ends shows its part inside, as production's did.
    fn paint_video_ticks(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, axis: &TimeAxis, shown: &ShownTicks, rect: Rect, body: Rect) {
        let ticks = &shown.ticks;
        let style = cx.style;
        let left = rect.left();
        let row = tick_row(body, style);
        let short = Rect::from_min_max(Pos2::new(row.left(), row.bottom() - row.height() * VIDEO_MINOR_SHARE), row.max);
        // Each length paints as a major tick across its own rect, so the minor ones take the share, not the fixed
        // minor length.
        let (majors, minors): (Vec<&TimeTick>, Vec<&TimeTick>) = ticks.iter().partition(|tick| matches!(tick.rank, TickRank::Major));
        let marks = |ticks: &[&TimeTick]| -> Vec<TickMark> {
            ticks.iter().map(|tick| TickMark::new(axis.x_of(tick.at, left) - left, TickRank::Major)).collect()
        };
        let painter = ui.content_painter(cx);
        painter.ticks(row, TickEdge::Bottom, RulerFace::Edge, &marks(&majors));
        painter.ticks(short, TickEdge::Bottom, RulerFace::Edge, &marks(&minors));
        let draw = ui.draw();
        draw.clipped(rect, |draw| {
            for (tick, text) in majors.iter().filter_map(|tick| tick.label.as_ref().map(|text| (tick, text))) {
                let layout = draw.layout(&label_run(cx, tick, text, &shown.phrases), f32::INFINITY);
                let size = layout.size();
                let at = Pos2::new(axis.x_of(tick.at, left) - size.x / 2.0, row.top() - size.y);
                if rect.intersects(Rect::from_min_size(at, size)) {
                    draw.galley(at, &layout);
                }
            }
        });
    }
}

/// The ruler's ticks of one pass and the times at which a phrase starts among them.
struct ShownTicks {
    ticks: Vec<TimeTick>,
    phrases: Vec<Tick>,
}

/// The run of a tick label: a major tick that starts a phrase in the phrase-start look, every other label in the ruler's label look.
fn label_run<'t>(cx: &Cx<'_, TimelineRuler<'_>>, tick: &TimeTick, text: &'t str, phrases: &[Tick]) -> TextRun<'t> {
    let starts = matches!(tick.rank, TickRank::Major) && phrases.contains(&tick.at);
    let look = if starts { &cx.style.phrase_label } else { &cx.style.label };
    TextRun::new(text).look(look).color(cx.resolve(&look.color))
}

/// The playhead's head. With `pentagon` (the monitor look, and [`TimelineLook::Video`]) a pentagon, square above its point, that stands on the bottom edge
/// of `rect`, on the tick row, so it leaves the markers and the tick labels clear; nothing rises above it, and the
/// playhead's line runs down from its point, through the lanes the view draws below. Under the standard look a
/// triangle hanging from the top edge over a line through the ruler.
///
/// Returns the pentagon head when it reaches past either end of `rect`, so the view draws it whole.
fn paint_head(ui: &PaintUi<'_>, cx: &Cx<'_, TimelineRuler<'_>>, axis: &TimeAxis, shown: Tick, rect: Rect, pentagon: bool) -> Option<RulerHead> {
    let style = cx.style;
    let draw = ui.draw();
    let x = axis.x_of(shown, rect.left());
    if !pentagon {
        // The standard head: a line through the ruler under a triangle hanging from its top edge.
        draw.stroke(&PaintShape::Path(vec![Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())]), StrokeWidth::Thin, style.head);
        let half = style.head_side / 2.0;
        let point = rect.top() + style.head_side;
        draw.fill(&PaintShape::Polygon(vec![Pos2::new(x - half, rect.top()), Pos2::new(x + half, rect.top()), Pos2::new(x, point)]), style.head);
        return None;
    }
    let half = style.head_width / 2.0;
    let tip = rect.bottom();
    let top = (tip - style.head_height).max(rect.top());
    // The point's sides run at 45 degrees, so the shoulders stand half the head's width above it.
    let shoulder = (tip - half).max(top);
    let head =
        vec![Pos2::new(x - half, top), Pos2::new(x + half, top), Pos2::new(x + half, shoulder), Pos2::new(x, tip), Pos2::new(x - half, shoulder)];
    let overhangs = x - half < rect.left() || x + half > rect.right();
    draw.fill(&PaintShape::Polygon(head.clone()), style.head);
    (overhangs && x >= rect.left() - half && x <= rect.right() + half).then_some(RulerHead { shape: head, color: style.head })
}

/// A curly brace over `band`'s height with its waist on `x`, its arms reaching `depth` toward `inward` (1 is right).
fn brace(x: f32, inward: f32, band: Rect, depth: f32) -> Vec<Pos2> {
    let (top, bottom, mid) = (band.top(), band.bottom(), band.center().y);
    let bend = (depth / 2.0).min(band.height() / 4.0);
    let at = |share: f32, y: f32| Pos2::new(x + inward * share * depth, y);
    vec![at(1.0, top), at(0.5, top + bend), at(0.5, mid - bend), at(0.0, mid), at(0.5, mid + bend), at(0.5, bottom - bend), at(1.0, bottom)]
}

/// A monitor ruler's In/Out band: under a band-high top row, down to the ticks along the bottom edge.
fn monitor_band(rect: Rect, style: &TimelineRulerStyle) -> Rect {
    Rect::from_min_max(Pos2::new(rect.left(), (rect.top() + style.band).min(rect.bottom())), rect.max)
}

/// How far from a target, in time, a dragged time still snaps to it.
fn snap_reach(style: &TimelineRulerStyle, axis: &TimeAxis) -> Tick {
    Tick::from_seconds_f64(f64::from(style.reach) / axis.view.points_per_second.max(f64::EPSILON))
}

/// The nearest of `targets` within `tolerance` of `t`.
fn nearest(targets: &[Tick], t: Tick, tolerance: Tick) -> Option<Tick> {
    targets.iter().copied().filter(|c| (*c - t).abs() <= tolerance).min_by_key(|c| (*c - t).abs())
}

/// The time of the horizontal position `x` in a ruler whose left edge is `left`, not before the start.
fn time_at(axis: &TimeAxis, x: f32, left: f32) -> Tick {
    axis.tick_at(x, left).max(Tick::ZERO)
}

/// The centre of a bracket's tag and the top of its stem.
fn bracket_points(axis: &TimeAxis, rect: Rect, style: &TimelineRulerStyle, sizes: &TypeTokens, bracket: Bracket) -> (Pos2, Pos2) {
    let at = if bracket.is_in { bracket.time } else { bracket.time + axis.frame() };
    let x = axis.x_of(at, rect.left());
    let (_, body, _) = rows(rect, style, sizes);
    let marks = mark_row(body, style, sizes);
    let top = if bracket.audio { marks.bottom() - style.bracket_height } else { marks.top() };
    let arm = style.bracket_height * SPLIT_ARM_SHARE * if bracket.is_in { 1.0 } else { -1.0 };
    (Pos2::new(x + SPLIT_TAG_ARMS * arm, top + style.bracket_height / 2.0), Pos2::new(x, top))
}

impl Component for TimelineRuler<'_> {
    const ROLE: Role = Role::SLIDER;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Neither).with_moves();
    type Style = TimelineRulerStyle;
    type Output = TimelineRulerResponse;

    fn style(cx: &StyleCx<'_>, _: TimelineRulerStyleKey) -> TimelineRulerStyle {
        let c = &cx.tokens.color;
        let handle = cx.tokens.size.handle.sm;
        let video = cx.env::<TimelineLook>() == TimelineLook::Video;
        TimelineRulerStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            fill: cx.color(c.surface.chrome),
            shade: cx.color(c.state.selected),
            // a video editor's work-area bar is a quiet grey with brighter ends (its dim text over its text)
            bar: cx.color(if video { c.text.faint } else { c.text.muted }),
            cap: cx.color(if video { c.text.normal } else { c.accent.indicator }),
            loop_fill: cx.color(c.accent.soft),
            bracket: cx.color(c.text.muted),
            head: super::view::playhead_color(cx),
            rendered: cx.color(c.data.green),
            real_time: cx.color(c.data.yellow),
            needs_render: cx.color(c.data.red),
            on_disk: cx.color(c.data.blue),
            label: TextLook::new(LABEL_ROLE, Stateful::new(cx.color(c.text.muted))),
            phrase_label: TextLook::new(PHRASE_ROLE, Stateful::new(cx.color(c.text.normal))),
            // a video editor's tick body is the label line over the ticks, and its render bar thinner
            body: if video { cx.tokens.typography.get(LABEL_ROLE).line_height + cx.tokens.size.handle.md } else { body_height(cx.tokens) },
            band: handle,
            own_band: handle,
            render: if video { cx.tokens.stroke.thick } else { cx.tokens.stroke.heavy },
            head_width: cx.tokens.size.icon.glyph_sm,
            head_height: cx.tokens.size.icon.sm,
            head_side: handle,
            cap_width: cx.tokens.stroke.thick,
            grab: cx.tokens.size.hit.target,
            pad: cx.tokens.space.gap.tight,
            // a video editor's scrub snaps within the clips' snap reach, as a click's slop is too short to find a cut
            reach: if video { cx.tokens.size.hit.target } else { cx.tokens.size.hit.slop },
            line: cx.tokens.typography.get(LABEL_ROLE).line_height,
            music: label_line(cx.tokens),
            bracket_height: handle,
            markers: match cx.env::<MarkerPlacement>() {
                MarkerPlacement::Beside => 0.0,
                MarkerPlacement::InRuler => {
                    let strip = MarkerStrip::new(Label::default(), &[]);
                    let strip = cx.adjusted_style(MarkerStrip::style(cx, strip.style_key()));
                    let padding = strip.metrics.padding;
                    (strip.height + (padding.top + padding.bottom)).max(strip.metrics.min_size.y)
                }
            },
            // the bar's top edge: as thick as its caps
            marker_reach: cx.tokens.stroke.thick,
            label_gap: if video { VIDEO_LABEL_GAP_LINES } else { LABEL_GAP_LINES },
            // a video editor's ruler stands on its lanes under the timecode's room: an empty row a marker strip high
            // over its flags, and their small inset
            marker_inset: cx.tokens.size.icon.sm + cx.tokens.stroke.thick,
            tick_depth: cx.tokens.size.icon.glyph_sm,
            tick_gap: cx.tokens.stroke.thin,
            video,
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let rows = match self.look {
            RulerLook::Timeline => cx.style.height(&cx.tokens.typography),
            RulerLook::Monitor => cx.style.band + cx.style.line,
            RulerLook::Lane => cx.style.label_row(&cx.tokens.typography) + cx.style.band,
            RulerLook::Music => cx.style.music.max(cx.style.grown_label(&cx.tokens.typography)),
        };
        // The soft edge of the triangle's point reaches about a line's width past it.
        let head = if self.shows_triangle(cx.style) { grown(cx.style.head_side, cx.tokens.size.handle.sm) } else { 0.0 };
        let head = if head > 0.0 { head + cx.tokens.stroke.thin } else { 0.0 };
        Vec2::new(0.0, rows.max(head) + self.rows_top(cx.style))
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::WHEEL_ZOOMS_VIEW
    }

    fn bind(&mut self) -> Option<BindMut<'_, Tick>> {
        Some(self.playhead.reborrow())
    }

    /// The scrub strip under the work-area, render and split parts, which sit above it at handle priority; with the
    /// monitor look, under the In/Out parts and the playhead's head above them.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        // The whole ruler after the view's start-edge inset scrubs, the marker row too; the other parts stand in the rows
        // under it.
        let whole = axis.time_rect(rect);
        let rect = under_markers(whole, self.rows_top(cx.style));
        let (band, _, strip) = rows(rect, cx.style, &cx.tokens.typography);
        let handle = HitPriority::new(HitLevel::Handle, 0);
        let (left, grab) = (rect.left(), cx.style.grab);
        cx.part(SCRUB, whole)
            .sense(Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK)
            .value_part()
            .pointer_only("the arrow keys step the playhead");
        if self.look == RulerLook::Monitor {
            if !self.in_out_fixed {
                self.in_out_parts(rect, &axis, cx);
            }
            return;
        }
        if matches!(self.look, RulerLook::Lane | RulerLook::Music) {
            return;
        }
        if let Some(area) = self.work_area.filter(|area| !area.is_empty()) {
            let (x0, x1) = (axis.x_of(area.start, left), axis.x_of(area.end(), left));
            let bar = Rect::from_min_max(Pos2::new(x0, band.top()), Pos2::new(x1, band.bottom())).intersect(rect);
            let reason = "the Work Area In and Out point commands set it";
            if bar.width() > 0.0 {
                let part = cx
                    .part(WORK_BAR, bar)
                    .sense(Sense::DRAG | Sense::CLICK | Sense::HOLD_DRAGS | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK)
                    .priority(handle)
                    .cursor(CursorIcon::Grab)
                    .pointer_only(reason);
                if let Some(tooltip) = &self.work_area_tooltip {
                    part.tooltip(tooltip.clone());
                }
            }
            for (key, x) in [(WORK_START, x0), (WORK_END, x1)] {
                let zone = Rect::from_min_max(Pos2::new(x - grab / 2.0, band.top()), Pos2::new(x + grab / 2.0, band.bottom())).intersect(rect);
                if zone.width() > 0.0 {
                    let part = cx
                        .part(key, zone)
                        .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                        .priority(HitPriority::new(HitLevel::Handle, 1))
                        .cursor(CursorIcon::ResizeHorizontal)
                        .pointer_only(reason);
                    if let Some(tooltip) = &self.work_area_tooltip {
                        part.tooltip(tooltip.clone());
                    }
                }
            }
        }
        for (at, span) in self.render_bar.iter().enumerate().filter(|(_, span)| !span.range.is_empty() && !span.tooltip.is_empty()) {
            let bar = Rect::from_min_max(
                Pos2::new(axis.x_of(span.range.start, left), strip.top()),
                Pos2::new(axis.x_of(span.range.end(), left), strip.bottom()),
            )
            .intersect(rect);
            if bar.width() > 0.0 {
                cx.part(RENDER.at(at as u64), bar).sense(Sense::HOVER).priority(handle).tooltip(Label::from(span.tooltip.clone()));
            }
        }
        for (at, bracket) in self.split_marks.listed().into_iter().enumerate() {
            let Some(bracket) = bracket else { continue };
            let (centre, _) = bracket_points(&axis, rect, cx.style, &cx.tokens.typography, bracket);
            let spot = Rect::from_center_size(
                centre,
                Vec2::new(cx.style.bracket_height * SPLIT_ARM_SHARE * (SPLIT_TAG_ARMS + 1.0), cx.style.bracket_height),
            )
            .intersect(rect);
            cx.part(SPLIT.at(at as u64), spot).sense(Sense::HOVER).priority(handle);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let rect = axis.time_rect(cx.rect);
        let left = rect.left();
        let playhead = cx.value().copied().unwrap_or(Tick::ZERO);
        let rate = axis.format.rate;
        // The ranges are the app's edits beside the playhead: a read-only or disabled ruler reports none.
        let live = cx.resolved.enabled && !cx.resolved.read_only;
        // A press on the strip with a sweep's mods sweeps its span and does not scrub.
        let sweeping = self.sweep(cx, &axis, live);
        self.scrub(cx, &axis, playhead, sweeping);
        // A context request on the strip or the work-area bar asks for the ruler's menu: at the time under a secondary
        // click, else at the playhead.
        for key in [SCRUB, WORK_BAR] {
            if let Some((pos, pointer)) = cx.part_context_menu(key) {
                self.context = Some(if pointer { time_at(&axis, pos.x, left) } else { playhead });
            }
        }

        // The work area: the bar moves, an end resizes.
        if let Some(area) = self.work_area.filter(|_| live) {
            for (grab, key) in [(RangeGrab::Move, WORK_BAR), (RangeGrab::Start, WORK_START), (RangeGrab::End, WORK_END)] {
                if cx.part_if_declared(key).is_none() {
                    continue;
                }
                // The second press of a double click sets the visible span; its drag does nothing.
                let press = cx.part(key).press;
                if grab == RangeGrab::Move
                    && press.phase.start().is_some_and(|start| start.button == PointerButton::Primary)
                    && press.double_pressed()
                {
                    self.work = Some(DragEvent::Set(axis.visible));
                    continue;
                }
                if let Some((_, event)) = self.range_drag(cx, key, grab, area, &axis, Moving::WorkArea) {
                    self.work = Some(event);
                }
            }
        }

        // The monitor's In/Out: an end moves its mark, the band moves both; a click on the band scrubs there.
        let in_out_live = live && self.look == RulerLook::Monitor && self.marked(&axis).is_some();
        if let Some(range) = self.marked(&axis).filter(|_| in_out_live) {
            for (grab, key) in [(RangeGrab::Move, IN_OUT_BAND), (RangeGrab::Start, IN_END), (RangeGrab::End, OUT_END)] {
                // A disappearing part may still receive the release of a captured press.
                if (grab == RangeGrab::Move && !self.in_out_body_movable) || cx.part_if_declared(key).is_none() {
                    continue;
                }
                if let PressPhase::Release { start, pos, click: true, .. } = cx.part(key).press.phase
                    && start.button == PointerButton::Primary
                    && grab == RangeGrab::Move
                {
                    cx.set(rate.snap_nearest(time_at(&axis, pos.x, left)));
                }
                if let Some((held, event)) = self.range_drag(cx, key, grab, range, &axis, Moving::InOut) {
                    self.in_out_drag = Some(in_out_event(held, event));
                }
            }
        }
        self.cancel_disabled_holds(cx, live, in_out_live);
        self.run_set_value(cx, &axis, live, in_out_live);
        // The keys: a frame (Shift: five) either way, or the start or the end.
        if cx.gesture().is_none() {
            Self::step_keys(cx, &axis);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let shape = |rect: Rect| PaintShape::Rect(rect, CornerRadius::ZERO);
        // The fill runs under the view's start-edge inset too; the time runs after it.
        draw.fill(&shape(cx.rect), style.fill);
        let Some(axis) = time_axis(&cx.env) else { return };
        let rect = under_markers(axis.time_rect(cx.rect), self.rows_top(style));
        let sizes = cx.env.type_sizes();
        let (band, body, strip) = rows(rect, style, sizes);
        // A lane header is all tick body: it has no work band or render bar.
        let (lane, body) = if self.look == RulerLook::Lane { (true, rect) } else { (false, body) };
        if !(axis.view.points_per_second > 0.0 && axis.view.points_per_second.is_finite() && rect.width() > 0.0) {
            return;
        }
        let left = rect.left();
        let shown = cx.value().copied().unwrap_or(Tick::ZERO);
        // A video editor's timeline ruler stands its labels over a short tick row; an inspector's lane header keeps the
        // labels beside their ticks over the whole tick body, as its small ruler always did.
        let video_rows = style.video && self.look == RulerLook::Timeline;

        if self.look == RulerLook::Monitor {
            self.paint_monitor(ui, cx, &axis, rect);
            // A monitor's head is the pentagon in every look: its scrub part is that shape.
            let _ = paint_head(ui, cx, &axis, shown, rect, true);
            return;
        }
        if self.look == RulerLook::Music {
            self.paint_music(ui, cx, &axis, rect);
            if !self.hide_playhead {
                let _ = paint_head(ui, cx, &axis, shown, rect, false);
            }
            return;
        }
        let color = cx.resolve(&style.label.color);
        if let Some(range) = self.marked(&axis) {
            // A video editor's range shades the tick row under the labels, not the labels; the standard one the whole
            // tick body.
            let shaded = if video_rows { tick_row(body, style) } else { body };
            let span =
                Rect::from_min_max(Pos2::new(axis.x_of(range.start, left), shaded.top()), Pos2::new(axis.x_of(range.end(), left), shaded.bottom()))
                    .intersect(rect);
            draw.fill(&shape(span), style.shade);
        }
        for span in self.render_bar.iter().filter(|span| !lane && !span.range.is_empty()) {
            let fill = match span.state {
                RenderBarState::Rendered => style.rendered,
                RenderBarState::RealTime => style.real_time,
                RenderBarState::NeedsRender => style.needs_render,
                RenderBarState::OnDisk => style.on_disk,
            };
            let bar = Rect::from_min_max(
                Pos2::new(axis.x_of(span.range.start, left), strip.top()),
                Pos2::new(axis.x_of(span.range.end(), left), strip.bottom()),
            )
            .intersect(rect);
            draw.fill(&shape(bar), fill);
        }
        if let Some(area) = self.shown_work_area().filter(|area| !lane && !area.is_empty()) {
            let bar = Rect::from_min_max(Pos2::new(axis.x_of(area.start, left), band.top()), Pos2::new(axis.x_of(area.end(), left), band.bottom()));
            draw.fill(&shape(bar.intersect(rect)), style.bar);
            for x in [bar.left(), bar.right()] {
                let cap = Rect::from_center_size(Pos2::new(x, bar.center().y), Vec2::new(style.cap_width, bar.height())).intersect(rect);
                draw.fill(&shape(cap), style.cap);
            }
        }

        let shown_ticks = self.ticks(cx, &axis);
        if video_rows {
            self.paint_video_ticks(ui, cx, &axis, &shown_ticks, rect, body);
        } else {
            let marks: Vec<TickMark> = shown_ticks.ticks.iter().map(|tick| TickMark::new(axis.x_of(tick.at, left) - left, tick.rank)).collect();
            ui.content_painter(cx).ticks(body, TickEdge::Bottom, RulerFace::Edge, &marks);
        }
        for (tick, text) in shown_ticks.ticks.iter().filter(|_| !video_rows).filter_map(|tick| tick.label.as_ref().map(|text| (tick, text))) {
            let run = label_run(cx, tick, text, &shown_ticks.phrases);
            let layout = draw.layout(&run, f32::INFINITY);
            let at = Pos2::new(axis.x_of(tick.at, left) + style.pad, body.top());
            let text_rect = Rect::from_min_size(at, layout.size());
            if body.intersects(text_rect) && rect.contains_rect(text_rect) {
                draw.galley(at, &layout);
            }
        }

        let words = cx.words::<TimelineRulerWords>();
        let split_row = mark_row(body, style, sizes);
        for bracket in self.split_marks.listed().into_iter().flatten().filter(|_| !lane) {
            let (centre, top) = bracket_points(&axis, rect, style, sizes, bracket);
            let arm = style.bracket_height * SPLIT_ARM_SHARE * if bracket.is_in { 1.0 } else { -1.0 };
            draw.stroke(&PaintShape::Path(vec![top, Pos2::new(top.x, top.y + style.bracket_height)]), StrokeWidth::Medium, style.bracket);
            draw.stroke(&PaintShape::Path(vec![top, Pos2::new(top.x + arm, top.y)]), StrokeWidth::Medium, style.bracket);
            let tag = if bracket.audio { words.audio_tag.as_str() } else { words.video_tag.as_str() };
            let layout = draw.layout(&TextRun::new(tag).look(&style.label).color(color), f32::INFINITY);
            // The tag sits beside its arm, kept inside the mark row: it is taller than the bracket.
            let at = centre - layout.size() / 2.0;
            let at = Pos2::new(at.x, at.y.min(split_row.bottom() - layout.size().y).max(split_row.top()));
            draw.galley(at, &layout);
        }

        // The timeline's video look hands a head that reaches past the ruler's ends to the view, to draw whole.
        if !self.hide_playhead {
            self.overhang = paint_head(ui, cx, &axis, shown, rect, style.video).filter(|_| self.look == RulerLook::Timeline);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else {
            // No time axis around the ruler: it reads nothing, but its slider still has a range.
            access.numeric(Numeric::empty(0.0..=0.0).settable(false));
            return;
        };
        let shown = cx.value().copied().unwrap_or(Tick::ZERO);
        let playhead = Numeric::new(shown.seconds(), 0.0..=axis.end.max(Tick::ZERO).seconds()).text(format_time(shown, &axis.format));
        // The head is a pointer target of the ruler's own slider: a node only when the host names it.
        if let Some(key) = &self.playhead_key
            && cx.part_if_declared(HEAD).is_some()
        {
            let node = access.node(HEAD, Role::SLIDER);
            node.name = Name::Text(cx.resolved.label.to_owned());
            if cx.resolved.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.numeric = Some(playhead.clone());
            node.full_key(key.clone());
        }
        access.numeric(playhead);
        let words = cx.words::<TimelineRulerWords>();
        if let Some(area) = self.work_area.filter(|area| !area.is_empty() && self.look == RulerLook::Timeline) {
            let at = |t: Tick| format_time(t, &axis.format);
            let end = axis.end.max(Tick::ZERO).seconds();
            let (start, stop) = (area.start.seconds(), area.end().seconds());
            // The bar slides as a whole, so its position runs up to the latest start that keeps it inside the sequence.
            let latest = (axis.end.max(Tick::ZERO) - area.duration).max(area.start).seconds();
            let parts = [
                (WORK_BAR, &words.work_area, start, latest, format!("{} \u{2013} {}", at(area.start), at(area.end()))),
                (WORK_START, &words.work_area_start, start, end.max(start), at(area.start)),
                (WORK_END, &words.work_area_end, stop, end.max(stop), at(area.end())),
            ];
            for (part, name, value, highest, text) in parts {
                let node = access.node(part, Role::SLIDER);
                let suffix = if part == WORK_BAR {
                    "workBar"
                } else if part == WORK_START {
                    "workStart"
                } else {
                    "workEnd"
                };
                node.automation_key(suffix);
                if part == WORK_BAR
                    && let Some(key) = &self.work_area_key
                {
                    node.full_key(key.clone());
                }
                node.name = Name::Text(name.as_str().to_owned());
                if cx.resolved.read_only {
                    node.flags |= Flags::READ_ONLY;
                }
                node.numeric = Some(Numeric::new(value, 0.0..=highest).text(text));
            }
        }
        // Fixed marks have no parts: the ruler's own slider is all a fixed range offers.
        if self.look == RulerLook::Monitor
            && !self.in_out_fixed
            && let Some(range) = self.marked(&axis)
        {
            let at = |t: Tick| format_time(t, &axis.format);
            let end = axis.end.max(Tick::ZERO).seconds();
            let (start, stop) = (range.start.seconds(), range.end().seconds());
            let latest = (axis.end.max(Tick::ZERO) - range.duration).max(range.start).seconds();
            // The Out mark names its own frame; the range ends after it.
            let out_text = at(self.in_out.1.unwrap_or(range.end()));
            let parts = [
                (IN_OUT_BAND, &words.in_out_range, start, latest, format!("{} \u{2013} {out_text}", at(range.start))),
                (IN_END, &words.in_point, start, end.max(start), at(range.start)),
                (OUT_END, &words.out_point, stop, end.max(stop), out_text.clone()),
            ];
            for (part, name, value, highest, text) in parts.into_iter().filter(|part| self.offers_in_out(part.0)) {
                let node = access.node(part, Role::SLIDER);
                let suffix = if part == IN_OUT_BAND {
                    "inOutBand"
                } else if part == IN_END {
                    "inEnd"
                } else {
                    "outEnd"
                };
                node.automation_key(suffix);
                let whole = match &self.range_keys {
                    Some((start, _)) if part == IN_END => Some(start),
                    Some((_, end)) if part == OUT_END => Some(end),
                    _ if part == IN_OUT_BAND => self.range_body_key.as_ref(),
                    _ => None,
                };
                if let Some(key) = whole {
                    node.full_key(key.clone());
                }
                node.name = Name::Text(name.as_str().to_owned());
                if cx.resolved.read_only {
                    node.flags |= Flags::READ_ONLY;
                }
                node.numeric = Some(Numeric::new(value, 0.0..=highest).text(text));
            }
        }
        let names = [&words.split_video_in, &words.split_video_out, &words.split_audio_in, &words.split_audio_out];
        for (at, name) in names.into_iter().enumerate() {
            if self.look == RulerLook::Timeline && self.split_marks.listed()[at].is_some() {
                access.node(SPLIT.at(at as u64), Role::LABEL).name = Name::Text(name.as_str().to_owned());
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TimelineRulerResponse {
        let row = self.marker_row(cx.style);
        let markers = (row > 0.0).then(|| {
            let rect = time_axis(&cx.env).map_or(cx.rect, |axis| axis.time_rect(cx.rect));
            // The markers reach over the work-area bar's top edge and no further: under the timeline look the bar shares
            // the bottom of their row, and the rest of it is the bar's.
            // Under `TimelineLook::Video` the flags fill their row, under the inset, and end over the bar.
            let (top, bottom) = if self.look == RulerLook::Timeline && cx.style.video {
                (cx.style.marker_inset, self.rows_top(cx.style))
            } else {
                (0.0, self.rows_top(cx.style) + cx.style.marker_reach)
            };
            Rect::from_min_max(
                Pos2::new(rect.left(), (rect.top() + top).min(rect.bottom())),
                Pos2::new(rect.right(), (rect.top() + bottom).min(rect.bottom())),
            )
        });
        TimelineRulerResponse {
            markers,
            playhead: cx.edit_response(),
            work_area: self.work,
            snapped_at: self.snapped,
            context: self.context,
            in_out: self.in_out_drag,
            head: self.overhang,
            sweep_click: self.sweep_click,
        }
    }
}

/// What the ruler did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TimelineRulerResponse {
    /// The playhead: a scrub's gesture or a key's `Set`.
    pub playhead: EditResponse<Tick>,
    /// The work-area drag, one event per pass: its gesture, or the visible span a double click sets.
    pub work_area: Option<DragEvent<TimeRange>>,
    /// Where scrubbing snapped this pass (for a snap line across the tracks).
    pub snapped_at: Option<Tick>,
    /// The time under a secondary click, for a context menu.
    pub context: Option<Tick>,
    /// The drag of the In/Out band or one of its ends, with the [`RulerLook::Monitor`] look.
    pub in_out: Option<DragEvent<InOutDrag>>,
    /// Under [`MarkerPlacement::InRuler`], where the marker strip goes: the ruler's marker row, reaching over the top
    /// edge of the rows under it; `None` beside, and for the lane look.
    pub markers: Option<Rect>,
    /// Under `TimelineLook::Video`, the playhead's head where it reaches past the ruler's ends, for the view to draw
    /// whole ([`Overlay::head`](super::view::Overlay::head)).
    pub head: Option<RulerHead>,
    /// A click with one of the [`sweeps`](TimelineRuler::sweeps) modifiers: the span it sets and where the click was.
    pub sweep_click: Option<(RulerSpan, Tick)>,
}

/// How a [`TimelineRuler`] looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RulerLook {
    /// The timeline's ruler.
    #[default]
    Timeline,
    /// A monitor's: ticks without labels, no work, render or split rows, the In/Out band with brace ends.
    Monitor,
    /// An inspector's lane header (over keyframe lanes): the label line over a tick row as tall as the work band, with
    /// no work, render or split rows; In and Out shade it as the timeline's does.
    Lane,
    /// A music editor's (a playlist's, a piano roll's): one row of bar numbers, one for each bar while they fit, with
    /// no ticks and no work, render or split rows. The work area (the loop region) shades the whole row in the soft
    /// accent between accent ends, and In and Out shade it as the timeline's does; neither has a drag part here, as
    /// the [`sweeps`](TimelineRuler::sweeps) set them. Pair it with [`TimelineView::bands`](super::TimelineView::bands)
    /// to carry the same spans down the lanes.
    Music,
}

/// What an In/Out drag grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RangeGrab {
    /// The whole band.
    Move,
    /// The In end.
    Start,
    /// The Out end.
    End,
    /// A range swept out with a [`TimelineRuler::sweeps`] modifier, from where the press began.
    Sweep,
}

/// Which grid edge a [ruler sweep](TimelineRuler::sweeps) takes at each end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SweepSnap {
    /// The start of the cell under the pointer, as when scrubbing.
    #[default]
    CellStart,
    /// The closer edge of the cell, as when selecting a range of beats.
    Nearest,
}

/// The range a ruler sweep with a modifier sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RulerSpan {
    /// The work area.
    WorkArea,
    /// The In and Out marks.
    InOut,
}

/// An In/Out drag of a [`TimelineRuler`] with the [`RulerLook::Monitor`] look: what it grabbed and the range it gives.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InOutDrag {
    /// What the drag grabbed.
    pub grab: RangeGrab,
    /// The range the drag gives: it starts at In and ends after the Out frame, so Out is its end less one frame. An
    /// end drag of one mark moves only that bound.
    pub range: TimeRange,
}

impl Deref for TimelineRulerResponse {
    type Target = EditResponse<Tick>;

    fn deref(&self) -> &Self::Target {
        &self.playhead
    }
}

impl Outcome for TimelineRulerResponse {
    type Value = Tick;

    fn response(&self) -> &Response {
        &self.playhead.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.playhead.story_facts()
    }
}

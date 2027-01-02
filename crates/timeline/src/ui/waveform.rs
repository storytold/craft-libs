//! [`WaveformStrip`]: a monitor's min/max waveform inside a [`TimelineView`](super::TimelineView).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::nav::{LARGE_STEPS, STEP_SHARE, StepResult, ValueAxes, ValueSteps, step_value};
use craft_behavior::{
    Axis, CancelReason, CursorIcon, DragSegments, EditEvent, GestureId, Granularity, HitLevel, HitPriority, KeyRole, Metrics, Mixed, NavMove,
    PartKey, PointerButton, PressCancel, PressPhase, PressState, Sense, ValueDrag,
};
use craft_theme::Opacity;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{ContentPainterCx, Draw, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::Numeric;
use craft_ui::runtime::drag::DragPreview;
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, Flags, FocusLook, Stateful, States, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use super::clips::LineOwner;
use super::value_line::{ValueLine, ValueLineEdit, ValueLineLook};
use super::view::{TimeAxis, TimelineLook, playhead_color, time_axis};
use super::{DragEvent, marked_range};
use crate::model::ValueLineInfo;
use crate::time::TimeRange;

// Production's waveform occupies 45% of the height on each side of the centre.
const WAVE_HALF_HEIGHT: f32 = 0.45;
const BODY: PartKey = PartKey::new("body");
/// A grip: `GRIP.at(n)`, `n` its index in [`WaveformStrip::grips`].
const GRIP: PartKey = PartKey::new("grip");
/// The body ranks under the hosted envelope line (`Body, 3`) and its keys (`Handle, 0`).
const BODY_PRIORITY: HitPriority = HitPriority::new(HitLevel::Body, 0);
/// A grip ranks over the envelope's keys. Coincident grips share the rank and the stacking order, so the resolver's
/// nearest centre decides and, at one centre, the last registered: grips register in index order, so the later index
/// takes the press (`behavior/src/hit.rs` `resolve_mapped`). Grips 0 and 1 both at fraction 0.5, pressed there: one
/// rank, one distance, grip 1 registered last wins; grip 2 at 0.55 pressed at 0.56 is nearer than both and wins.
const GRIP_PRIORITY: HitPriority = HitPriority::new(HitLevel::Handle, 1);
/// Only a grip takes fine value moves and resets, leaving the playhead and envelope their own keys.
const GRIP_KEYS: KeyRole = KeyRole::new().moves(true).value(true).resettable(true);
type DragSource<'a> = Box<dyn for<'b, 'c> Fn(&'b mut Cx<'c, WaveformStrip<'a>>) + Send + Sync>;

use crate::time::Tick;

/// The waveform a [`WaveformStrip`] draws.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WaveData<'a> {
    /// Still being computed.
    Pending,
    /// No sound.
    Silent,
    /// Min and max per bucket.
    #[non_exhaustive]
    Buckets {
        /// The `(min, max)` of each bucket.
        pairs: &'a [(f32, f32)],
        /// The seconds a bucket covers.
        bucket: f64,
        /// The time of the first bucket.
        start: Tick,
    },
    /// Min and max per bucket, for each lane: the lanes stack down the strip, each the strip's height over the lane
    /// count, and each draws as [`Buckets`](WaveData::Buckets) does.
    #[non_exhaustive]
    Lanes {
        /// The `(min, max)` of each bucket, per lane.
        lanes: &'a [&'a [(f32, f32)]],
        /// The seconds a bucket covers.
        bucket: f64,
        /// The time of the first bucket.
        start: Tick,
    },
    /// Drawn by the host's [`painter`](WaveformStrip::painter), `lanes` rows of it; without a painter the lanes are
    /// empty.
    #[non_exhaustive]
    Painted {
        /// How many rows the painter draws.
        lanes: usize,
    },
}

/// The host's painter of a [`WaveData::Painted`] strip: it gets the painter's context, the lane and the lane's rect.
#[derive(Clone)]
pub struct WaveContent<'a>(Rc<PaintLane<'a>>);

/// Paints one lane: the painter's context, the lane and the lane's rect.
type PaintLane<'a> = dyn Fn(&ContentPainterCx<'_>, usize, Rect) + 'a;

impl<'a> WaveContent<'a> {
    /// A painter that draws each lane with `paint`.
    pub fn new(paint: impl Fn(&ContentPainterCx<'_>, usize, Rect) + 'a) -> Self {
        WaveContent(Rc::new(paint))
    }
}

/// What the pointer does on a [`WaveformStrip`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WaveTool {
    /// A press or horizontal drag scrubs the playhead; a vertical drag starts the drag source.
    #[default]
    Scrub,
    /// A click sets the cursor, a drag selects a range over every lane, a double click selects the whole extent.
    Select,
    /// A drag draws a stroke in the lane it began in.
    Draw,
    /// Presses go to the [`envelope`](WaveformStrip::envelope) line: a click off its keys adds a key there, and no click
    /// sets the cursor.
    Envelope,
    /// Display only: the body takes no press and has no Tab stop; grips still work.
    View,
}

/// The ink of a [`WaveformStrip`]'s waveform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WaveInk {
    /// A data mark (`data.green`), as a clip's or a browser's waveform.
    #[default]
    Data,
    /// The accent (`accent.indicator`), as a sample editor draws the one sound it edits.
    Accent,
}

/// A stroke drawn on a [`WaveformStrip`] with [`WaveTool::Draw`]: the lane it began in and its points.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WaveStroke {
    /// The lane the stroke is in, when the strip has lanes ([`WaveData::Lanes`] or [`WaveData::Painted`]).
    pub lane: Option<usize>,
    /// The stroke's points: time and level, −1 to 1 within the lane.
    pub points: Vec<(Tick, f32)>,
}

impl WaveStroke {
    /// A stroke in `lane` through `points`.
    pub fn new(lane: Option<usize>, points: Vec<(Tick, f32)>) -> Self {
        WaveStroke { lane, points }
    }
}

/// How a [`WaveRegion`] is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegionLook {
    /// A tinted band over the strip's height, its caption centred at its bottom.
    Band,
    /// Two crossed diagonals over the range, as a crossfade is drawn.
    Cross,
}

/// A range of a [`WaveformStrip`] drawn over its waveform.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WaveRegion {
    /// The time the region covers.
    pub range: TimeRange,
    /// How the region is drawn.
    pub look: RegionLook,
    /// The text drawn on a [`RegionLook::Band`], left out where it does not fit.
    pub caption: Option<Label>,
}

impl WaveRegion {
    /// A region over `range`, drawn as `look`, with no caption.
    pub fn new(range: TimeRange, look: RegionLook) -> Self {
        WaveRegion { range, look, caption: None }
    }

    /// The text drawn on the region.
    #[must_use]
    pub fn caption(mut self, caption: impl Into<Label>) -> Self {
        self.caption = Some(caption.into());
        self
    }
}

/// A grip over a [`WaveformStrip`]: a fraction of the data extent the user drags, drawn as a full-height line with a
/// cap.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WaveGrip {
    /// The grip's automation key.
    pub key: Arc<str>,
    /// The grip's accessible name and undo label.
    pub label: Label,
    /// The mark drawn at the foot of the grip's line.
    pub mark: Option<Label>,
    /// Whether the mark stands before the line, as the mark of a range's end reads into the range it closes; after
    /// it otherwise.
    pub mark_end: bool,
    /// Whether the grip is drawn in the accent.
    pub accent: bool,
    /// The value a double click or the Reset key restores.
    pub reset: f64,
    /// Whether Shift steps finely and the platform command modifier steps coarsely.
    pub shift_fine_arrows: bool,
}

impl WaveGrip {
    /// A grip keyed `key` named `label`, with no mark, not in the accent, reset to 0.
    pub fn new(key: impl Into<Arc<str>>, label: impl Into<Label>) -> Self {
        WaveGrip { key: key.into(), label: label.into(), mark: None, mark_end: false, accent: false, reset: 0.0, shift_fine_arrows: false }
    }

    /// The mark drawn at the foot of the line.
    #[must_use]
    pub fn mark(mut self, mark: impl Into<Label>) -> Self {
        self.mark = Some(mark.into());
        self
    }

    /// Whether the mark stands before the line.
    #[must_use]
    pub fn mark_end(mut self, end: bool) -> Self {
        self.mark_end = end;
        self
    }

    /// Whether the grip is drawn in the accent.
    #[must_use]
    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    /// The value a double click or the Reset key restores.
    #[must_use]
    pub fn reset(mut self, reset: f64) -> Self {
        self.reset = reset;
        self
    }

    /// Give Shift+Arrow the same fine step as Alt+Arrow and Ctrl+Arrow (Command on macOS) the coarse step.
    /// By default Shift steps coarsely. Dragging and accessibility actions are unchanged.
    #[must_use]
    pub fn shift_fine_arrows(mut self, enabled: bool) -> Self {
        self.shift_fine_arrows = enabled;
        self
    }
}

impl<'a> WaveData<'a> {
    /// Buckets of `pairs`, each `bucket` seconds from `start`.
    pub fn buckets(pairs: &'a [(f32, f32)], bucket: f64, start: Tick) -> Self {
        Self::Buckets { pairs, bucket, start }
    }

    /// Lanes of buckets, each lane's buckets `bucket` seconds from `start`.
    pub fn lanes(lanes: &'a [&'a [(f32, f32)]], bucket: f64, start: Tick) -> Self {
        Self::Lanes { lanes, bucket, start }
    }

    /// `lanes` rows drawn by the strip's [`painter`](WaveformStrip::painter).
    pub fn painted(lanes: usize) -> Self {
        Self::Painted { lanes }
    }
}

craft_ui::words! {
    /// The words of the waveform strip.
    #[non_exhaustive]
    pub struct WaveformWords {
        pending: "waveform.pending" = "Generating waveform…";
        silent: "waveform.silent" = "(no audio)";
    }
}

/// The style of a waveform strip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct WaveformStripStyle {
    /// The least size. The wave covers the whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The shade from the In point to the Out point, and a band region's tint: `state.selected`.
    pub shade: StyleColor,
    /// The selection's edges and the translucent wash between them: `accent.indicator`.
    pub selection_ink: StyleColor,
    /// The waveform: `data.green`, or `accent.indicator` under [`WaveInk::Accent`].
    pub wave: StyleColor,
    /// The playhead's line: `data.playhead`, or `line.focus` under [`TimelineLook::Video`].
    pub head: StyleColor,
    /// The centre line.
    pub centre: StyleColor,
    /// The room the centre line leaves on each side of a pending or silent strip's label.
    pub label_gap: f32,
    /// The label of a pending or silent strip, a region's caption and a grip's mark. The caption and the mark have inks of
    /// their own.
    pub text: TextLook,
    /// The cursor line, a region's caption and its crossed diagonals: `text.normal`.
    pub ink: StyleColor,
    /// The mark lines: `line.mark`.
    pub mark: StyleColor,
    /// A grip; hovered or pressed in the accent.
    pub grip: Stateful<StyleColor>,
    /// An accent grip ([`WaveGrip::accent`]).
    pub grip_accent: Stateful<StyleColor>,
    /// The width of a grip's press area, centred on its line: `size.hit.grab`.
    pub grip_width: f32,
    /// The side of a grip's cap.
    pub cap: f32,
    /// Between a grip's line and its mark.
    pub pad: f32,
    /// The hosted envelope line.
    #[style(closed = "a value line's look has no public fields; a `TokenAdjust` changes its colours and sizes")]
    lines: ValueLineLook,
}

/// What [`WaveformStrip`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct WaveformStripOutput {
    /// The strip's response; `response.drag_started()` says the drag source began.
    pub response: Response,
    /// The playhead a press or horizontal drag scrubbed.
    pub playhead: EditResponse<Tick>,
    /// The time a click in a tool other than scrub set the cursor to.
    pub cursor: Option<Tick>,
    /// The range a [`WaveTool::Select`] drag selects: `Set(None)` clears it on a click, `Set` of the whole extent on a
    /// double click.
    pub selection: Option<DragEvent<Option<TimeRange>>>,
    /// The stroke a [`WaveTool::Draw`] drag draws; each `Update` carries the whole stroke so far, the host applies the
    /// `Commit`.
    pub stroke: Option<DragEvent<WaveStroke>>,
    /// An edit of the [`envelope`](WaveformStrip::envelope) line.
    pub envelope: Option<EditEvent<ValueLineEdit>>,
    /// A secondary click on an envelope key: its time, the rect of its glyph, and the pointer, so a menu opens at the
    /// pointer.
    pub envelope_context: Option<(Tick, Rect, Option<Pos2>)>,
    /// The grips the user moved, by index into the [`grips`](WaveformStrip::grips), each with its edit.
    pub grips: Vec<(usize, EditEvent<f64>)>,
}

impl Outcome for WaveformStripOutput {
    type Value = Tick;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        // A grip's drag or reset writes the grips' binding, not the playhead: its edits are the strip's as well.
        let mut facts = self.playhead.story_facts();
        facts.edits.extend(self.grips.iter().filter_map(|(_, event)| craft_ui::testing::EditKind::of(event)));
        facts
    }
}

/// What a pass of the strip reports, gathered in `update` for `finish`.
#[derive(Default)]
struct StripEvents {
    cursor: Option<Tick>,
    selection: Option<DragEvent<Option<TimeRange>>>,
    stroke: Option<DragEvent<WaveStroke>>,
    envelope: Option<EditEvent<ValueLineEdit>>,
    envelope_context: Option<(Tick, Rect, Option<Pos2>)>,
    grips: Vec<(usize, EditEvent<f64>)>,
    grip_focused: bool,
}

/// A Select drag under way, in the press slot: the time the press began at, fixed across a zoom, and the range the
/// drag reached.
#[derive(Clone, Debug, Default)]
struct SelectDrag {
    anchor: Tick,
    now: Option<TimeRange>,
}

/// A Draw stroke under way, in the press slot: the lane fixed at the press and the stroke so far, in times and
/// levels, so a zoom during the stroke keeps its points.
#[derive(Clone, Debug, Default)]
struct StrokeDrag {
    lane: usize,
    stroke: Option<WaveStroke>,
}

/// A grip drag under way, in the press slot: the grip, its gesture, the value it began from and the value it reached.
#[derive(Clone, Debug, Default)]
struct GripDrag {
    index: usize,
    id: GestureId,
    rest: f64,
    now: f64,
    segments: DragSegments,
}

/// Min and max columns per device column, in one lane or stacked lanes, with regions, the In/Out shade, a selection,
/// a cursor, marks, an envelope line, grips and the playhead.
///
/// - [`WaveTool::Scrub`]: a press or horizontal drag scrubs; a vertical drag past the slop starts the drag source once.
/// - [`WaveTool::Select`]: a click reports the cursor and clears the selection, a drag sweeps a range over every lane,
///   a double click selects the whole data extent. A click with no drag selects nothing.
/// - [`WaveTool::Draw`]: a drag strokes the lane the press was in; a click with no drag draws nothing.
/// - [`WaveTool::Envelope`]: the hosted line takes the presses, and a click off its keys adds a key at the click's
///   frame and height (production's envelope click); no click reports the cursor.
/// - [`WaveTool::View`]: the body takes no press.
/// - A grip follows the pointer. Holding Alt scales subsequent travel to a tenth. Escape cancels the drag.
///   The arrows step a hundredth of the extent, a thousandth with Alt and a tenth with Shift by default
///   (see [`WaveGrip::shift_fine_arrows()`]). Home and End move
///   to the limits. Delete or a double click restores the grip's `reset`. A single click moves nothing.
///
/// The phases come from the press, one per pass: a frame's second pass gets no new input, so it reports no new press,
/// release or key, and a drag reports an `Update` only when its value changes, so a resting drag reports nothing.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct WaveformStrip<'a> {
    #[common]
    common: Common,
    data: WaveData<'a>,
    /// Mark In and Mark Out. Each names a frame, and both frames are in the marked span, so the span ends one frame
    /// after the Out mark, at the axis's frame rate: pass the Out mark itself, not the span's end. The span is shaded;
    /// with one mark set it runs from the start or to the end.
    #[prop]
    in_out: (Option<Tick>, Option<Tick>),
    /// The playhead the strip scrubs.
    #[prop]
    playhead: Bind<'a, Tick>,
    source: Option<DragSource<'a>>,
    /// The host's painter of a [`WaveData::Painted`] strip, called once per lane.
    #[prop]
    painter: Option<WaveContent<'a>>,
    /// What the pointer does.
    #[prop]
    tool: WaveTool,
    /// The waveform's ink.
    #[style_key]
    #[prop]
    ink: WaveInk,
    /// The selected range, drawn as a band over every lane.
    #[prop]
    selection: Option<TimeRange>,
    /// The cursor time, drawn as a line.
    #[prop]
    cursor: Option<Tick>,
    /// Marks drawn as lines at times, such as slice starts.
    #[prop]
    marks: &'a [Tick],
    /// The envelope line drawn over all lanes and edited under [`WaveTool::Envelope`].
    #[prop]
    envelope: Option<ValueLineInfo<'a>>,
    /// Whether the waveform is drawn end to start.
    #[prop]
    reversed: bool,
    /// Ranges drawn over the waveform, after it and before the In/Out shade.
    #[prop]
    regions: &'a [WaveRegion],
    /// The grips over the strip.
    grips: &'a [WaveGrip],
    /// The values of the grips, by index: fractions 0 to 1 of the data extent.
    grip_values: Option<Bind<'a, Vec<f64>>>,
    events: StripEvents,
}

impl<'a> WaveformStrip<'a> {
    /// A strip named `label` of `data`.
    pub fn new(label: impl Into<Label>, data: WaveData<'a>) -> Self {
        Self {
            common: Common::new(),
            data,
            in_out: (None, None),
            playhead: Bind::kept(),
            source: None,
            painter: None,
            tool: WaveTool::Scrub,
            ink: WaveInk::Data,
            selection: None,
            cursor: None,
            marks: &[],
            envelope: None,
            reversed: false,
            regions: &[],
            grips: &[],
            grip_values: None,
            events: StripEvents::default(),
        }
        .label(label)
        .ltr_axis()
    }

    /// The grips over the strip, with the `values` they edit: one fraction 0 to 1 of the data extent per grip. A grip
    /// with no value is not shown.
    #[must_use]
    pub fn grips(mut self, grips: &'a [WaveGrip], values: Bind<'a, Vec<f64>>) -> Self {
        self.grips = grips;
        self.grip_values = Some(values);
        self
    }

    /// The drag a vertical drag starts: `payload` shown as `preview`.
    #[must_use]
    pub fn drag_source<P: Clone + Send + Sync + 'static>(mut self, payload: P, preview: DragPreview) -> Self {
        self.source = Some(Box::new(move |cx| cx.start_drag(payload.clone(), preview.clone())));
        self
    }

    /// The lane count of lane data; `None` for data drawn as one body.
    fn lane_count(&self) -> Option<usize> {
        match self.data {
            WaveData::Lanes { lanes, .. } if !lanes.is_empty() => Some(lanes.len()),
            WaveData::Painted { lanes } if lanes > 0 => Some(lanes),
            _ => None,
        }
    }

    /// Lane `lane` of the body `rect`: the body's height over the lane count.
    fn lane_rect(&self, rect: Rect, lane: usize) -> Rect {
        let height = rect.height() / self.lane_count().unwrap_or(1) as f32;
        Rect::from_min_size(pos2(rect.left(), rect.top() + height * lane as f32), vec2(rect.width(), height))
    }

    /// The lane under `y`, the nearest at the body's edges. In a 120-high body of two lanes, y 30 is lane 0, y 90
    /// lane 1 and y 120 lane 1.
    fn lane_at(&self, rect: Rect, y: f32) -> usize {
        let lanes = self.lane_count().unwrap_or(1);
        if rect.height() <= 0.0 {
            return 0;
        }
        (((y - rect.top()) / rect.height() * lanes as f32).floor().max(0.0) as usize).min(lanes - 1)
    }

    /// The time the data covers: its buckets' span, or the whole timeline for data without buckets. Grips are
    /// fractions of it and a double click selects it.
    fn extent(&self, axis: &TimeAxis) -> TimeRange {
        let span = |count: usize, bucket: f64, start: Tick| {
            (count > 0 && bucket.is_finite() && bucket > 0.0).then(|| TimeRange::new(start, Tick::from_seconds_f64(count as f64 * bucket)))
        };
        let buckets = match self.data {
            WaveData::Buckets { pairs, bucket, start } => span(pairs.len(), bucket, start),
            WaveData::Lanes { lanes, bucket, start } => span(lanes.iter().map(|lane| lane.len()).max().unwrap_or(0), bucket, start),
            _ => None,
        };
        buckets.unwrap_or_else(|| TimeRange::from_bounds(Tick::ZERO, axis.end))
    }

    /// The x range a grip's fraction 0 to 1 spans: the data extent on screen.
    fn grip_track(&self, axis: &TimeAxis, rect: Rect) -> Range<f32> {
        let extent = self.extent(axis);
        axis.x_of(extent.start, rect.left())..axis.x_of(extent.end(), rect.left())
    }

    /// The grips' values as the binding holds them this pass.
    fn grip_values(&self) -> Vec<f64> {
        self.grip_values.as_ref().and_then(Bind::value).cloned().unwrap_or_default()
    }

    /// The scrub tool's press: today's playhead scrub and drag source.
    fn run_scrub(&mut self, axis: &TimeAxis, cx: &mut Cx<'_, Self>) {
        let Some(phase) = cx.part_if_declared(BODY).map(|result| result.press.phase) else { return };
        let Some(start) = phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        // The press recognizer in behavior/src/press.rs emits DragStart once after slop; later passes receive only
        // their own input.
        if let PressPhase::DragStart { pos, .. } = phase {
            let delta = pos - start.origin;
            if delta.y.abs() > delta.x.abs()
                && let Some(source) = &self.source
            {
                cx.cancel(CancelReason::Dismissed);
                source(cx);
                return;
            }
        }
        let x = match phase {
            PressPhase::Down { .. } => Some(start.origin.x),
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => Some(pos.x),
            _ => None,
        };
        if let Some(x) = x {
            cx.propose(time_at(axis, cx.rect, x));
        }
        if matches!(phase, PressPhase::Release { .. }) {
            cx.commit();
        }
    }

    /// A primary click on the body reports the cursor at its time.
    fn click_cursor(&mut self, axis: &TimeAxis, cx: &Cx<'_, Self>) -> bool {
        let Some(phase) = cx.part_if_declared(BODY).map(|result| result.press.phase) else { return false };
        match phase {
            PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Primary && start.clicks < 2 => {
                self.events.cursor = Some(time_at(axis, cx.rect, start.origin.x));
                true
            }
            _ => false,
        }
    }

    /// The Select tool's press: a click sets the cursor and clears the selection, a drag sweeps a range from the time
    /// the press began at to the time under the pointer, a double click selects the whole extent.
    fn run_select(&mut self, axis: &TimeAxis, cx: &mut Cx<'_, Self>) {
        let rect = cx.rect;
        let Some(phase) = cx.part_if_declared(BODY).map(|result| result.press.phase) else { return };
        let Some(start) = phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        let sweep = |anchor: Tick, x: f32| {
            let at = time_at(axis, rect, x);
            Some(TimeRange::from_bounds(anchor.min(at), anchor.max(at))).filter(|range| !range.is_empty())
        };
        match phase {
            PressPhase::DragStart { pos, .. } => {
                let anchor = time_at(axis, rect, start.origin.x);
                let now = sweep(anchor, pos.x);
                *cx.press_slot::<SelectDrag>() = Some(SelectDrag { anchor, now });
                self.events.selection = Some(DragEvent::Begin(now));
            }
            PressPhase::Drag { pos, .. } => {
                if let Some(held) = cx.press_slot::<SelectDrag>().as_mut() {
                    let next = sweep(held.anchor, pos.x);
                    if next != held.now {
                        held.now = next;
                        self.events.selection = Some(DragEvent::Update(next));
                    }
                }
            }
            PressPhase::Release { click: false, .. } => {
                if let Some(held) = cx.press_slot::<SelectDrag>().take() {
                    self.events.selection = Some(DragEvent::Commit(held.now));
                }
            }
            PressPhase::Release { click: true, .. } if start.clicks >= 2 => {
                self.events.selection = Some(DragEvent::Set(Some(self.extent(axis))));
            }
            PressPhase::Release { click: true, .. } => {
                if self.click_cursor(axis, cx) && self.selection.is_some() {
                    self.events.selection = Some(DragEvent::Set(None));
                }
            }
            PressPhase::Cancel { .. } if cx.press_slot::<SelectDrag>().take().is_some() => {
                self.events.selection = Some(DragEvent::Cancel);
            }
            _ => {}
        }
    }

    /// The Draw tool's press: the stroke stays in the lane the press began in, and each pass adds the points between
    /// the stroke's last point and the pointer. A read-only strip begins no stroke and cancels the one it holds.
    fn run_draw(&mut self, axis: &TimeAxis, cx: &mut Cx<'_, Self>) {
        if !editable(cx) {
            self.events.stroke = cx.press_slot::<StrokeDrag>().take().map(|_| DragEvent::Cancel);
            return;
        }
        let rect = cx.rect;
        let step = 1.0 / cx.response.ctx.pixels_per_point();
        let Some(phase) = cx.part_if_declared(BODY).map(|result| result.press.phase) else { return };
        let Some(start) = phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        match phase {
            PressPhase::DragStart { pos, .. } => {
                let lane = self.lane_at(rect, start.origin.y);
                let along = StrokeLane { axis, rect, lane: self.lane_rect(rect, lane), step };
                let mut stroke = WaveStroke::new(self.lane_count().map(|_| lane), Vec::new());
                along.extend(&mut stroke.points, start.origin);
                along.extend(&mut stroke.points, pos);
                *cx.press_slot::<StrokeDrag>() = Some(StrokeDrag { lane, stroke: Some(stroke.clone()) });
                self.events.stroke = Some(DragEvent::Begin(stroke));
            }
            PressPhase::Drag { pos, .. } => {
                let Some(lane) = cx.press_slot::<StrokeDrag>().as_ref().map(|held| held.lane) else { return };
                let along = StrokeLane { axis, rect, lane: self.lane_rect(rect, lane), step };
                if let Some(stroke) = cx.press_slot::<StrokeDrag>().as_mut().and_then(|held| held.stroke.as_mut())
                    && along.extend(&mut stroke.points, pos)
                {
                    self.events.stroke = Some(DragEvent::Update(stroke.clone()));
                }
            }
            PressPhase::Release { click: false, .. } => {
                if let Some(stroke) = cx.press_slot::<StrokeDrag>().take().and_then(|held| held.stroke) {
                    self.events.stroke = Some(DragEvent::Commit(stroke));
                }
            }
            PressPhase::Cancel { .. } if cx.press_slot::<StrokeDrag>().take().is_some() => {
                self.events.stroke = Some(DragEvent::Cancel);
            }
            _ => {}
        }
    }

    /// The hosted envelope line under [`WaveTool::Envelope`], adding keys: its edits, a click's added key among them,
    /// and its key menus. A read-only strip edits nothing; a drag that began before it turned read-only ends cancelled.
    fn run_envelope(&mut self, axis: &TimeAxis, cx: &mut Cx<'_, Self>) {
        let Some(info) = self.envelope.clone().filter(|_| self.tool == WaveTool::Envelope) else { return };
        let look = cx.style.lines.clone();
        let editable = editable(cx);
        let ended = if editable { None } else { ValueLine::end_edit(cx) };
        let line = ValueLine::new(LineOwner::Strip, info, cx.rect).update(axis, &look, true, cx);
        if !editable {
            // A drag that began in this pass is let go unreported, so none of its later events come.
            ValueLine::end_edit(cx);
        }
        self.events.envelope = if editable { line.edit } else { ended };
        self.events.envelope_context = line.context;
    }

    /// The grips' presses and keys, written through their binding. A read-only strip's grips still take the focus, and
    /// no press or key begins an edit.
    fn run_grips(&mut self, axis: &TimeAxis, cx: &mut Cx<'_, Self>) {
        let grips = self.grips;
        let mut values = self.grip_values();
        let drag = ValueDrag::absolute(self.grip_track(axis, cx.rect), 0.0..=1.0);
        let mut events = Vec::new();
        let dragging = cx.press_slot::<GripDrag>().is_some();
        for (n, grip) in grips.iter().enumerate() {
            let Some(mut value) = values.get(n).copied() else { continue };
            let label: Arc<str> = Arc::from(cx.env.resolve(&grip.label).as_str());
            let part = GRIP.at(n as u64);
            let Some(press) = cx.part_if_declared(part).map(|result| result.press) else { continue };
            // An assistive technology `SetValue` request sets its grip's value. One during a drag is dropped.
            if let Some(asked) =
                cx.intents().take_set_value_at(part).map(|asked| asked.clamp(0.0, 1.0)).filter(|asked| *asked != value.clamp(0.0, 1.0))
                && editable(cx)
                && !dragging
            {
                events.push((n, EditEvent::set(Mixed::Same(value), asked, label.clone(), None)));
                value = asked;
            }
            let held = GripPress { n, value, reset: grip.reset, label, drag: &drag };
            if cx.active_part() == Some(part) {
                self.events.grip_focused = true;
                // A double click also targets the part on its second press. Wait for its release in `run`.
                let reset = cx.reset_part() == Some(part) && !press.double_pressed();
                // The grip takes its keys whether or not it moves, so none scrolls what holds the strip.
                let stepped = held.keys(cx, reset, grip.shift_fine_arrows);
                events.extend(stepped.filter(|_| editable(cx)).map(|event| (n, event)));
            }
            events.extend(held.run(cx, &press).into_iter().map(|event| (n, event)));
        }
        if let Some(bind) = self.grip_values.as_mut() {
            for (n, event) in &events {
                let all = values.clone();
                let whole = event.clone().map(|value| {
                    let mut all = all.clone();
                    if let Some(slot) = all.get_mut(*n) {
                        *slot = value;
                    }
                    all
                });
                let _ = bind.reborrow().write(cx, &whole);
                if let (Some(slot), Some(landed)) = (values.get_mut(*n), event.landed()) {
                    *slot = *landed;
                }
            }
        }
        self.events.grips = events;
    }

    /// Paints the data: each lane's buckets, or the painter per lane.
    fn paint_data(&self, ui: &PaintUi<'_>, axis: &TimeAxis, rect: Rect, cx: &Cx<'_, Self>) {
        let ppp = cx.response.ctx.pixels_per_point();
        let draw = ui.draw();
        let reversed = self.reversed;
        match self.data {
            // The one-lane case of the lane loop below.
            WaveData::Buckets { pairs, bucket, start } => Peaks { pairs, bucket, start, reversed }.paint(&draw, axis, rect, ppp, cx.style.wave),
            WaveData::Lanes { lanes, bucket, start } => {
                for (n, &pairs) in lanes.iter().enumerate() {
                    Peaks { pairs, bucket, start, reversed }.paint(&draw, axis, self.lane_rect(rect, n), ppp, cx.style.wave);
                }
            }
            WaveData::Painted { lanes } => {
                if let Some(painter) = &self.painter {
                    for n in 0..lanes {
                        (painter.0)(&ui.content_painter(cx), n, self.lane_rect(rect, n));
                    }
                }
            }
            WaveData::Pending | WaveData::Silent => {}
        }
    }

    /// Paints the regions: a band's tint and its caption, or a crossfade's diagonals.
    fn paint_regions(&self, draw: &Draw<'_>, axis: &TimeAxis, rect: Rect, cx: &Cx<'_, Self>) {
        for region in self.regions {
            let Some(span) = time_span(axis, rect, region.range.start, region.range.end()) else { continue };
            match region.look {
                RegionLook::Band => {
                    // A loop may cover the entire strip. Keep the samples visible beneath its tint.
                    draw.faded(Opacity::TINT, |draw| draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), cx.style.shade));
                    if let Some(caption) = &region.caption {
                        let text = cx.env.resolve(caption);
                        let run = TextRun::new(text.as_str()).look(&cx.style.text).color(cx.style.ink);
                        let size = draw.layout(&run, rect.width()).size();
                        if size.x <= span.width() && size.y <= span.height() {
                            draw.text(Rect::from_center_size(pos2(span.center().x, span.bottom() - size.y / 2.0), size), &run);
                        }
                    }
                }
                RegionLook::Cross => {
                    for (a, b) in [(span.left_top(), span.right_bottom()), (span.left_bottom(), span.right_top())] {
                        draw.stroke(&PaintShape::Path(vec![a, b]), StrokeWidth::Thin, cx.style.ink);
                    }
                }
            }
        }
    }

    /// Paints the grips: a full-height line, a cap at its top and its mark at its foot.
    fn paint_grips(&self, draw: &Draw<'_>, axis: &TimeAxis, rect: Rect, cx: &Cx<'_, Self>) {
        let values = self.grip_values();
        let track = self.grip_track(axis, rect);
        for (n, grip) in self.grips.iter().enumerate() {
            let Some(&value) = values.get(n) else { continue };
            let x = grip_x(&track, value);
            if !(rect.left()..=rect.right()).contains(&x) {
                continue;
            }
            let ink = cx.resolve_part(GRIP.at(n as u64), if grip.accent { &cx.style.grip_accent } else { &cx.style.grip });
            vline(draw, rect, x, ink);
            let cap = cx.style.cap;
            draw.fill(&PaintShape::Rect(Rect::from_min_size(pos2(x - cap / 2.0, rect.top()), vec2(cap, cap)), CornerRadius::ZERO), ink);
            if let Some(mark) = &grip.mark {
                let text = cx.env.resolve(mark);
                let run = TextRun::new(text.as_str()).look(&cx.style.text).color(ink);
                let size = draw.layout(&run, rect.width()).size();
                let left = if grip.mark_end { x - cx.style.pad - size.x } else { x + cx.style.pad };
                draw.text(Rect::from_min_size(pos2(left, rect.bottom() - size.y), size), &run);
            }
        }
    }
}

/// The time under screen x `x` of a strip in `rect`, kept within the strip and the timeline: the one pixel-to-time
/// rule of the scrub, the selection, the cursor and the stroke.
fn time_at(axis: &TimeAxis, rect: Rect, x: f32) -> Tick {
    axis.tick_at(x.clamp(rect.left(), rect.right()), rect.left()).clamp(Tick::ZERO, axis.end)
}

/// The screen span of `from..to` over the strip's height, cut to the strip; `None` when nothing of it shows.
fn time_span(axis: &TimeAxis, rect: Rect, from: Tick, to: Tick) -> Option<Rect> {
    let a = axis.x_of(from, rect.left());
    let b = axis.x_of(to, rect.left()).max(a);
    Some(Rect::from_min_max(pos2(a, rect.top()), pos2(b, rect.bottom())).intersect(rect)).filter(|span| span.is_positive())
}

/// A vertical line down the strip at `x`, when `x` is within it.
fn vline(draw: &Draw<'_>, rect: Rect, x: f32, color: StyleColor) {
    if (rect.left()..=rect.right()).contains(&x) {
        draw.stroke(&PaintShape::Path(vec![pos2(x, rect.top()), pos2(x, rect.bottom())]), StrokeWidth::Thin, color);
    }
}

/// The y of `level` (−1 to 1) in `lane`: the waveform's own scale, so a stroke at a level lies where a bucket of that
/// level is drawn.
fn level_y(lane: Rect, level: f32) -> f32 {
    lane.center().y - level.clamp(-1.0, 1.0) * lane.height() * WAVE_HALF_HEIGHT
}

/// The level at `y` in `lane`, the inverse of [`level_y`], kept within −1 to 1.
fn level_at(lane: Rect, y: f32) -> f32 {
    let reach = lane.height() * WAVE_HALF_HEIGHT;
    if reach > 0.0 { ((lane.center().y - y) / reach).clamp(-1.0, 1.0) } else { 0.0 }
}

/// Whether the strip takes edits: it is enabled and not read-only.
fn editable(cx: &Cx<'_, WaveformStrip<'_>>) -> bool {
    cx.resolved.enabled && !cx.resolved.read_only
}

/// The x of a grip at `value` on `track`.
fn grip_x(track: &Range<f32>, value: f64) -> f32 {
    track.start + (track.end - track.start) * value.clamp(0.0, 1.0) as f32
}

/// The lane a stroke is drawn in, and the strip's axis and rect, which turn screen points into stroke points.
struct StrokeLane<'s> {
    axis: &'s TimeAxis,
    rect: Rect,
    lane: Rect,
    /// The spacing of the points along the stroke: one device column, the waveform's own resolution.
    step: f32,
}

impl StrokeLane<'_> {
    /// Adds the points from the stroke's last point to `to`, one per `step` of travel along time, so a pointer that
    /// moved far between two passes leaves no gap. The last point stands where its time and level lie at the current
    /// zoom. Returns whether a point was added: a pointer that did not move adds none, so a resting drag (and a frame's
    /// second pass) reports no update.
    fn extend(&self, points: &mut Vec<(Tick, f32)>, to: Pos2) -> bool {
        let reach = self.lane.height() * WAVE_HALF_HEIGHT;
        let to = pos2(to.x.clamp(self.rect.left(), self.rect.right()), to.y.clamp(self.lane.center().y - reach, self.lane.center().y + reach));
        let Some(&(t, level)) = points.last() else {
            points.push(self.point(to));
            return true;
        };
        let from = pos2(self.axis.x_of(t, self.rect.left()), level_y(self.lane, level));
        let across = to - from;
        if across.length() < self.step / 2.0 {
            return false;
        }
        let steps = (across.x.abs() / self.step).ceil().max(1.0) as usize;
        points.extend((1..=steps).map(|n| self.point(from + across * (n as f32 / steps as f32))));
        true
    }

    fn point(&self, at: Pos2) -> (Tick, f32) {
        (time_at(self.axis, self.rect, at.x), level_at(self.lane, at.y))
    }
}

/// One lane of buckets and how it is drawn.
struct Peaks<'p> {
    pairs: &'p [(f32, f32)],
    bucket: f64,
    start: Tick,
    /// The buckets are drawn end to start.
    reversed: bool,
}

impl Peaks<'_> {
    /// Fills one rect per device column of `lane` from the min and max of the buckets the column covers.
    fn paint(&self, draw: &Draw<'_>, axis: &TimeAxis, lane: Rect, ppp: f32, wave: StyleColor) {
        let pairs = self.pairs;
        if pairs.is_empty() || !self.bucket.is_finite() || self.bucket <= 0.0 || lane.width() <= 0.0 {
            return;
        }
        let columns = (lane.width() * ppp).round().max(1.0) as usize;
        for i in 0..columns {
            let x0 = lane.left() + lane.width() * i as f32 / columns as f32;
            let x1 = lane.left() + lane.width() * (i + 1) as f32 / columns as f32;
            // For example, [1.2, 2.1) covers buckets 1 and 2; a sub-bucket span still covers bucket 1.
            let index = |x| (axis.tick_at(x, lane.left()) - self.start).seconds() / self.bucket;
            let (a, b) = (index(x0), index(x1));
            if b <= 0.0 || a >= pairs.len() as f64 {
                continue;
            }
            let first = (a.floor().max(0.0) as usize).min(pairs.len() - 1);
            let end = (b.ceil().max(0.0) as usize).min(pairs.len()).max(first + 1);
            // Reversed, bucket k draws where bucket len - 1 - k would: the column's range mirrors.
            let (first, end) = if self.reversed { (pairs.len() - end, pairs.len() - first) } else { (first, end) };
            let (lo, hi) = pairs[first..end].iter().fold((0.0_f32, 0.0_f32), |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)));
            if hi > lo {
                let (top, bottom) = (level_y(lane, hi), level_y(lane, lo));
                draw.fill(&PaintShape::Rect(Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, bottom)), CornerRadius::ZERO), wave);
            }
        }
    }
}

/// One grip's press in a pass.
struct GripPress<'g> {
    n: usize,
    value: f64,
    reset: f64,
    label: Arc<str>,
    drag: &'g ValueDrag,
}

impl GripPress<'_> {
    /// The focused grip takes slider moves, leaving Page keys to its scroll owner.
    fn keys(&self, cx: &mut Cx<'_, WaveformStrip<'_>>, reset: bool, shift_fine: bool) -> Option<EditEvent<f64>> {
        let mut steps = ValueSteps::new(self.value, 0.0, 1.0, STEP_SHARE, STEP_SHARE * LARGE_STEPS);
        let ours = |step, _| matches!(step, NavMove::Back | NavMove::Forward | NavMove::Up | NavMove::Down | NavMove::Start | NavMove::End);
        while let Some((mut step, mut mods)) = cx.intents().take_move_where(ours) {
            if shift_fine {
                // Command+Left/Right are line boundaries on macOS, Command+Up/Down document boundaries.
                // Recover the arrow direction without changing Home and End on other platforms.
                if mods.lead && cx.env.os().is_mac() {
                    step = match (step, mods.by) {
                        (NavMove::Start, Granularity::Line) => NavMove::Back,
                        (NavMove::End, Granularity::Line) => NavMove::Forward,
                        (NavMove::Start, Granularity::Document) => NavMove::Up,
                        (NavMove::End, Granularity::Document) => NavMove::Down,
                        _ => step,
                    };
                }
                if !mods.fine {
                    mods.fine = mods.extend;
                    mods.extend = mods.lead && !mods.fine;
                }
            }
            if let StepResult::Set(next) = step_value(&steps, ValueAxes::Both, step, mods) {
                steps.value = next;
            }
        }
        let to = if reset { self.reset.clamp(0.0, 1.0) } else { steps.value };
        (to != self.value).then(|| EditEvent::set(Mixed::Same(self.value), to, self.label.clone(), None))
    }

    /// The grip's events of the pass: a drag is one gesture under one `GestureId` (`Begin`, `Update`s, `Commit` or
    /// `Cancel`, Escape's from `behavior/src/press.rs` `PressCancel::Escape`), a double click one `Set` of the reset. A
    /// read-only strip begins none and cancels the drag it holds.
    fn run(self, cx: &mut Cx<'_, WaveformStrip<'_>>, press: &PressState) -> Vec<EditEvent<f64>> {
        let n = self.n;
        if !editable(cx) {
            let held = cx.press_slot::<GripDrag>().take_if(|held| held.index == n);
            return held.map(|held| EditEvent::cancel(held.id, PressCancel::Disabled.into(), Some(Mixed::Same(held.rest)))).into_iter().collect();
        }
        if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
            return Vec::new();
        }
        match press.phase {
            PressPhase::DragStart { .. } => {
                let id = next_gesture_id(&cx.response.ctx);
                let mut segments = DragSegments::default();
                let now = self.drag.value_segmented(self.value, press, false, &mut segments).unwrap_or(self.value);
                *cx.press_slot::<GripDrag>() = Some(GripDrag { index: n, id, rest: self.value, now, segments });
                let begin = EditEvent::begin(id, Mixed::Same(self.value), self.label, None);
                if now == self.value { vec![begin] } else { vec![begin, EditEvent::update(id, now)] }
            }
            PressPhase::Drag { .. } => {
                let Some(held) = cx.press_slot::<GripDrag>().as_mut().filter(|held| held.index == n) else { return Vec::new() };
                let now = self.drag.value_segmented(held.rest, press, false, &mut held.segments).unwrap_or(held.now);
                if now == held.now {
                    return Vec::new();
                }
                held.now = now;
                vec![EditEvent::update(held.id, now)]
            }
            PressPhase::Release { click: false, .. } => cx
                .press_slot::<GripDrag>()
                .take_if(|held| held.index == n)
                .map(|held| EditEvent::commit(held.id, Mixed::Same(held.rest), held.now))
                .into_iter()
                .collect(),
            PressPhase::Release { click: true, .. } if cx.part_presses(GRIP.at(n as u64)) >= 2 => {
                let reset = self.reset.clamp(0.0, 1.0);
                if reset == self.value { Vec::new() } else { vec![EditEvent::set(Mixed::Same(self.value), reset, self.label, None)] }
            }
            PressPhase::Cancel { reason, .. } => cx
                .press_slot::<GripDrag>()
                .take_if(|held| held.index == n)
                .map(|held| EditEvent::cancel(held.id, reason.into(), Some(Mixed::Same(held.rest))))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl Component for WaveformStrip<'_> {
    const ROLE: Role = Role::IMAGE;
    type Style = WaveformStripStyle;
    type Output = WaveformStripOutput;

    fn keys(&self) -> KeyUse {
        if self.events.grip_focused { Self::KEYS.with_moves() } else { Self::KEYS }
    }

    fn style(cx: &StyleCx<'_>, key: WaveformStripStyleKey) -> WaveformStripStyle {
        let c = &cx.tokens.color;
        let ink = cx.color(c.text.normal);
        let hot = cx.color(c.accent.indicator);
        let accent_hot = cx.color(c.accent.indicator_hover);
        WaveformStripStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            shade: cx.color(c.state.selected),
            selection_ink: hot,
            wave: cx.color(match key.ink {
                WaveInk::Data => c.data.green,
                WaveInk::Accent => c.accent.indicator,
            }),
            head: playhead_color(cx),
            // Keep the guide behind low-level audio in music and video editors.
            centre: cx.color(match cx.env::<TimelineLook>() {
                TimelineLook::Video | TimelineLook::Music => c.line.control_edge,
                TimelineLook::Standard => c.text.faint,
            }),
            label_gap: cx.tokens.space.gap.item,
            text: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(c.text.faint))),
            ink,
            mark: cx.color(c.line.mark),
            grip: Stateful::new(ink).off(States::new(ink, hot, hot, ink)),
            grip_accent: Stateful::new(hot).off(States::new(hot, accent_hot, accent_hot, hot)),
            grip_width: cx.tokens.size.hit.grab,
            cap: cx.tokens.size.icon.glyph_sm,
            pad: cx.tokens.space.gap.tight,
            lines: ValueLineLook::of(cx),
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let line = cx.style.text.grown_line(TypeRole::Caption, &cx.tokens.typography);
        Vec2::new(cx.room.unwrap_or(0.0), cx.tokens.size.control.md.max(line))
    }
    fn bind(&mut self) -> Option<BindMut<'_, Tick>> {
        Some(self.playhead.reborrow())
    }
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let reason = match self.tool {
            WaveTool::Scrub => Some("the time controls set the playhead"),
            WaveTool::Select => Some("the host's selection commands set the range and the cursor"),
            WaveTool::Draw => Some("a stroke follows the pointer; the host's commands edit the samples"),
            // The envelope's band takes the clicks and its keys the drags: the body has no press of its own.
            WaveTool::Envelope | WaveTool::View => None,
        };
        if let Some(reason) = reason {
            let hold = match self.tool {
                // The press sets the playhead. With a drag source, a slow click that drifts up or down would begin that
                // drag and take the playhead back.
                WaveTool::Scrub if self.source.is_none() => Sense::SETS_ON_PRESS,
                // A drag draws a stroke or selects a range from the press, so a long hold starts none: a slow click would
                // leave one the size of its drift.
                _ => Sense::empty(),
            };
            let body = cx.part(BODY, rect).sense(Sense::DRAG | Sense::CLICK | hold).priority(BODY_PRIORITY);
            // Only the scrub's body shows the playhead: elsewhere a double click is the tool's (Select's select-all).
            let body = if self.tool == WaveTool::Scrub { body.value_part() } else { body };
            body.pointer_only(reason);
        }
        if self.tool == WaveTool::Envelope
            && let Some(info) = &self.envelope
        {
            let look = cx.style.lines.clone();
            ValueLine::new(LineOwner::Strip, info.clone(), rect).parts(&axis, &look, true, cx);
        }
        let values = self.grip_values();
        let track = self.grip_track(&axis, rect);
        let half = cx.style.grip_width / 2.0;
        // Registered in index order: at one centre the later grip takes the press (`GRIP_PRIORITY`).
        for n in 0..self.grips.len() {
            let Some(&value) = values.get(n) else { continue };
            let x = grip_x(&track, value);
            // A drag puts the grip under the pointer, so a long hold starts none: a slow click off its middle would move it.
            cx.part(GRIP.at(n as u64), Rect::from_min_max(pos2(x - half, rect.top()), pos2(x + half, rect.bottom())))
                .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS)
                .priority(GRIP_PRIORITY)
                .cursor(CursorIcon::ResizeHorizontal)
                .focusable()
                .key_role(GRIP_KEYS)
                .own_reset();
        }
    }
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.events = StripEvents::default();
        let Some(axis) = time_axis(&cx.env) else { return };
        self.run_grips(&axis, cx);
        self.run_envelope(&axis, cx);
        match self.tool {
            WaveTool::Scrub => self.run_scrub(&axis, cx),
            WaveTool::Select => self.run_select(&axis, cx),
            WaveTool::Draw => self.run_draw(&axis, cx),
            WaveTool::Envelope | WaveTool::View => {}
        }
    }
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        if self.tool == WaveTool::Envelope
            && let Some(info) = &self.envelope
        {
            ValueLine::new(LineOwner::Strip, info.clone(), cx.rect).read_only(cx.resolved.read_only).access(access, &axis, &cx.style.lines);
        }
        let values = self.grip_values();
        for (n, grip) in self.grips.iter().enumerate() {
            let Some(&value) = values.get(n) else { continue };
            let node = access.node(GRIP.at(n as u64), Role::SLIDER);
            node.name = Name::Text(cx.env.resolve(&grip.label).as_str().to_owned());
            node.numeric = Some(Numeric::new(value.clamp(0.0, 1.0), 0.0..=1.0));
            if cx.resolved.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.full_key(grip.key.clone());
        }
    }
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let rect = cx.rect;
        if rect.width() <= 0.0 {
            return;
        }
        // The label of a pending or silent strip stands on the centre line: the line stops a gap short of each side of
        // it, so it never strikes the label through.
        let words = cx.words::<WaveformWords>();
        let label = match self.data {
            WaveData::Pending | WaveData::Silent => {
                let text = if matches!(self.data, WaveData::Pending) { &words.pending } else { &words.silent };
                let run = TextRun::new(text.as_str()).look(&cx.style.text).color(cx.resolve(&cx.style.text.color));
                let size = ui.draw().layout(&run, rect.width()).size();
                Some((Rect::from_center_size(rect.center(), size), run))
            }
            _ => None,
        };
        {
            let draw = ui.draw();
            let (centre, gap) = (cx.style.centre, cx.style.label_gap);
            for n in 0..self.lane_count().unwrap_or(1) {
                let y = self.lane_rect(rect, n).center().y;
                let spans = match &label {
                    Some((at, _)) => vec![(rect.left(), at.left() - gap), (at.right() + gap, rect.right())],
                    None => vec![(rect.left(), rect.right())],
                };
                for (from, to) in spans {
                    if to > from {
                        draw.stroke(&PaintShape::Path(vec![Pos2::new(from, y), Pos2::new(to, y)]), StrokeWidth::Thin, centre);
                    }
                }
            }
        }
        self.paint_data(ui, &axis, rect, cx);
        {
            let draw = ui.draw();
            self.paint_regions(&draw, &axis, rect, cx);
            if let Some(range) = marked_range(self.in_out, axis.format.rate, axis.end)
                && let Some(span) = time_span(&axis, rect, range.start, range.end())
            {
                draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), cx.style.shade);
            }
            if let Some(range) = self.selection
                && let Some(span) = time_span(&axis, rect, range.start, range.end())
            {
                // Keep both the samples and the centre lines visible. A clipped range has no edge at the viewport.
                let ink = cx.style.selection_ink;
                draw.faded(Opacity::TINT, |draw| draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), ink));
                for at in [range.start, range.end()] {
                    vline(&draw, rect, axis.x_of(at, rect.left()), ink);
                }
            }
            for &mark in self.marks {
                vline(&draw, rect, axis.x_of(mark, rect.left()), cx.style.mark);
            }
            if let Some(cursor) = self.cursor {
                vline(&draw, rect, axis.x_of(cursor, rect.left()), cx.style.ink);
            }
        }
        if let Some(info) = &self.envelope {
            ValueLine::new(LineOwner::Strip, info.clone(), rect).paint(ui, &axis, &cx.style.lines, cx);
        }
        let draw = ui.draw();
        self.paint_grips(&draw, &axis, rect, cx);
        if let Some((at, run)) = &label {
            draw.text(*at, run);
        }
        vline(&draw, rect, axis.x_of(cx.value().copied().unwrap_or(Tick::ZERO), rect.left()), cx.style.head);
    }
    fn finish(self, cx: Cx<'_, Self>) -> WaveformStripOutput {
        let events = self.events;
        WaveformStripOutput {
            response: cx.response.clone(),
            playhead: cx.edit_response(),
            cursor: events.cursor,
            selection: events.selection,
            stroke: events.stroke,
            envelope: events.envelope,
            envelope_context: events.envelope_context,
            grips: events.grips,
        }
    }
}

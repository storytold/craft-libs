//! [`WaveformStrip`]: a monitor's min/max waveform inside a [`TimelineView`](super::TimelineView).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{Axis, CancelReason, EditEvent, Metrics, PartKey, PointerButton, PressPhase, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Outcome, PaintUi, PartsCx, Pointer as _, Props, Role, Styled as _,
    WordSetCx as _,
};
use craft_ui::primitives::{ContentPainterCx, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::drag::DragPreview;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, FocusLook, Stateful, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};

use super::DragEvent;
use super::value_line::ValueLineEdit;
use super::view::{TimelineLook, time_axis};
use crate::model::ValueLineInfo;
use crate::time::TimeRange;

// Production's waveform occupies 45% of the height on each side of the centre.
const WAVE_HALF_HEIGHT: f32 = 0.45;
const BODY: PartKey = PartKey::new("body");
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
    /// Min and max per bucket, for each lane.
    #[non_exhaustive]
    Lanes {
        /// The `(min, max)` of each bucket, per lane.
        lanes: &'a [&'a [(f32, f32)]],
        /// The seconds a bucket covers.
        bucket: f64,
        /// The time of the first bucket.
        start: Tick,
    },
    /// Drawn by the host's [`painter`](WaveformStrip::painter), `lanes` rows of it.
    #[non_exhaustive]
    Painted {
        /// How many rows the painter draws.
        lanes: usize,
    },
}

/// The host's painter of a [`WaveData::Painted`] strip: it gets the painter's context, the lane and the lane's rect.
#[derive(Clone)]
pub struct WaveContent<'a>(#[allow(dead_code)] Rc<dyn Fn(&ContentPainterCx<'_>, usize, Rect) + 'a>); // P3(editors-w2): ed.E17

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
    /// A press or drag scrubs the playhead.
    #[default]
    Scrub,
    /// A drag selects a range.
    Select,
    /// A drag draws a stroke.
    Draw,
    /// A drag edits the envelope line.
    Envelope,
    /// A drag moves the view.
    View,
}

/// A stroke drawn on a [`WaveformStrip`] with [`WaveTool::Draw`]: the lane it began in and its points.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveStroke {
    /// The lane the stroke is in, when the strip has lanes.
    pub lane: Option<usize>,
    /// The stroke's points: time and position.
    pub points: Vec<(Tick, f32)>,
}

/// How a [`WaveRegion`] is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegionLook {
    /// A shaded band.
    Band,
    /// A band struck through with a cross.
    Cross,
}

/// A range of a [`WaveformStrip`] drawn over its waveform.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveRegion {
    /// The time the region covers.
    pub range: TimeRange,
    /// How the region is drawn.
    pub look: RegionLook,
    /// The text drawn on the region.
    pub caption: Option<Label>,
}

/// A grip over a [`WaveformStrip`]: a value the user drags, drawn with its label.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveGrip {
    /// The grip's automation key.
    pub key: Arc<str>,
    /// The grip's label.
    pub label: Label,
    /// The mark drawn on the grip's line.
    pub mark: Option<Label>,
    /// Whether the mark stands at the end of the line.
    pub mark_end: bool,
    /// Whether the grip is drawn in the accent.
    pub accent: bool,
    /// The value a double click restores.
    pub reset: f64,
}

impl<'a> WaveData<'a> {
    /// Buckets of `pairs`, each `bucket` seconds from `start`.
    pub fn buckets(pairs: &'a [(f32, f32)], bucket: f64, start: Tick) -> Self {
        Self::Buckets { pairs, bucket, start }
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
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    shade: StyleColor,
    wave: StyleColor,
    head: StyleColor,
    /// The centre line.
    centre: StyleColor,
    /// The room the centre line leaves on each side of a pending or silent strip's label.
    label_gap: f32,
    text: TextLook,
}

/// What [`WaveformStrip`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct WaveformStripOutput {
    /// The strip's response; `response.drag_started()` says the drag source began.
    pub response: Response,
    /// The playhead a press or horizontal drag scrubbed.
    pub playhead: EditResponse<Tick>,
    /// The time a press in a tool other than scrub set the cursor to.
    pub cursor: Option<Tick>,
    /// The range a [`WaveTool::Select`] drag selects.
    pub selection: Option<DragEvent<Option<TimeRange>>>,
    /// The stroke a [`WaveTool::Draw`] drag draws.
    pub stroke: Option<DragEvent<WaveStroke>>,
    /// An edit of the [`envelope`](WaveformStrip::envelope) line.
    pub envelope: Option<EditEvent<ValueLineEdit>>,
    /// A secondary click on the envelope: the time, the rect of the line, and the pointer, so a menu opens at the pointer.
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
        self.playhead.story_facts()
    }
}

/// Min and max columns per device column, with the In/Out shade and the playhead. A press or horizontal drag scrubs; a
/// vertical drag past the slop starts the drag source once.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct WaveformStrip<'a> {
    #[common]
    common: Common,
    data: WaveData<'a>,
    /// The In and Out marks.
    #[prop]
    in_out: (Option<Tick>, Option<Tick>),
    /// The playhead the strip scrubs.
    #[prop]
    playhead: Bind<'a, Tick>,
    source: Option<DragSource<'a>>,
    /// The host's painter of a [`WaveData::Painted`] strip.
    #[prop]
    painter: Option<WaveContent<'a>>,
    /// What the pointer does.
    #[prop]
    tool: WaveTool,
    /// The selected range.
    #[prop]
    selection: Option<TimeRange>,
    /// The cursor time.
    #[prop]
    cursor: Option<Tick>,
    /// Marks drawn at times.
    #[prop]
    marks: &'a [Tick],
    /// The envelope line drawn over the waveform.
    envelope: Option<ValueLineInfo<'a>>,
    /// Whether the waveform is drawn reversed.
    #[prop]
    reversed: bool,
    /// Ranges drawn over the waveform.
    #[prop]
    regions: &'a [WaveRegion],
    /// The grips over the strip.
    grips: &'a [WaveGrip],
    /// The values of the grips, by index.
    grip_values: Option<Bind<'a, Vec<f64>>>,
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
            selection: None,
            cursor: None,
            marks: &[],
            envelope: None,
            reversed: false,
            regions: &[],
            grips: &[],
            grip_values: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The envelope line drawn and edited over the waveform.
    #[must_use]
    pub fn envelope(mut self, line: ValueLineInfo<'a>) -> Self {
        self.envelope = Some(line);
        self
    }

    /// The grips over the strip, with the `values` they edit.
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
}

impl Component for WaveformStrip<'_> {
    const ROLE: Role = Role::IMAGE;
    type Style = WaveformStripStyle;
    type Output = WaveformStripOutput;

    fn style(cx: &StyleCx<'_>, _: WaveformStripStyleKey) -> WaveformStripStyle {
        let c = &cx.tokens.color;
        WaveformStripStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            shade: cx.color(c.state.selected),
            wave: cx.color(c.data.green),
            head: cx.color(c.line.focus),
            // A video editor's (`TimelineLook::Video`) centre line is a quiet guide in the controls' edge grey, as
            // FilmCraft's production drew it; elsewhere it is in the label's faint ink.
            centre: cx.color(if cx.env::<TimelineLook>() == TimelineLook::Video { c.line.control_edge } else { c.text.faint }),
            label_gap: cx.tokens.space.gap.item,
            text: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(c.text.faint))),
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.room.unwrap_or(0.0), cx.tokens.size.control.md)
    }
    fn bind(&mut self) -> Option<BindMut<'_, Tick>> {
        Some(self.playhead.reborrow())
    }
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if time_axis(&cx.env).is_some() {
            cx.part(BODY, rect).sense(Sense::DRAG | Sense::CLICK).value_part().pointer_only("the time controls set the playhead");
        }
    }
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let phase = cx.part(BODY).press.phase;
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
            cx.propose(axis.tick_at(x.clamp(cx.rect.left(), cx.rect.right()), cx.rect.left()).clamp(Tick::ZERO, axis.end));
        }
        if matches!(phase, PressPhase::Release { .. }) {
            cx.commit();
        }
    }
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let rect = cx.rect;
        if rect.width() <= 0.0 {
            return;
        }
        let draw = ui.draw();
        if self.in_out.0.is_some() || self.in_out.1.is_some() {
            let a = axis.x_of(self.in_out.0.unwrap_or(Tick::ZERO), rect.left());
            let b = axis.x_of(self.in_out.1.unwrap_or(axis.end), rect.left());
            let span = Rect::from_min_max(Pos2::new(a, rect.top()), Pos2::new(b.max(a), rect.bottom())).intersect(rect);
            if span.is_positive() {
                draw.fill(&PaintShape::Rect(span, CornerRadius::ZERO), cx.style.shade);
            }
        }
        // The label of a pending or silent strip stands on the centre line: the line stops a gap short of each side of
        // it, so it never strikes the label through.
        let words = cx.words::<WaveformWords>();
        let label = match self.data {
            WaveData::Pending | WaveData::Silent => {
                let text = if matches!(self.data, WaveData::Pending) { &words.pending } else { &words.silent };
                let run = TextRun::new(text.as_str()).role(cx.style.text.role).color(cx.resolve(&cx.style.text.color));
                let size = draw.layout(&run, rect.width()).size();
                Some((Rect::from_center_size(rect.center(), size), run))
            }
            _ => None,
        };
        let y = rect.center().y;
        let (centre, gap) = (cx.style.centre, cx.style.label_gap);
        let spans = match &label {
            Some((at, _)) => vec![(rect.left(), at.left() - gap), (at.right() + gap, rect.right())],
            None => vec![(rect.left(), rect.right())],
        };
        for (from, to) in spans {
            if to > from {
                draw.stroke(&PaintShape::Path(vec![Pos2::new(from, y), Pos2::new(to, y)]), StrokeWidth::Thin, centre);
            }
        }
        match self.data {
            WaveData::Buckets { pairs, bucket, start } if !pairs.is_empty() && bucket.is_finite() && bucket > 0.0 => {
                let ppp = cx.response.ctx.pixels_per_point();
                let columns = (rect.width() * ppp).round().max(1.0) as usize;
                for i in 0..columns {
                    let x0 = rect.left() + rect.width() * i as f32 / columns as f32;
                    let x1 = rect.left() + rect.width() * (i + 1) as f32 / columns as f32;
                    // For example, [1.2, 2.1) covers buckets 1 and 2; a sub-bucket span still covers bucket 1.
                    let index = |x| (axis.tick_at(x, rect.left()) - start).seconds() / bucket;
                    let (a, b) = (index(x0), index(x1));
                    if b <= 0.0 || a >= pairs.len() as f64 {
                        continue;
                    }
                    let first = (a.floor().max(0.0) as usize).min(pairs.len() - 1);
                    let end = (b.ceil().max(0.0) as usize).min(pairs.len()).max(first + 1);
                    let (lo, hi) = pairs[first..end].iter().fold((0.0_f32, 0.0_f32), |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)));
                    if hi > lo {
                        let top = rect.center().y - hi.clamp(-1.0, 1.0) * rect.height() * WAVE_HALF_HEIGHT;
                        let bottom = rect.center().y - lo.clamp(-1.0, 1.0) * rect.height() * WAVE_HALF_HEIGHT;
                        draw.fill(
                            &PaintShape::Rect(Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, bottom)), CornerRadius::ZERO),
                            cx.style.wave,
                        );
                    }
                }
            }
            _ => {}
        }
        if let Some((at, run)) = &label {
            draw.text(*at, run);
        }
        let x = axis.x_of(cx.value().copied().unwrap_or(Tick::ZERO), rect.left());
        if (rect.left()..=rect.right()).contains(&x) {
            draw.stroke(&PaintShape::Path(vec![Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())]), StrokeWidth::Thin, cx.style.head);
        }
    }
    fn finish(self, cx: Cx<'_, Self>) -> WaveformStripOutput {
        WaveformStripOutput {
            response: cx.response.clone(),
            playhead: cx.edit_response(),
            cursor: None,
            selection: None,
            stroke: None,
            envelope: None,
            envelope_context: None,
            grips: Vec::new(),
        }
    }
}

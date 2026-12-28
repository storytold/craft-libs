//! Threshold: its editor.

use craft_behavior::{EditEvent, Metrics, Mixed, Proposal, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, LabelScheme, MeasureCx, PaintUi, Pattern, Props as _, Remember as _, Role,
    Show as _, ShowContainer as _, WordSetCx as _,
};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataChannel, StyleCx};
use craft_ui::text::NumberField;
use craft_ui::value_drag::{Thumb, ThumbRow};
use egui::{Rangef, Rect, Ui, Vec2, pos2};

use crate::ui::adjust::AdjustContext;
use crate::ui::adjust::AdjustWords;
use crate::ui::adjust::sliders::{Run, editor_group_of, lifted, read, words};
use crate::ui::histogram::{ChannelColor, Histogram, HistogramData, PlotFrame};

/// Threshold Level's range and default.
const THRESHOLD_MIN: f64 = 1.0;
const THRESHOLD_MAX: f64 = 255.0;
const THRESHOLD_DEFAULT: f64 = 128.0;
/// The levels the plot spans, 0 to 255: a level stands at the middle of its slot of the plot's width.
const THRESHOLD_LEVELS: f32 = 256.0;
/// The bins of the plot while the host gives no histogram.
const THRESHOLD_BINS: usize = 256;

/// What a Threshold editor keeps between passes: the level its running gesture began with.
#[derive(Clone, Default)]
struct ThresholdMemory {
    began: Option<f64>,
}

/// Threshold: the image's histogram, the Threshold Level knob on a row directly under it, then the "Threshold Level:"
/// row with the number field after its label (1..=255, default 128, whole numbers).
///
/// - **Histogram:** the bordered plot of [`Histogram`], display only: it takes no press and draws no line at the level.
///   AccessKit names it "Histogram".
/// - **Knob:** one triangle, tip up, under the level's place in the plot: level 1 under bin 1 and 255 under the last
///   bin, whatever the width. A drag moves it by the pointer's travel and stops at the ends, a press off it jumps it
///   there, a double click sets the default; focused, the arrows, Page keys, Home and End step it. AccessKit names it
///   "Threshold Level", as the field.
/// - **Field:** the row starts at the editor's start edge, its label ends with a colon and the field follows it at
///   its own width. It takes typed whole numbers in the range, the arrows, the wheel and a scrub of its label.
///
/// A drag, a typed number or a reset is one gesture of the level.
#[must_use = "show the editor with `show`"]
#[derive(Pattern)]
pub struct ThresholdEditor<'a> {
    label: Label,
    level: Bind<'a, f64>,
    histogram: Option<&'a HistogramData>,
    context: AdjustContext,
}

impl<'a> ThresholdEditor<'a> {
    /// The editor named `label` of `level` (1..=255).
    pub fn new(label: impl Into<Label>, level: Bind<'a, f64>) -> Self {
        Self { label: label.into(), level, histogram: None, context: AdjustContext::dialog(true) }
    }

    /// The image's histogram; an empty plot without it.
    pub fn histogram(mut self, data: &'a HistogramData) -> Self {
        self.histogram = Some(data);
        self
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the editor and returns this pass's edit of the level.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        let ThresholdEditor { label, mut level, histogram, context } = self;
        let words = words(ui);
        let mut edit = None;
        let group = FieldGroup::new(label).labels(LabelScheme::Inline);
        let shown = editor_group_of(ui, group, context, |ui, cx| {
            let now = read(&mut level, cx).unwrap_or(THRESHOLD_DEFAULT).clamp(THRESHOLD_MIN, THRESHOLD_MAX);
            let mut run = Run::start(&mut level, context, now, cx.memory::<ThresholdMemory>().began);
            let plot = ThresholdPlot::new(Bind::given(now).reset(THRESHOLD_DEFAULT));
            let knob = match histogram {
                Some(data) => plot.histogram(data),
                None => plot,
            }
            .show(ui);
            run.push(cx, ended_whole(knob), |_, x| *x);
            let name = words.threshold_level.clone();
            let typed = Field::new(name.clone()).show(ui, |ui, _| {
                NumberField::new(name.clone(), Bind::given(Some(now)).reset(Some(THRESHOLD_DEFAULT)))
                    .range(THRESHOLD_MIN..=THRESHOLD_MAX)
                    .step(1.0)
                    .snap_typed(true)
                    .commit_decimals(0)
                    .scrub_by_label()
                    .show(ui)
                    .edit
            });
            if let Some(typed) = typed.inner {
                run.push(cx, ended_whole(typed.map(move |x| x.unwrap_or(now))), |_, x| *x);
            }
            cx.memory::<ThresholdMemory>().began = run.began();
            edit = Some(run.finish());
        });
        lifted(edit, shown.output)
    }
}

/// `edit` with the level that ends it (a commit or a set) whole and in the range; a running drag's proposals stay as
/// the control made them, which it compares with what it is shown.
fn ended_whole(mut edit: EditResponse<f64>) -> EditResponse<f64> {
    edit.events = std::mem::take(&mut edit.events)
        .into_iter()
        .map(|event| match event {
            EditEvent::Commit { .. } | EditEvent::Set { .. } => event.map(|x| x.round().clamp(THRESHOLD_MIN, THRESHOLD_MAX)),
            running => running,
        })
        .collect();
    edit
}

/// The style of a Threshold plot: the height of its knob row and the width it asks for.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct ThresholdPlotStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The height of the knob row: its thumb, so the row touches the plot.
    row: f32,
    /// The width the plot asks for when the parent offers none.
    width: f32,
    /// The frame of the plot, whose edge the data lies inside.
    frame: PlotFrame,
}

/// The histogram of a Threshold editor with the level's knob row directly under it.
///
/// The plot is laid over the knob's travel so that the knob at level `l` stands under the middle of slot `l` of the
/// 256 the plot's data spans inside its edge: level 1 a slot and a half inside the data's left end and 255 half a
/// slot inside its right end, as near as the pixel grid the plot's edge lies on lets, at any width. The row is
/// declared before the plot, as a levels editor declares its input row: the plot is placed by the row's travel.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub(crate) struct ThresholdPlot<'a> {
    #[common]
    common: Common,
    level: Bind<'a, f64>,
    /// The image's histogram; without it the plot is empty.
    #[prop]
    histogram: Option<&'a HistogramData>,
}

impl<'a> ThresholdPlot<'a> {
    /// The plot and knob of `level` (1..=255).
    pub(crate) fn new(level: Bind<'a, f64>) -> Self {
        ThresholdPlot { common: Common::new(), level, histogram: None }
    }

    /// The plot over `data`: display only, with its edge.
    fn plot<'c>(words: &AdjustWords, data: &'c HistogramData) -> Histogram<'c> {
        Histogram::new(words.histogram.clone(), data).bordered()
    }

    /// The knob row showing `level`: one thumb, which a double click sets to the default and which stands at the
    /// default while the level is mixed. The row is named as the level's field, so the thumb reads by that name and its edits carry it: one value, two ways to set it.
    fn knob<'c>(words: &AdjustWords, level: Option<f64>) -> ThumbRow<'c, 1> {
        let bind = Bind::given([level.map_or(Mixed::Mixed, Mixed::Same)]);
        ThumbRow::new(bind, THRESHOLD_MIN..=THRESHOLD_MAX)
            .step(1.0)
            .thumbs([Thumb::new("").reset(THRESHOLD_DEFAULT).unset_at(THRESHOLD_DEFAULT)])
            .label(words.threshold_level.clone())
            .ltr_axis()
    }
}

/// The horizontal span of the plot's data over a knob `travel` (level 1 at its start, 255 at its end): 256 slots,
/// each level under the middle of its own.
fn data_span(travel: Rangef) -> Rangef {
    let slot = |level: f64| (level as f32 + 0.5) / THRESHOLD_LEVELS;
    let width = travel.span() / (slot(THRESHOLD_MAX) - slot(THRESHOLD_MIN));
    let left = travel.min - slot(THRESHOLD_MIN) * width;
    Rangef::new(left, left + width)
}

impl Component for ThresholdPlot<'_> {
    const ROLE: Role = Role::PASS_THROUGH;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ThresholdPlotStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, _: ThresholdPlotStyleKey) -> ThresholdPlotStyle {
        ThresholdPlotStyle { metrics: Metrics::new(), row: cx.control().icon, width: cx.tokens.size.plot.width, frame: PlotFrame::new(cx) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let words = cx.words::<AdjustWords>();
        let width = cx.room.unwrap_or(cx.style.width);
        let empty = HistogramData::tone(&[0u32; THRESHOLD_BINS][..], ChannelColor::Channel(DataChannel::Luma));
        let mut plot = Self::plot(&words, self.histogram.unwrap_or(&empty));
        let plot = cx.child("plot", &mut plot, Proposal::Width(width)).y;
        Vec2::new(width, plot + cx.style.row)
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.level.reborrow())
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<AdjustWords>();
        let shown = cx.value().copied();
        let rect = cx.rect;
        // Leave the plot's edge and the partial bins beyond both endpoints room even
        // when a wide plot makes those bins wider than half the thumb. The row then
        // reserves the thumb's own margins, and its measured travel sets the plot.
        let scale = cx.response.ctx.pixels_per_point();
        let inside = cx.style.frame.inside(rect, scale);
        let slot = inside.width() / THRESHOLD_LEVELS;
        let row = Rect::from_min_max(
            pos2(inside.left() + 1.5 * slot, (rect.bottom() - cx.style.row).max(rect.top())),
            pos2(inside.right() - 0.5 * slot, rect.bottom()),
        );
        let knob = ui.child("knob", row, Self::knob(&words, shown));
        let empty = HistogramData::tone(&[0u32; THRESHOLD_BINS][..], ChannelColor::Channel(DataChannel::Luma));
        // The plot's edge takes its place outside the data, held inside the component.
        let data = Rect::from_x_y_ranges(data_span(knob.travel), rect.top()..=row.top());
        let framed = cx.style.frame.around(data, scale).x_range();
        let plot = Rect::from_x_y_ranges(framed.intersection(rect.x_range()), rect.top()..=row.top());
        let _ = ui.child("plot", plot, Self::plot(&words, self.histogram.unwrap_or(&empty)));
        cx.adopt(&knob.edit, &shown.unwrap_or(THRESHOLD_DEFAULT), |value, mine| {
            if let Some(&level) = value[0].same() {
                *mine = level;
            }
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f64> {
        cx.edit_response()
    }
}

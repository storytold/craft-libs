//! Threshold: its editor.

use craft_behavior::{Metrics, Mixed, PointerButton, Proposal, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, PaintUi, Pattern, Props as _, Remember as _, Role, Show as _, Sizing,
    WordSetCx as _, colon_of,
};
use craft_ui::display::Text;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{FocusRequest, is_focused};
use craft_ui::runtime::frame::request_repaint;
use craft_ui::runtime::pointer::press_state;
use craft_ui::runtime::words::CommonWords;
use craft_ui::style::{ComponentStyle, DataChannel, StyleCx};
use craft_ui::text::NumberField;
use craft_ui::value_drag::{Follow, Thumb, ThumbRow};
use egui::{Rect, Ui, Vec2, pos2};

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField};
use crate::ui::histogram::{ChannelColor, Histogram, HistogramData, HistogramScale};

/// Threshold Level's range and default.
const THRESHOLD_MIN: f64 = 1.0;
const THRESHOLD_MAX: f64 = 255.0;
const THRESHOLD_DEFAULT: f64 = 128.0;
/// The levels a histogram spans, whatever the number of its bins, and the bins of the plot while the host gives no
/// histogram.
const THRESHOLD_BINS: usize = 256;

/// What a Threshold editor keeps between passes: the level its running gesture began with.
#[derive(Clone, Default)]
struct ThresholdMemory {
    began: Option<f64>,
}

/// Threshold: the image's histogram with a line across it at the level, and the Threshold Level (1..=255, default 128,
/// whole numbers).
///
/// The histogram is the bordered plot of [`Histogram`] with an accent cut at the level; AccessKit names it "Histogram".
///
/// - **In a dialog** ([`AdjustContext::dialog`]): the "Threshold Level:" number field stands on top, centred over the
///   histogram; the histogram draws every level as a bar of its own with the tallest at the top of the plot; directly
///   under it a track as wide as the plot carries one knob at the level's place in the histogram. A drag of the knob
///   or a press on the track sets the level, and a double click on the knob resets it. The field takes the focus with
///   its text selected when the editor is first shown, so typing replaces the level and the arrows step it, and
///   takes it again when a drag of the knob or a press on the track ends.
/// - **In the Properties panel** ([`AdjustContext::properties`]): the histogram, then the Threshold Level row, which
///   behaves as an [`AdjustSliders`](super::super::AdjustSliders) row.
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
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut level, cx).unwrap_or(THRESHOLD_DEFAULT).clamp(THRESHOLD_MIN, THRESHOLD_MAX);
            let empty = HistogramData::tone(&[0u32; THRESHOLD_BINS][..], ChannelColor::Channel(DataChannel::Luma));
            // A histogram without bins is no histogram: the plot and the knob's row keep every level's place.
            let data = histogram.filter(|data| data.bin_count() > 0).unwrap_or(&empty);
            if context.is_dialog() {
                // The dialog's plot stands the tallest bar at its top, whatever scale the host's data asks for.
                let data = &data.clone().scale(HistogramScale::Full);
                let mut run = Run::start(&mut level, context, now, cx.memory::<ThresholdMemory>().began);
                let shown =
                    ThresholdLevel::new(words.threshold_level.clone(), Bind::given(now), words.histogram.clone(), data).focus_field().show(ui);
                run.push(cx, shown, |_, x| *x);
                cx.memory::<ThresholdMemory>().began = run.began();
                edit = Some(run.finish());
                return;
            }
            let _ = Histogram::new(words.histogram.clone(), data).bordered().cuts(&[(now as f32, ChannelColor::Accent)]).show(ui);
            let row = AdjustField::new("level", words.threshold_level.clone(), THRESHOLD_MIN..=THRESHOLD_MAX, THRESHOLD_DEFAULT);
            let mut run = Run::start(&mut level, context, now, cx.memory::<ThresholdMemory>().began);
            run.slider_row(ui, cx, &row, now, |_, x| x);
            cx.memory::<ThresholdMemory>().began = run.began();
            edit = Some(run.finish());
        });
        lifted(edit, shown.output)
    }
}

/// The level a knob at row position `x` has, and the row position of a level: the knob's row runs over the levels of
/// the plot, so a level is its own position.
fn same(_: &[f64], x: f64) -> f64 {
    x
}

/// The style of the dialog's Threshold Level: the heights of its rows and the width it asks for.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct ThresholdLevelStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The height of the field row.
    field: f32,
    /// The height of the knob's track: its knob, so the track touches the plot.
    track: f32,
    /// The width asked for when the parent offers none.
    width: f32,
}

/// Whether the field has asked for the focus: it does once, in the first pass that shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Focused(bool);

/// Where the pointer's hold of the knob's row stands: when it ends, the field takes the focus again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Handoff {
    /// The pointer holds nothing of the row.
    #[default]
    Idle,
    /// The pointer drags the knob or presses the track.
    Held,
    /// The hold ended in the last pass: the field asks for the focus in this one.
    Owed,
}

/// The dialog form of Threshold: the level's field over the histogram and the knob's track under it.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub(crate) struct ThresholdLevel<'a> {
    #[common]
    common: Common,
    level: Bind<'a, f64>,
    /// The histogram's accessible name.
    plot_label: Label,
    data: &'a HistogramData,
    /// The field takes the focus, its text selected, in the first pass that shows it and again when the pointer lets
    /// the knob go: a dialog's editor.
    #[prop(flag, vis = "pub(crate)")]
    focus_field: bool,
    /// The sizes of the caption and of the field, as they measure themselves.
    row_sizes: [Vec2; 2],
    /// The field was shown in this pass.
    shown: bool,
    /// The pointer's hold of the knob as this pass leaves it.
    handoff: Handoff,
}

impl<'a> ThresholdLevel<'a> {
    pub(crate) fn new(label: Label, level: Bind<'a, f64>, plot_label: Label, data: &'a HistogramData) -> Self {
        ThresholdLevel {
            common: Common::new(),
            level,
            plot_label,
            data,
            focus_field: false,
            row_sizes: [Vec2::ZERO; 2],
            shown: false,
            handoff: Handoff::Idle,
        }
        .label(label)
    }

    /// The caption before the field: the label and the language's colon, unless the label ends in one.
    fn caption(label: &str, words: &CommonWords) -> Text {
        let text = if label.ends_with([':', '\u{ff1a}']) { label.to_owned() } else { format!("{label}{}", colon_of(words)) };
        Text::new(text)
    }

    /// The level's number field.
    fn field<'c>(label: &str, level: f64) -> NumberField<'c> {
        NumberField::new(label.to_owned(), Bind::given(Mixed::Same(Some(level))))
            .range(THRESHOLD_MIN..=THRESHOLD_MAX)
            .step(1.0)
            .snap_typed(true)
            .commit_decimals(0)
            .select_on_focus()
            .sizing(Sizing::Content)
    }

    /// The histogram: every level a bar, the tallest at the top, the cut at `level`.
    fn plot<'c>(&self, data: &'c HistogramData, cuts: &'c [(f32, ChannelColor)]) -> Histogram<'c> {
        Histogram::new(self.plot_label.clone(), data).bordered().bars().cuts(cuts)
    }

    /// The knob's row over the levels of the plot: its travel spans all of them, however many bins the histogram
    /// has, so every level has a place and the knob stands where the plot draws its level. The wheel over the row
    /// steps the knob whatever holds the focus, as it does over a dialog's slider.
    fn track<'c>(label: &str, level: f64) -> ThumbRow<'c, 1> {
        let thumb = Thumb::new(label.to_owned()).follows(&(THRESHOLD_MIN..=THRESHOLD_MAX), 1.0, Follow::new(same, same)).reset(THRESHOLD_DEFAULT);
        ThumbRow::new(Bind::given([Mixed::Same(level)]), -0.5..=THRESHOLD_BINS as f64 - 0.5).thumbs([thumb]).wheel_on_hover().ltr_axis()
    }

    /// Where a plot of `bins` bins draws `level`, in bins: the plot spans the levels, so a level stands at the same
    /// share of the width whatever the number of bins, and is its own bin when the histogram has one bin a level.
    fn cut(level: f64, bins: usize) -> f32 {
        ((level + 0.5) * bins as f64 / THRESHOLD_BINS as f64 - 0.5) as f32
    }
}

impl Component for ThresholdLevel<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ThresholdLevelStyle;
    type Output = EditResponse<f64>;

    fn style(cx: &StyleCx<'_>, _: ThresholdLevelStyleKey) -> ThresholdLevelStyle {
        let control = cx.control();
        ThresholdLevelStyle { metrics: Metrics::new().gap(control.gap), field: control.height, track: control.icon, width: cx.tokens.size.plot.width }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let width = cx.room.unwrap_or(cx.style.width);
        let level = cx.value().copied().unwrap_or(THRESHOLD_DEFAULT);
        let label = cx.resolved.label;
        let caption = cx.child("caption", &mut Self::caption(label, &cx.words::<CommonWords>()), Proposal::Ideal);
        let field = cx.child("field", &mut Self::field(label, level), Proposal::Ideal);
        self.row_sizes = [caption, field];
        let plot = cx.child("plot", &mut self.plot(self.data, &[]), Proposal::Width(width)).y;
        let style = cx.style;
        Vec2::new(width, style.field.max(field.y) + style.metrics.gap + plot + style.track)
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.level.reborrow())
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let level = cx.value().copied().unwrap_or(THRESHOLD_DEFAULT);
        let label = cx.resolved.label;
        let rect = cx.rect;
        let [caption, field] = self.row_sizes;
        let row_height = style.field.max(field.y);
        let track_rect = Rect::from_min_max(pos2(rect.left(), (rect.bottom() - style.track).max(rect.top())), rect.max);
        let plot_top = (rect.top() + row_height + style.metrics.gap).min(track_rect.top());

        // The caption and the field stand side by side in reading order, centred over the plot: the plot spans the
        // knob's travel, which is the row less half a knob at each end, so its centre is the row's. The field is
        // declared first, so it is the first stop.
        let gap = style.metrics.gap;
        let field_width = field.x.min((rect.width() - gap).max(0.0));
        let caption_width = caption.x.min((rect.width() - gap - field_width).max(0.0));
        let start = (rect.center().x - (caption_width + gap + field_width) / 2.0).max(rect.left());
        let cell = |x: f32, size: Vec2, width: f32| {
            let height = size.y.min(row_height);
            Rect::from_min_size(pos2(x, rect.top() + (row_height - height) / 2.0), Vec2::new(width, height))
        };
        let (caption_x, field_x) = if cx.flow.is_rtl() { (start + field_width + gap, start) } else { (start, start + caption_width + gap) };
        ui.child("caption", cell(caption_x, caption, caption_width), Self::caption(label, &cx.words::<CommonWords>()));
        let number = Self::field(label, level);
        // A dialog's field takes the focus in the first pass that shows it, and in the pass after the pointer let the
        // knob go, so typing goes on from the level the pointer set: its text is then selected.
        // A press in this pass keeps the focus it moves: the handoff gives way to it, as a slider's does.
        let held = cx.recall::<Handoff>();
        let owed = held == Handoff::Owed && press_state(&cx.response.ctx).press.is_none();
        let takes = self.focus_field && (!cx.recall::<Focused>().0 || owed);
        let number = if takes { number.request_focus(FocusRequest::Take) } else { number };
        let typed = ui.child("field", cell(field_x, field, field_width), number);
        self.shown = true;

        // The row is declared before the plot, which spans its travel: every level's bar stands over the knob's place
        // for it.
        let track = ui.child("track", track_rect, Self::track(label, level));
        // A press on the track moves the knob without a drag, so the hold is the knob's drag or a primary press that
        // went down on the row, for as long as a button is down. The hold hands the focus on only from the knob: a
        // press the row did not take leaves the focus where it is.
        let ctx = &cx.response.ctx;
        let press = press_state(ctx);
        let pressed = press.press.is_some_and(|start| start.button == PointerButton::Primary && track_rect.contains(start.origin));
        let holds = track.held.is_some() || pressed || (held == Handoff::Held && !press.buttons.is_empty());
        self.handoff = match (holds, held) {
            (true, _) => Handoff::Held,
            (false, Handoff::Held) if self.focus_field && is_focused(ctx, track.edit.response.id) => {
                request_repaint(ctx);
                Handoff::Owed
            }
            _ => Handoff::Idle,
        };
        let plot = Rect::from_x_y_ranges(track.travel, plot_top..=track_rect.top());
        let cuts = [(Self::cut(level, self.data.bin_count()), ChannelColor::Accent)];
        ui.child("plot", plot, self.plot(self.data, &cuts));

        cx.adopt(&track.edit, &level, |value, mine| {
            if let Some(&value) = value[0].same() {
                *mine = value;
            }
        });
        cx.adopt(&typed.edit, &level, |value, mine| {
            if let Some(value) = value {
                *mine = *value;
            }
        });
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> EditResponse<f64> {
        if self.shown {
            *cx.memory::<Focused>() = Focused(true);
            *cx.memory::<Handoff>() = self.handoff;
        }
        cx.edit_response()
    }
}

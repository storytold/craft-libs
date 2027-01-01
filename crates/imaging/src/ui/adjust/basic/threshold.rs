//! Threshold: its editor.

use craft_ui::contract::{Bind, EditResponse, Pattern, Remember as _, Show as _};
use craft_ui::runtime::env::Label;
use craft_ui::style::DataChannel;
use craft_ui::text::RangeAlert;
use egui::Ui;

use crate::ui::adjust::sliders::{Run, editor_group, lifted, read, words};
use crate::ui::adjust::{AdjustContext, AdjustField};
use crate::ui::histogram::{ChannelColor, Histogram, HistogramData};

/// Threshold Level's range and default.
const THRESHOLD_MIN: f64 = 1.0;
const THRESHOLD_MAX: f64 = 255.0;
const THRESHOLD_DEFAULT: f64 = 128.0;
/// The bins of the plot while the host gives no histogram.
const THRESHOLD_BINS: usize = 256;

/// What a Threshold editor keeps between passes: the level its running gesture began with.
#[derive(Clone, Default)]
struct ThresholdMemory {
    began: Option<f64>,
}

/// Threshold: the image's histogram with a line across it at the level, then the Threshold Level row (1..=255, default 128,
/// whole numbers).
///
/// The histogram is the bordered plot of [`Histogram`] with an accent cut at the level; AccessKit names it "Histogram".
/// The row behaves as an [`AdjustSliders`](super::super::AdjustSliders) row.
///
/// Shown with [`show_reporting`](Self::show_reporting), the row's field takes whole numbers in both contexts: a value
/// typed outside 1..255 or with a fraction is held to the range, rounded half up, and reported for the host's range
/// alert, and the Enter that committed it stays with the field so the host's alert comes before an enclosing dialog's
/// default button. A slider drag or a step is never reported.
///
/// In the dialog ([`AdjustContext::dialog`]) typing takes no letters, `x` and `X` included (`*` multiplies); an
/// emptied field keeps its value and Shift+Up and Shift+Down go to the next multiple of 10. Shown with
/// [`show`](Self::show), which has no report, the dialog's field holds a typed value to the range and rounds it
/// without keeping the Enter.
///
/// In the Properties panel ([`AdjustContext::properties`]) the field also reads text the way a Threshold layer's does:
/// - typed text keeps its leading number ("3abc" is 3) and a leading `+` is the number's sign ("+9" is 9); text with
///   no number ("abc") keeps the value;
/// - an emptied field commits 1, with no report;
/// - Up and Down add 1 and Shift+Up and Shift+Down 10 to the value as it is, held to the range, with no report.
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

    /// Shows the editor and returns this pass's edit of the level. There is no report, so in the dialog the Enter that
    /// commits a level typed out of range or with a fraction is not kept for an alert: it reaches the dialog's default
    /// button as any Enter does.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        self.show_with(ui, false).edit
    }

    /// Shows the editor and returns this pass's edit of the level with the range alert of a level typed out of range or
    /// with a fraction. The Enter that committed such a level stays with the field, so the host shows its alert before
    /// an enclosing dialog's default button acts.
    pub fn show_reporting(self, ui: &mut Ui) -> ThresholdOutput {
        self.show_with(ui, true)
    }

    /// Shows the editor; `reporting` is whether the caller reads the range alert.
    fn show_with(self, ui: &mut Ui, reporting: bool) -> ThresholdOutput {
        let ThresholdEditor { label, mut level, histogram, context } = self;
        let words = words(ui);
        let mut edit = None;
        let mut out_of_range = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let now = read(&mut level, cx).unwrap_or(THRESHOLD_DEFAULT).clamp(THRESHOLD_MIN, THRESHOLD_MAX);
            let empty = HistogramData::tone(&[0u32; THRESHOLD_BINS][..], ChannelColor::Channel(DataChannel::Luma));
            let data = histogram.unwrap_or(&empty);
            let _ = Histogram::new(words.histogram.clone(), data).bordered().cuts(&[(now as f32, ChannelColor::Accent)]).show(ui);
            let row = level_field(words.threshold_level.clone(), context, reporting);
            let mut run = Run::start(&mut level, context, now, cx.memory::<ThresholdMemory>().began);
            run.slider_row(ui, cx, &row, now, |_, x| x);
            cx.memory::<ThresholdMemory>().began = run.began();
            out_of_range = run.take_out_of_range();
            edit = Some(run.finish());
        });
        ThresholdOutput { edit: lifted(edit, shown.output), out_of_range }
    }
}

/// The Threshold Level row: the dialog's, which takes no typed letters and takes whole numbers where the caller reads
/// the report (`reporting`), or a layer's in the Properties panel, which takes whole numbers, reads a leading number
/// and a `+` as its sign, commits 1 when emptied and steps from the value as it is.
fn level_field(label: Label, context: AdjustContext, reporting: bool) -> AdjustField {
    let field = AdjustField::new("level", label, THRESHOLD_MIN..=THRESHOLD_MAX, THRESHOLD_DEFAULT);
    if context.is_dialog() {
        // A whole-only field keeps the Enter of a reported commit for the host's alert; without a report to read, that
        // Enter would be lost to the dialog's default button for nothing.
        let field = field.refuses_typed_letters();
        if reporting { field.whole_only() } else { field }
    } else {
        field.whole_only().reads_leading_number().reads_plus_as_sign().steps_from_value().empty_as(THRESHOLD_MIN)
    }
}

/// What [`ThresholdEditor::show_reporting`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct ThresholdOutput {
    /// The pass's edit of the level, as [`ThresholdEditor::show`] returns it.
    pub edit: EditResponse<f64>,
    /// A level typed outside 1..255 or with a fraction, held to the range and rounded, in the pass it committed. The
    /// host shows the range alert. Never for an emptied field, a slider drag or a step.
    pub out_of_range: Option<RangeAlert>,
}

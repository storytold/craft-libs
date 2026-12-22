//! [`LevelsEditor`]: a levels adjustment's histogram, input thumbs and fields, output bar, thumbs
//! and fields, editing one channel's [`Levels`].

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::ops::RangeInclusive;

use craft_behavior::{Metrics, Mixed, Proposal, Sense, decimals_for_step};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Outcome, PaintUi, Props as _, Remember as _, Role, Sizing,
    WordSetCx as _,
};
use craft_ui::display::{Shade, Text};
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::style::{ComponentStyle, DataChannel, DataColor, StyleCx, TypeRole};
use craft_ui::text::{NumberField, RangeAlert};
use craft_ui::value_drag::{Follow, Order, RowOp, RowRules, Thumb, ThumbOp, ThumbRow, TrackFace};
use egui::{Color32, Id, Rect, Response, Vec2, pos2};

use super::style::tones;
use crate::ui::curve::ToneRamp;
use crate::ui::histogram::{ChannelColor, Histogram, HistogramData, LevelRange, PlotHeight, QuarterGuides, StaleMark};

/// One channel's levels: the input black and white points with the gamma between them, and the
/// output black and white points.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Levels {
    /// The input black point.
    pub in_black: f64,
    /// The midtone gamma: above 1 brightens.
    pub gamma: f64,
    /// The input white point.
    pub in_white: f64,
    /// Output black; above `out_white` it inverts.
    pub out_black: f64,
    /// The output white point.
    pub out_white: f64,
}

/// Levels are equal when every value is, an unset (NaN) value equal to another: the edit
/// machinery compares values to tell a change from none, and a value that is never equal to
/// itself reads as an outside change of every gesture.
impl PartialEq for Levels {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: f64, b: f64| a == b || (a.is_nan() && b.is_nan());
        same(self.in_black, other.in_black)
            && same(self.gamma, other.gamma)
            && same(self.in_white, other.in_white)
            && same(self.out_black, other.out_black)
            && same(self.out_white, other.out_white)
    }
}

impl Levels {
    /// The levels that change nothing on `range`: the input and output ends at its ends, gamma 1.
    pub fn identity(range: RangeInclusive<f64>) -> Self {
        let (start, end) = range.into_inner();
        Self { in_black: start, gamma: 1.0, in_white: end, out_black: start, out_white: end }
    }

    /// Levels of the given values.
    pub fn new(in_black: f64, gamma: f64, in_white: f64, out_black: f64, out_white: f64) -> Self {
        Self { in_black, gamma, in_white, out_black, out_white }
    }

    fn input(&self) -> [Mixed<f64>; 3] {
        Mixed::each([self.in_black, self.gamma, self.in_white])
    }

    fn output(&self) -> [Mixed<f64>; 2] {
        Mixed::each([self.out_black, self.out_white])
    }

    /// The levels with the input values `row` gives; a part that is mixed keeps its value.
    fn with_input(mut self, row: &[Mixed<f64>; 3]) -> Self {
        for (slot, part) in [&mut self.in_black, &mut self.gamma, &mut self.in_white].into_iter().zip(row) {
            if let Some(&value) = part.same() {
                *slot = value;
            }
        }
        self
    }

    /// The levels with the output values `row` gives; a part that is mixed keeps its value.
    fn with_output(mut self, row: &[Mixed<f64>; 2]) -> Self {
        for (slot, part) in [&mut self.out_black, &mut self.out_white].into_iter().zip(row) {
            if let Some(&value) = part.same() {
                *slot = value;
            }
        }
        self
    }
}

impl Levels {
    /// The output for the input `x`: `x` is normalised to the input ends and clamped, raised to `1/gamma` and mapped to
    /// the output ends.
    ///
    /// The gamma thumb sits at `t = 0.5^gamma` between the input ends, so the output there is halfway between the
    /// output ends. Input ends that meet give the output black for every `x`, as does a value that is not finite.
    pub fn transfer_at(&self, x: f64) -> f64 {
        let span = self.in_white - self.in_black;
        if !(x.is_finite() && span.is_finite() && self.gamma.is_finite()) || span == 0.0 {
            return self.out_black;
        }
        let t = ((x - self.in_black) / span).clamp(0.0, 1.0);
        self.out_black + (self.out_white - self.out_black) * t.powf(1.0 / self.gamma)
    }
}

/// One of the five values of [`Levels`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum LevelsPart {
    /// The input black point.
    InBlack,
    /// The midtone gamma.
    Gamma,
    /// The input white point.
    InWhite,
    /// The output black point.
    OutBlack,
    /// The output white point.
    OutWhite,
}

/// Which input end an Alt (Option) drag is moving, for the host's clipping view
/// ([`LevelsEditorOutput::clipping`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LevelsClip {
    /// The input black thumb: show what clips to black.
    Shadows,
    /// The input white thumb: show what clips to white.
    Highlights,
}

craft_ui::words! {
    /// The editor's texts, whole phrases in the installed language unless set. Each thumb and the
    /// field under it share a name: one value, two ways to set it.
    #[non_exhaustive]
    pub struct LevelsWords {
        /// The histogram's accessible name.
        histogram: "levels.histogram" = "Histogram";
        /// The caption over the histogram and the input row.
        input: "levels.input" = "Input Levels";
        /// The caption over the output bar.
        output: "levels.output" = "Output Levels";
        /// The input black thumb and field.
        in_black: "levels.inBlack" = "Input black";
        /// The gamma thumb and field.
        gamma: "levels.gamma" = "Gamma";
        /// The input white thumb and field.
        in_white: "levels.inWhite" = "Input white";
        /// The output black thumb and field.
        out_black: "levels.outBlack" = "Output black";
        /// The output white thumb and field.
        out_white: "levels.outWhite" = "Output white";
    }
}

/// Gamma's step, on its thumb and in its field.
const GAMMA_STEP: f64 = 0.01;

/// The points of the transfer line, both range ends included: 96 straight steps across the plot.
const TRANSFER_SAMPLES: usize = 97;

/// How far inside the black and white thumbs a gamma drag keeps its thumb, as a fraction of the
/// span between them: it never passes them, and the gamma stays finite.
const GAMMA_T: f64 = 1e-6;

/// The input level the gamma thumb sits at: the level that maps to 50 % grey. `values` are the
/// input row's (black, gamma, white).
pub(crate) fn gamma_at(values: &[f64], gamma: f64) -> f64 {
    let (black, white) = (values[0], values[2]);
    black + (white - black) * 0.5f64.powf(gamma)
}

/// The gamma that puts its thumb at input level `x`.
pub(crate) fn gamma_from(values: &[f64], x: f64) -> f64 {
    let (black, white) = (values[0], values[2]);
    let t = ((x - black) / (white - black).max(f64::MIN_POSITIVE)).clamp(GAMMA_T, 1.0 - GAMMA_T);
    t.ln() / 0.5f64.ln()
}

/// When a levels editor shows its number fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LevelsFields {
    /// The fields always show.
    #[default]
    Always,
    /// The fields never show.
    Never,
    /// Each thumb's value prints beside it; a double click or Enter on a thumb opens the five fields, and a commit,
    /// Escape or blur closes them.
    OnDemand,
}

/// How far the output thumbs may travel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LevelsOutputs {
    /// The output thumbs may cross.
    #[default]
    Cross,
    /// Each output thumb stops the minimum gap short of the other on its starting side.
    KeepSides,
}

/// The style of a levels editor: the heights of its rows, the width it asks for and the light end of the
/// output bar.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct LevelsEditorStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The height of a caption.
    caption: f32,
    /// The height of the input thumb row: its thumbs, so the gap under them is the one gap of the editor.
    row: f32,
    /// The height of the output row: its thumbs and the bar they hang from.
    bar_row: f32,
    /// The height of a row of fields.
    fields: f32,
    /// The height of the row that prints each thumb's value beside it ([`LevelsFields::OnDemand`]).
    value_row: f32,
    /// The width the editor asks for when the parent offers none.
    width: f32,
    /// The light end of the output bar: the channel's bar colour.
    bar: Color32,
}

/// What a levels editor reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct LevelsEditorOutput {
    /// The editor's edit: a thumb's drag, a field's typing or scrub, a key, a reset.
    pub edit: EditResponse<Levels>,
    /// Which input end an Alt drag moves now, for the host's clipping view (Photoshop's Alt-drag on
    /// the black or white input thumb); `None` otherwise.
    pub clipping: Option<LevelsClip>,
    /// A field holds a draft that is no number: the field keeps it, marked invalid, and takes the focus back when it
    /// leaves, until the draft reads as a number or Escape puts the value back. A host holds what would take the focus
    /// elsewhere (a switch of the channel edited) and may say why.
    pub invalid: bool,
    /// A value typed in a field committed outside the field's range and was held to it, in the pass it committed
    /// (Enter, Tab, focus loss): which field, and the range in effect in that pass (an input end's stops the gap short
    /// of the other end, as does an output's under [`LevelsOutputs::KeepSides`]). The levels hold the nearest value either way; a host may say so. Never for arrow keys, the
    /// wheel, a scrub or a thumb's drag or keys. The kept value is the one the editor proposes to its binding; a
    /// binding that refuses or changes the edit holds its own value, which the host reads from its levels.
    pub out_of_range: Option<LevelsRangeAlert>,
}

/// A value typed in one of a levels editor's fields that the field held to its range
/// ([`LevelsEditorOutput::out_of_range`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LevelsRangeAlert {
    /// The value the field edits.
    pub part: LevelsPart,
    /// The number typed, the value kept and the range the field held it to in that pass.
    pub alert: RangeAlert,
    /// The field's id, for a host that gives the focus back to it.
    pub field: Id,
}

impl Outcome for LevelsEditorOutput {
    type Value = Levels;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// Edits one channel's [`Levels`] through the edit lifecycle, as PhotoCraft's Levels:
/// `LevelsEditor::new("Levels", Bind::bound(&mut levels)).show(ui)`.
///
/// Top to bottom: the "Input Levels" caption; the channel's histogram with the input row under it
/// (black, gamma and white triangles); the three input fields (black at the start, gamma centred,
/// white at the end); the "Output Levels" caption; a black-to-channel bar with the output row (two
/// triangles) on it; the two output fields. The plot, the two thumb rows and the fields keep this
/// geometry left to right under a right-to-left interface; the captions follow the reading order. The access order is
/// the caption, the input thumb row, the histogram, the input fields, then the output rows: the plot spans the input
/// row's travel, so the row is declared first.
///
/// - The gamma thumb sits at `black + (white − black) · 0.5^gamma` and follows the black and white
///   thumbs; a gamma drag sets `ln t / ln 0.5` of where it is between them, in steps of 0.01 within
///   the [gamma range](Self::gamma_range). The arrows move it the way they point (Right lowers the
///   gamma).
/// - The input ends stay [`min_gap`](Self::min_gap) steps apart; the output ends may cross (output
///   black above white inverts), unless [`outputs`](Self::outputs) is [`LevelsOutputs::KeepSides`]: then each output
///   thumb stops the same gap short of the other on the side it is on, so an inverted pair stays inverted and an
///   upright one upright, dragged or typed.
/// - Each thumb is a Tab stop. A press grabs a thumb where it is, a press off the thumbs moves the
///   nearest one there. A double click sets a thumb's default; Esc cancels a
///   drag.
/// - Each field shows its thumb's value and takes values within the thumb's bounds. With
///   [`LevelsFields::OnDemand`] the field rows print each thumb's value under it instead; a double click or Enter on
///   a thumb opens the five fields with the focus in that thumb's field (the pass after: the open state is the
///   editor's memory), and Enter, Escape or the focus leaving all five closes them. There a double click opens rather
///   than resets (the Reset button resets, as in production).
/// - [`guides`](Self::guides) hands the plot its quarter guides.
/// - While Alt is held during an input black or white drag, [`LevelsEditorOutput::clipping`] says
///   which end, for the host's clipping view; Alt is not the fine scale on those two thumbs.
/// - A [`locked`](Self::locked) part keeps its thumb where it is and disables its field. With
///   [`LevelsFields::Never`] the two field rows are neither measured nor shown. With [`transfer`](Self::transfer) the
///   plot shades the levels outside the input ends and draws the transfer curve ([`Levels::transfer_at`]) over the bars.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct LevelsEditor<'a> {
    #[common]
    common: Common,
    levels: Bind<'a, Levels>,
    /// The levels' range, ascending.
    #[prop(quantity = "levels")]
    range: RangeInclusive<f64>,
    /// The step levels snap to and the fields step by.
    #[prop(quantity = "step")]
    step: f64,
    /// The gamma's range.
    #[prop(quantity = "gamma")]
    gamma_range: RangeInclusive<f64>,
    /// How many steps apart the input ends stay.
    #[prop(quantity = "steps")]
    min_gap: f64,
    /// The edited channel's colour: the light end of the output bar.
    #[style_key]
    #[prop]
    channel: ChannelColor,
    /// What a screen reader reads after the label: the channel ("Red channel").
    #[prop(into)]
    value: Option<Label>,
    /// The channel's histogram; without it the plot is empty.
    #[prop]
    histogram: Option<&'a HistogramData>,
    /// The histogram is older than the image.
    #[prop]
    stale: bool,
    /// Whether the "Input Levels" and "Output Levels" captions show.
    #[prop]
    captions: bool,
    /// When the number fields show.
    #[prop]
    fields: LevelsFields,
    /// Whether the output thumbs may cross.
    #[prop]
    outputs: LevelsOutputs,
    /// The quarter guides handed to the plot.
    #[prop]
    guides: QuarterGuides,
    /// Hands the editor's histogram the kept band and the transfer line.
    #[prop(flag)]
    transfer: bool,
    /// The locked parts, in the order of [`LevelsPart`]; set through [`LevelsEditor::locked`]. A prop, so a lock
    /// change invalidates a reused measure and paint.
    #[prop(name = "locks", vis = "pub(crate)")]
    locks: [bool; 5],
    clip: Option<LevelsClip>,
    /// The width of a levels field and of the gamma field, as the fields measure themselves (`measure`).
    field_widths: [f32; 2],
    /// The open state `paint` worked out for the next pass, which `finish` stores; `None` when nothing painted or
    /// no fields showed.
    next_open: Option<FieldsOpen>,
    /// A shown field holds a draft that is no number ([`LevelsEditorOutput::invalid`]).
    invalid: bool,
    /// A typed value a shown field held to its range in this pass ([`LevelsEditorOutput::out_of_range`]).
    out_of_range: Option<LevelsRangeAlert>,
}

/// What an editor keeps between passes: whether its five fields show ([`LevelsFields::OnDemand`]), and the field a thumb
/// opened them on or a field left with a draft that is no number, which takes the focus in the next pass and in no
/// later one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FieldsOpen {
    open: bool,
    /// The field index ([`opened_field`]) that takes the focus.
    focus: Option<usize>,
}

/// The index among the five fields (the three input fields, then the two output fields) of the field a thumb opened:
/// input thumb `i` opens field `i`, output thumb `j` field `3 + j`, the order `LevelsPart` counts.
fn opened_field(input: Option<usize>, output: Option<usize>) -> Option<usize> {
    input.or(output.map(|j| INPUT_FIELDS + j))
}

/// How many of the five fields are input fields.
const INPUT_FIELDS: usize = 3;

/// The value each of the five fields edits, in field order ([`opened_field`]).
const FIELD_PARTS: [LevelsPart; 5] = [LevelsPart::InBlack, LevelsPart::Gamma, LevelsPart::InWhite, LevelsPart::OutBlack, LevelsPart::OutWhite];

impl<'a> LevelsEditor<'a> {
    /// An editor named `label` ("Levels") of the host's `levels`.
    pub fn new(label: impl Into<Label>, levels: Bind<'a, Levels>) -> Self {
        LevelsEditor {
            common: Common::new(),
            levels,
            range: 0.0..=255.0,
            step: 1.0,
            gamma_range: 0.01..=9.99,
            min_gap: 2.0,
            channel: ChannelColor::Channel(DataChannel::Luma),
            value: None,
            histogram: None,
            stale: false,
            captions: true,
            fields: LevelsFields::default(),
            outputs: LevelsOutputs::default(),
            guides: QuarterGuides::default(),
            transfer: false,
            locks: [false; 5],
            clip: None,
            field_widths: [0.0; 2],
            next_open: None,
            invalid: false,
            out_of_range: None,
        }
        .label(label)
    }

    /// Locks `part`'s thumb and disables its number field; repeated calls lock more parts.
    #[must_use]
    pub fn locked(self, part: LevelsPart) -> Self {
        let mut locks = self.locks;
        locks[part as usize] = true;
        self.locks(locks)
    }

    /// Whether the two field rows take room: the fields, or under `OnDemand` the values that stand in for them.
    fn has_field_rows(&self) -> bool {
        self.fields != LevelsFields::Never
    }

    /// Whether the fields show this pass, `open` being an `OnDemand` editor's remembered state.
    fn fields_shown(&self, open: bool) -> bool {
        match self.fields {
            LevelsFields::Always => true,
            LevelsFields::Never => false,
            LevelsFields::OnDemand => open,
        }
    }

    /// `thumb`, opening the fields on a double click or Enter under `OnDemand`.
    fn opening(&self, thumb: Thumb) -> Thumb {
        if self.fields == LevelsFields::OnDemand { thumb.opens() } else { thumb }
    }

    fn is_locked(&self, part: LevelsPart) -> bool {
        self.locks[part as usize]
    }

    fn ends(&self) -> (f64, f64) {
        (self.range.start().min(*self.range.end()), self.range.start().max(*self.range.end()))
    }

    /// The transfer line's heights for `levels`: [`TRANSFER_SAMPLES`] outputs at inputs evenly spaced over the range,
    /// each normalised over the range to `0..=1` of the plot; none without [`transfer`](Self::transfer).
    fn transfer_heights(&self, levels: &Levels) -> Vec<f32> {
        if !self.transfer {
            return Vec::new();
        }
        let (start, end) = self.ends();
        let span = end - start;
        let last = (TRANSFER_SAMPLES - 1) as f64;
        (0..TRANSFER_SAMPLES)
            .map(|i| {
                let height = (levels.transfer_at(start + i as f64 / last * span) - start) / span;
                if height.is_finite() { height.clamp(0.0, 1.0) as f32 } else { 0.0 }
            })
            .collect()
    }

    /// The kept range of `levels` in the bin positions of a plot of `bins` bins: its edges fall at the input thumbs'
    /// fractions of the range, which the plot spans. Thumbs less than a bin apart keep the bin from the black thumb on.
    /// `None` without [`transfer`](Self::transfer) or bins.
    fn kept(&self, levels: &Levels, bins: usize) -> Option<LevelRange> {
        if !self.transfer || bins == 0 {
            return None;
        }
        let (start, end) = self.ends();
        let fraction = |v: f64| if end > start { ((v - start) / (end - start)).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let n = bins as f32;
        let black = fraction(levels.in_black) * n;
        Some(LevelRange::new(black, (fraction(levels.in_white) * n - 1.0).max(black)))
    }

    /// The input row showing `shown`: black and white ordered a gap apart, the gamma thumb placed by them.
    fn input_row<'c>(&self, words: &LevelsWords, shown: Option<Levels>) -> ThumbRow<'c, 3> {
        let (start, end) = self.ends();
        let gap = self.min_gap * self.step;
        let ordered = |below, above| Order::between(below, above, gap);
        let thumbs = [
            Thumb::new(words.in_black.clone())
                .face(tones::BLACK)
                .order(ordered(None, Some(2)))
                .reset(start)
                .alt_reports()
                .locked(self.is_locked(LevelsPart::InBlack)),
            Thumb::new(words.gamma.clone())
                .face(tones::GRAY)
                .follows(&self.gamma_range, GAMMA_STEP, Follow::new(gamma_at, gamma_from))
                .reset(1.0)
                .unset_at(1.0)
                .falling()
                .locked(self.is_locked(LevelsPart::Gamma)),
            Thumb::new(words.in_white.clone())
                .face(tones::WHITE)
                .order(ordered(Some(0), None))
                .reset(end)
                .alt_reports()
                .locked(self.is_locked(LevelsPart::InWhite)),
        ]
        .map(|thumb| self.opening(thumb));
        let bind = match shown {
            Some(levels) => Bind::given(levels.input()),
            None => Bind::given(Mixed::Mixed),
        };
        ThumbRow::new(bind, self.range.clone()).step(self.step).thumbs(thumbs).label(words.input.clone()).ltr_axis()
    }

    /// The output row showing `shown`, hanging from a black to channel bar.
    fn output_row<'c>(&self, words: &LevelsWords, shown: Option<Levels>, bar: &'c [DataColor; 2]) -> ThumbRow<'c, 2> {
        let (start, end) = self.ends();
        let [black, white] = match self.outputs {
            LevelsOutputs::Cross => [Order::Free; 2],
            LevelsOutputs::KeepSides => kept_sides(shown, self.min_gap * self.step),
        };
        let thumbs = [
            Thumb::new(words.out_black.clone()).face(tones::BLACK).order(black).reset(start).locked(self.is_locked(LevelsPart::OutBlack)),
            Thumb::new(words.out_white.clone()).face(tones::WHITE).order(white).reset(end).locked(self.is_locked(LevelsPart::OutWhite)),
        ]
        .map(|thumb| self.opening(thumb));
        let bind = match shown {
            Some(levels) => Bind::given(levels.output()),
            None => Bind::given(Mixed::Mixed),
        };
        ThumbRow::new(bind, self.range.clone())
            .step(self.step)
            .thumbs(thumbs)
            .track_face(TrackFace::new(ToneRamp::new(bar)))
            .label(words.output.clone())
            .ltr_axis()
    }

    /// The histogram plot over `data` for `levels`, with the transfer line through `transfer`
    /// ([`transfer_heights`](Self::transfer_heights)) when [`transfer`](Self::transfer) is set.
    fn plot<'c>(&self, words: &LevelsWords, data: &'c HistogramData, levels: &Levels, transfer: &'c [f32]) -> Histogram<'c> {
        let mut plot = Histogram::new(words.histogram.clone(), data).height(PlotHeight::Standard).guides(self.guides).bordered();
        if self.stale {
            plot = plot.stale(StaleMark::Mark(Label::Empty));
        }
        if self.transfer {
            plot = plot.transfer(transfer);
        }
        if let Some(kept) = self.kept(levels, data.bin_count()) {
            plot = plot.kept(kept);
        }
        plot
    }

    /// The three input fields (black, gamma, white) showing `base`, with the thumbs at `placed`.
    fn input_fields<'c>(&self, words: &LevelsWords, base: &Levels, placed: [f64; 3]) -> [NumberField<'c>; 3] {
        let labels = [words.in_black.clone(), words.gamma.clone(), words.in_white.clone()];
        let values = [base.in_black, base.gamma, base.in_white];
        std::array::from_fn(|i| {
            let step = if i == 1 { GAMMA_STEP } else { self.step };
            let part = [LevelsPart::InBlack, LevelsPart::Gamma, LevelsPart::InWhite][i];
            let field = self.field(labels[i].clone(), values[i], input_range(self, i, placed), step).enabled(!self.is_locked(part));
            if i == 1 { field.fixed_decimals(decimals_for_step(GAMMA_STEP)) } else { field }
        })
    }

    /// Under closed `OnDemand` fields, each thumb's value in `row` (a field row's rect in the window), as a muted
    /// caption centred under its thumb at `xs` ([`ThumbRowOutput::xs`](craft_ui::value_drag::ThumbRowOutput)).
    /// `values` are each thumb's (value, decimals); a value that is not finite prints nothing. The labels stay inside
    /// the editor, and one with no room beside its neighbour is left out.
    fn show_values(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, LevelsEditor<'_>>, key: &'static str, row: Rect, xs: &[f32], values: &[(f64, usize)]) {
        let units = cx.env.units();
        let text = |&(value, decimals): &(f64, usize)| {
            if value.is_finite() { units.number_ungrouped(value, decimals..=decimals) } else { String::new() }
        };
        let texts: Vec<String> = values.iter().map(text).collect();
        let sizes: Vec<Vec2> = {
            let draw = ui.draw();
            texts.iter().map(|text| draw.layout(&TextRun::new(text.as_str()).role(TypeRole::Caption), f32::INFINITY).size()).collect()
        };
        let rects = value_rects(row, cx.rect.left(), cx.rect.right(), xs, &sizes, cx.style.metrics.gap);
        for (i, (text, rect)) in texts.into_iter().zip(rects).enumerate() {
            if let Some(rect) = rect
                && !text.is_empty()
            {
                ui.child((key, i), rect, Text::new(text).role(TypeRole::Caption).shade(Shade::Muted));
            }
        }
    }

    /// A field named `label` showing `value`, within `range`.
    fn field<'c>(&self, label: Label, value: f64, range: RangeInclusive<f64>, step: f64) -> NumberField<'c> {
        let shown = Some(value).filter(|value| value.is_finite());
        NumberField::new(label, Bind::given(Mixed::Same(shown)))
            .range(range)
            .step(step)
            .snap_typed(true)
            .commit_decimals(decimals_for_step(step))
            .keeps_rejected()
            .ltr_axis()
    }
}

/// The rects of the editor's rows in a room of `size`, from its top left corner.
struct Rows {
    caption_in: Rect,
    plot: Rect,
    input: Rect,
    fields_in: Rect,
    caption_out: Rect,
    output: Rect,
    fields_out: Rect,
}

/// The height of each of the two field rows under `fields`: a row of fields, none, or under `OnDemand` the taller of a
/// row of fields and a row of values, which take turns in it.
// The open state is component memory, which `measure` cannot read: the row is as tall open as closed, so opening the
// fields moves nothing.
fn field_row(fields: LevelsFields, style: &LevelsEditorStyle) -> f32 {
    match fields {
        LevelsFields::Always => style.fields,
        LevelsFields::Never => 0.0,
        LevelsFields::OnDemand => style.fields.max(style.value_row),
    }
}

/// The height of everything but the plot, with the gaps between all rows but the plot and the input row, which touch.
/// The captions and the field rows count only when they show.
fn fixed_height(captions: bool, fields: LevelsFields, style: &LevelsEditorStyle) -> f32 {
    let caption = if captions { style.caption } else { 0.0 };
    let field = field_row(fields, style);
    let field_rows = fields != LevelsFields::Never;
    // The plot with the input row, and the output row; then the two captions and the two field rows.
    let rows = 2.0 + 2.0 * f32::from(u8::from(captions) + u8::from(field_rows));
    2.0 * caption + style.row + style.bar_row + 2.0 * field + style.metrics.gap * (rows - 1.0)
}

/// The orders of the output thumbs under [`LevelsOutputs::KeepSides`]: each stays `gap` short of the other on the side
/// it is on in `shown`. Output black above white is inverted; an equal, unset or mixed pair counts as upright.
fn kept_sides(shown: Option<Levels>, gap: f64) -> [Order; 2] {
    if shown.is_some_and(|levels| levels.out_black > levels.out_white) {
        [Order::between(Some(1), None, gap), Order::between(None, Some(0), gap)]
    } else {
        [Order::between(None, Some(1), gap), Order::between(Some(0), None, gap)]
    }
}

/// The rects of value labels of `sizes`, each centred at its `xs` in `row`, kept inside `left..right` and pushed apart
/// by `gap` in the order of their x. Where they cannot all fit, a label that would still overlap the one before it, or
/// is wider than the room, has no rect.
fn value_rects(row: Rect, left: f32, right: f32, xs: &[f32], sizes: &[Vec2], gap: f32) -> Vec<Option<Rect>> {
    let mut order: Vec<usize> = (0..xs.len()).collect();
    order.sort_by(|a, b| xs[*a].total_cmp(&xs[*b]));
    let mut lefts: Vec<f32> = xs.iter().zip(sizes).map(|(x, size)| (x - size.x / 2.0).min(right - size.x).max(left)).collect();
    let mut end = f32::NEG_INFINITY;
    for &i in &order {
        lefts[i] = lefts[i].max(end);
        end = lefts[i] + sizes[i].x + gap;
    }
    let mut start = f32::INFINITY;
    for &i in order.iter().rev() {
        lefts[i] = lefts[i].min(right - sizes[i].x).min(start - sizes[i].x).max(left);
        start = lefts[i] - gap;
    }
    let mut rects = vec![None; xs.len()];
    let mut end = f32::NEG_INFINITY;
    for &i in &order {
        let size = sizes[i];
        if lefts[i] < end || size.x > right - left {
            continue;
        }
        end = lefts[i] + size.x;
        rects[i] = Some(Rect::from_min_size(pos2(lefts[i], row.top() + (row.height() - size.y).max(0.0) / 2.0), size));
    }
    rects
}

/// The rows in a room of `size`: the plot takes what the other rows leave.
fn arrange(size: Vec2, captions: bool, fields: LevelsFields, style: &LevelsEditorStyle) -> Rows {
    let gap = style.metrics.gap;
    let plot = (size.y - fixed_height(captions, fields, style)).max(0.0);
    let (field, field_rows) = (field_row(fields, style), fields != LevelsFields::Never);
    let mut y = 0.0;
    let mut row = |height: f32, shown: bool, gap: f32| {
        let rect = Rect::from_min_size(pos2(0.0, y), Vec2::new(size.x, height));
        if shown {
            y += height + gap;
        }
        rect
    };
    let caption_in = row(style.caption, captions, gap);
    let plot = row(plot, true, 0.0);
    let input = row(style.row, true, gap);
    let fields_in = row(field, field_rows, gap);
    let caption_out = row(style.caption, captions, gap);
    let output = row(style.bar_row, true, gap);
    let fields_out = row(field, field_rows, gap);
    Rows { caption_in, plot, input, fields_in, caption_out, output, fields_out }
}

/// The rects of `count` fields in a row: the first at the start, the last at the end, a middle one centred.
fn field_rects(row: Rect, width: f32, middle: f32, count: usize) -> Vec<Rect> {
    let width = width.min(row.width() / count as f32);
    let rect = |x: f32, width: f32| Rect::from_min_size(pos2(x, row.top()), Vec2::new(width, row.height()));
    match count {
        3 => {
            let middle = middle.min(row.width() / 3.0);
            vec![rect(row.left(), width), rect(row.center().x - middle / 2.0, middle), rect(row.right() - width, width)]
        }
        _ => vec![rect(row.left(), width), rect(row.right() - width, width)],
    }
}

/// The range the field of input thumb `thumb` takes with the thumbs at `placed`: an input end's stops the gap short of
/// the other end.
fn input_range(editor: &LevelsEditor<'_>, thumb: usize, placed: [f64; 3]) -> RangeInclusive<f64> {
    let (start, end) = editor.ends();
    let gap = editor.min_gap * editor.step;
    match thumb {
        0 => start..=(placed[2] - gap).clamp(start, end),
        1 => editor.gamma_range.clone(),
        _ => (placed[0] + gap).clamp(start, end)..=end,
    }
}

/// The end of the range the field of output thumb `thumb` of `levels` takes with the thumbs at `placed` that the gap
/// to the other output sets, under [`LevelsOutputs::KeepSides`] ([`kept_sides`]): the gap short of the other output, on
/// the side it is on. The side comes from the stored `levels`, as the row's orders do, so a pair drawn at one end keeps
/// its order; the bound comes from where the other output is drawn. Whether it is the range's upper end, and the end.
fn output_gap_end(editor: &LevelsEditor<'_>, thumb: usize, levels: &Levels, placed: [f64; 2]) -> Option<(bool, f64)> {
    if editor.outputs != LevelsOutputs::KeepSides {
        return None;
    }
    let (start, end) = editor.ends();
    let gap = editor.min_gap * editor.step;
    let inverted = levels.out_black > levels.out_white;
    let other = placed[1 - thumb];
    // Output black is the lower thumb of an upright pair, output white of an inverted one.
    Some(if (thumb == 0) != inverted { (true, (other - gap).clamp(start, end)) } else { (false, (other + gap).clamp(start, end)) })
}

/// The range the field of output thumb `thumb` of `levels` takes with the thumbs at `placed`: the full range, or under
/// [`LevelsOutputs::KeepSides`] the gap short of the other output on the side it is on ([`output_gap_end`]).
fn output_range(editor: &LevelsEditor<'_>, thumb: usize, levels: &Levels, placed: [f64; 2]) -> RangeInclusive<f64> {
    let (start, end) = editor.ends();
    match output_gap_end(editor, thumb, levels, placed) {
        Some((true, bound)) => start..=bound,
        Some((false, bound)) => bound..=end,
        None => start..=end,
    }
}

/// `levels` with the output thumb `thumb` set to `value` from its field, whose range stops at `gap_end`
/// ([`output_gap_end`]). A value the field held to that end stays on it: the gap may leave the end off the row's step,
/// and the row would snap it to the stop past it, away from the other output. Any other value the row puts on its step,
/// as a drag would.
fn set_output_field(rules: &RowRules<'_, 2>, levels: &Levels, thumb: usize, value: f64, gap_end: Option<f64>) -> Levels {
    match gap_end {
        Some(end) if (value - end).abs() <= f64::EPSILON * end.abs().max(1.0) => {
            let mut output = levels.output();
            output[thumb] = Mixed::Same(end);
            levels.with_output(&output)
        }
        _ => set_output(rules, levels, thumb, value),
    }
}

/// `levels` with the input thumb `thumb` set to `value` as a drag of it would stop, so the input ends keep their gap.
fn set_input(rules: &RowRules<'_, 3>, levels: &Levels, thumb: usize, value: f64) -> Levels {
    levels.with_input(&rules.apply(&RowOp::new(thumb, ThumbOp::Set(value)), &levels.input()))
}

/// `levels` with the output thumb `thumb` set to `value`.
fn set_output(rules: &RowRules<'_, 2>, levels: &Levels, thumb: usize, value: f64) -> Levels {
    levels.with_output(&rules.apply(&RowOp::new(thumb, ThumbOp::Set(value)), &levels.output()))
}

impl Component for LevelsEditor<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = LevelsEditorStyle;
    type Output = LevelsEditorOutput;

    fn style(cx: &StyleCx<'_>, key: LevelsEditorStyleKey) -> LevelsEditorStyle {
        let control = cx.control();
        let row = control.height;
        LevelsEditorStyle {
            metrics: Metrics::new().gap(control.gap),
            caption: row,
            row: control.icon,
            bar_row: control.icon + cx.tokens.size.ramp.bar,
            fields: row,
            value_row: row,
            width: cx.tokens.size.plot.width,
            bar: key.channel.bar(cx),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let words = cx.words::<LevelsWords>();
        let width = cx.room.unwrap_or(cx.style.width);
        let empty = HistogramData::tone(&[0u32; 256], self.channel);
        let base = cx.value().copied().unwrap_or_else(|| Levels::identity(self.range.clone()));
        let transfer = self.transfer_heights(&base);
        let mut plot = self.plot(&words, self.histogram.unwrap_or(&empty), &base, &transfer);
        let plot = cx.child("plot", &mut plot, Proposal::Width(width)).y;
        let mut widths = [0.0f32; 3];
        // An `OnDemand` editor measures its fields closed too, so they open at the size they keep.
        if self.has_field_rows() {
            let placed = self.input_row(&words, cx.value().copied()).rules().placed(&base.input());
            for (i, field) in self.input_fields(&words, &base, placed).into_iter().enumerate() {
                widths[i] = cx.child(("in-field", i), &mut field.sizing(Sizing::Content), Proposal::Ideal).x;
            }
        }
        self.field_widths = [widths[0].max(widths[2]), widths[1]];
        Vec2::new(width, fixed_height(self.captions, self.fields, cx.style) + plot)
    }

    fn bind(&mut self) -> Option<BindMut<'_, Levels>> {
        Some(self.levels.reborrow())
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(value) = &self.value {
            access.value(cx.env.resolve(value).as_str());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<LevelsWords>();
        let shown = cx.value().copied();
        let rows = arrange(cx.rect.size(), self.captions, self.fields, cx.style);
        let at = |rect: Rect| rect.translate(cx.rect.min.to_vec2());
        let on_demand = self.fields == LevelsFields::OnDemand;
        // Written by the `finish` of the pass before; a later pass of a frame reads the state its first pass left.
        let state = cx.recall::<FieldsOpen>();
        let open = self.fields_shown(state.open);
        // The field a thumb opened takes the focus once, in the first pass the fields show.
        let focus = |i: usize, field: NumberField<'static>| if state.focus == Some(i) { field.request_focus(FocusRequest::Take) } else { field };
        let base = shown.unwrap_or_else(|| Levels::identity(self.range.clone()));
        let in_row = self.input_row(&words, shown);
        let in_rules = in_row.rules();
        let bar = [tones::BLACK, DataColor::new(cx.style.bar)];
        let out_row = self.output_row(&words, shown, &bar);
        let out_rules = out_row.rules();
        let placed = in_rules.placed(&base.input());
        let out_placed = out_rules.placed(&base.output());

        if self.captions {
            let caption = |label: &Label| Text::new(label.clone()).role(TypeRole::Caption).shade(Shade::Muted);
            ui.child("caption-in", at(rows.caption_in), caption(&words.input));
            ui.child("caption-out", at(rows.caption_out), caption(&words.output));
        }
        let input = ui.child("input", at(rows.input), self.input_row(&words, shown));
        // The plot spans the travel of the input thumbs, so bin 0 and the last bin lie under the thumbs at the range ends.
        let empty = HistogramData::tone(&[0u32; 256], self.channel);
        let plot = Rect::from_x_y_ranges(input.travel, at(rows.plot).y_range());
        let transfer = self.transfer_heights(&base);
        ui.child("plot", plot, self.plot(&words, self.histogram.unwrap_or(&empty), &base, &transfer));
        let typed: Vec<_> = if open {
            let fields = field_rects(rows.fields_in, self.field_widths[0], self.field_widths[1], 3);
            self.input_fields(&words, &base, placed)
                .into_iter()
                .enumerate()
                .map(|(i, field)| ui.child(("in-field", i), at(fields[i]), focus(i, field)))
                .collect()
        } else {
            if on_demand {
                let decimals = decimals_for_step(self.step);
                let gamma = decimals_for_step(GAMMA_STEP);
                let values = [(base.in_black, decimals), (base.gamma, gamma), (base.in_white, decimals)];
                self.show_values(ui, cx, "in-value", at(rows.fields_in), &input.xs, &values);
            }
            Vec::new()
        };

        let output = ui.child("output", at(rows.output), self.output_row(&words, shown, &bar));
        let typed_out: Vec<_> = if open {
            let fields = field_rects(rows.fields_out, self.field_widths[0], 0.0, 2);
            let out_labels = [words.out_black.clone(), words.out_white.clone()];
            let out_values = [base.out_black, base.out_white];
            let out_parts = [LevelsPart::OutBlack, LevelsPart::OutWhite];
            (0..2)
                .map(|i| {
                    let field = self
                        .field(out_labels[i].clone(), out_values[i], output_range(self, i, &base, out_placed), self.step)
                        .enabled(!self.is_locked(out_parts[i]));
                    ui.child(("out-field", i), at(fields[i]), focus(INPUT_FIELDS + i, field))
                })
                .collect()
        } else {
            if on_demand {
                let decimals = decimals_for_step(self.step);
                let values = [(base.out_black, decimals), (base.out_white, decimals)];
                self.show_values(ui, cx, "out-value", at(rows.fields_out), &output.xs, &values);
            }
            Vec::new()
        };

        // A field left with a draft that is no number keeps it and takes the focus back in the next pass, so the draft
        // is not lost unseen: Escape in it puts the value back.
        let invalid = typed.iter().chain(&typed_out).position(|out| out.invalid);
        let refocus = invalid.filter(|&i| typed.iter().chain(&typed_out).nth(i).is_some_and(|out| !out.edit.response.has_focus()));
        self.invalid = invalid.is_some();
        // Only a typed commit carries a field's range report, so steps, a scrub and the thumbs report nothing.
        // The rows put the value a field kept on their step within the gap, so the report carries the value the levels
        // hold after the commit. A value held to the number the field already had makes no edit, and the levels keep it.
        self.out_of_range = typed.iter().chain(&typed_out).zip(FIELD_PARTS).enumerate().find_map(|(i, (out, part))| {
            let mut alert = out.out_of_range.clone()?;
            let held = if out.edit.events.is_empty() {
                base
            } else if i < INPUT_FIELDS {
                set_input(&in_rules, &base, i, alert.kept)
            } else {
                let thumb = i - INPUT_FIELDS;
                let gap_end = output_gap_end(self, thumb, &base, out_placed).map(|(_, end)| end);
                set_output_field(&out_rules, &base, thumb, alert.kept, gap_end)
            };
            alert.kept = [held.in_black, held.gamma, held.in_white, held.out_black, held.out_white][i];
            Some(LevelsRangeAlert { part, alert, field: out.edit.response.id })
        });
        if on_demand {
            let any = |test: fn(&EditResponse<Option<f64>>) -> bool| typed.iter().chain(&typed_out).any(|out| test(&out.edit));
            // A commit or an Escape in a field closes them, as does the focus leaving one for somewhere outside all five;
            // a draft that is no number keeps them open.
            let left = any(|edit| edit.text_lost_focus) && !any(|edit| edit.response.has_focus());
            let closes = open && invalid.is_none() && (left || any(|edit| edit.submitted || edit.escaped));
            self.next_open = Some(match opened_field(input.opened, output.opened) {
                Some(field) => FieldsOpen { open: true, focus: Some(field) },
                None if refocus.is_some() => FieldsOpen { open: true, focus: refocus },
                None if closes => FieldsOpen::default(),
                // Shown open this pass, the fields have had their one focus request.
                None => FieldsOpen { open: state.open, focus: None },
            });
        } else if open {
            self.next_open = Some(FieldsOpen { open: false, focus: refocus });
        }

        cx.adopt(&input.edit, &base, |value, mine| *mine = mine.with_input(value));
        cx.adopt(&output.edit, &base, |value, mine| *mine = mine.with_output(value));
        for (i, edit) in typed.iter().enumerate() {
            cx.adopt(edit, &base, |value, mine| {
                if let Some(value) = value {
                    *mine = set_input(&in_rules, mine, i, *value);
                }
            });
        }
        for (i, edit) in typed_out.iter().enumerate() {
            let gap_end = output_gap_end(self, i, &base, out_placed).map(|(_, end)| end);
            cx.adopt(edit, &base, |value, mine| {
                if let Some(value) = value {
                    *mine = set_output_field(&out_rules, mine, i, *value, gap_end);
                }
            });
        }
        self.clip = input.held.and_then(|held| match held.thumb {
            0 if held.mods.alt => Some(LevelsClip::Shadows),
            2 if held.mods.alt => Some(LevelsClip::Highlights),
            _ => None,
        });
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> LevelsEditorOutput {
        if let Some(next) = self.next_open {
            *cx.memory::<FieldsOpen>() = next;
        }
        LevelsEditorOutput { edit: cx.edit_response(), clipping: self.clip, invalid: self.invalid, out_of_range: self.out_of_range }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn kept_band_inside_one_bin_starts_at_the_black_thumb() {
        // Black and white half a bin apart inside one bin of a 256-bin plot over 0..=255.
        let bin = 255.0 / 256.0;
        let levels = Levels::new(100.25 * bin, 1.0, 100.75 * bin, 0.0, 255.0);
        let editor = LevelsEditor::new("Levels", Bind::given(levels)).transfer();
        let Some(kept) = editor.kept(&levels, 256) else { panic!("a transfer editor with bins has a kept range") };
        assert!((kept.start - 100.25).abs() < 1e-3, "the band starts at the black thumb, not before it: {kept:?}");
        assert!(kept.end >= kept.start, "the band's end is not before its start: {kept:?}");
    }
}

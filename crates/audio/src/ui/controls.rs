//! The fader and the pan knob.

use std::ops::RangeInclusive;

use craft_ui::contract::{Bind, EditResponse, Pattern, Props};
use craft_ui::runtime::env::Label;
use craft_ui::value_drag::SliderScale;
use egui::Ui;

/// A vertical `Slider` (cap thumb, the given scale) with labelled marks when they fit, else `thin_marks`; at or below
/// the range start the text reads `floor_text`; `reset` is the double-click value.
#[must_use = "show the fader with `show`"]
#[allow(dead_code)] // P3(audio-w2): au.C13
#[derive(Pattern, Props)]
pub struct Fader<'a> {
    label: Label,
    value: Bind<'a, f64>,
    range: RangeInclusive<f64>,
    /// The slider's scale.
    #[prop]
    scale: SliderScale,
    /// The labelled marks, shown when they fit.
    #[prop]
    marks: Vec<f64>,
    /// The unlabelled marks shown when the labelled ones do not fit.
    #[prop]
    thin_marks: Vec<f64>,
    /// The text shown at or below the range start.
    #[prop]
    floor_text: Option<Label>,
    /// The value a double click sets.
    #[prop]
    reset: Option<f64>,
}

impl<'a> Fader<'a> {
    /// A fader named `label` editing `value` over `range`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        let _ = (label.into(), value, range);
        todo!("au.C13")
    }

    /// Draws the fader and reports the edit.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        let _ = ui;
        todo!("au.C13")
    }
}

/// An `AngleDial` (relative, sweep 135, reset 0) whose value text is the pan value, with captions for its two ends and an
/// inline `NumberField` whose commit is `typed`. L and R are physical sides, so the knob does not mirror in RTL.
#[must_use = "show the knob with `show`"]
#[allow(dead_code)] // P3(audio-w2): au.C14
#[derive(Pattern, Props)]
pub struct PanKnob<'a> {
    label: Label,
    value: Bind<'a, f64>,
    /// The pan range.
    #[prop]
    range: RangeInclusive<f64>,
    /// The captions at the two ends (left, right).
    #[prop]
    captions: (Label, Label),
    /// Whether the inline number field shows.
    #[prop]
    value_field: bool,
}

impl<'a> PanKnob<'a> {
    /// A knob named `label` editing `value`.
    // Chosen in stage 1 (the contract gives no `new`); writers confirm.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>) -> Self {
        let _ = (label.into(), value);
        todo!("au.C14")
    }

    /// Draws the knob.
    pub fn show(self, ui: &mut Ui) -> PanKnobOutput {
        let _ = ui;
        todo!("au.C14")
    }
}

/// What [`PanKnob::show`] returns.
pub struct PanKnobOutput {
    /// The dial's edit.
    pub edit: EditResponse<f64>,
    /// The value committed in the inline field this pass.
    pub typed: Option<f64>,
}

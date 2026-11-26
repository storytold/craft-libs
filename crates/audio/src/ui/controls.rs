//! The fader and the pan knob.

use std::ops::RangeInclusive;

use craft_behavior::Axis;
use craft_ui::contract::{Bind, EditResponse, Pattern, Props, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{StyleCx, TypeRole};
use craft_ui::text::{FieldLook, NumberField};
use craft_ui::value_drag::{AngleDial, DialDrag, Slider, SliderScale, SliderThumb};
use egui::Ui;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A vertical `Slider` (cap thumb, the given scale) with labelled marks when they fit, else `thin_marks`; at or below
/// the range start the text reads `floor_text`; `reset` is the double-click value.
#[must_use = "show the fader with `show`"]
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
        Self {
            label: label.into(),
            value,
            range,
            scale: SliderScale::Linear,
            marks: Vec::new(),
            thin_marks: Vec::new(),
            floor_text: None,
            reset: None,
        }
    }

    /// Draws the fader and reports the edit.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        let env = Env::of(ui);
        let style = StyleCx::of_env(ui.ctx(), &env);
        let line = style.tokens.typography.get(TypeRole::Caption).line_height;
        let text = |value: f64| -> Label {
            if value <= *self.range.start() {
                if let Some(label) = &self.floor_text {
                    return label.clone();
                }
            }
            env.format().number(value, 0).into()
        };
        let label_width = self.marks.iter().map(|value| style.text_width(TypeRole::Caption, text(*value).as_str())).fold(0.0, f32::max);
        let travel = (ui.available_height() - style.tokens.size.icon.md).max(0.0);
        let mut positions: Vec<f32> =
            self.marks.iter().filter(|v| v.is_finite()).map(|v| self.scale.position(&self.range, *v) as f32 * travel).collect();
        positions.sort_by(f32::total_cmp);
        let fits = label_width <= ui.available_width() && positions.windows(2).all(|pair| pair[1] - pair[0] >= line);
        let marks = if fits { &self.marks } else { &self.thin_marks };
        let marks: Vec<_> = marks.iter().copied().map(|value| (value, text(value))).collect();
        let floor = self.value.value().is_some_and(|value| *value <= *self.range.start());
        let mut value = self.value;
        if let Some(reset) = self.reset {
            value = value.reset(reset);
        }
        let mut slider = Slider::new(value, self.range)
            .axis(Axis::Y)
            .scale(self.scale)
            .thumb(SliderThumb::Cap)
            .sizing(Sizing::FillHeight)
            .marks_labelled(marks)
            .label(self.label);
        if floor && let Some(label) = self.floor_text {
            slider = slider.value_text(label);
        }
        slider.show(ui)
    }
}

/// An `AngleDial` (relative, sweep 135, reset 0) whose value text is the pan value, with captions for its two ends and an
/// inline `NumberField` whose commit is `typed`. L and R are physical sides, so the knob does not mirror in RTL.
#[must_use = "show the knob with `show`"]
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
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>) -> Self {
        Self { label: label.into(), value, range: -100.0..=100.0, captions: ("L".into(), "R".into()), value_field: true }
    }

    /// Draws the knob.
    pub fn show(self, ui: &mut Ui) -> PanKnobOutput {
        let mut value = self.value;
        let shown = value.value().copied();
        let env = Env::of(ui);
        let word = shown.map(|value| env.format().number(value, 0));
        let stack = Stack::new().show(ui, |ui, _| {
            let row = Row::new().ltr_axis().show(ui, |ui, _| {
                Text::new(self.captions.0.clone()).show(ui);
                let mut dial = AngleDial::new(value.reborrowed().reset(0.0))
                    .label(self.label.clone())
                    .range(self.range.clone())
                    .drag(DialDrag::Relative)
                    .sweep(135.0);
                if let Some(word) = &word {
                    dial = dial.value_text(word.clone());
                }
                let edit = dial.show(ui);
                Text::new(self.captions.1.clone()).show(ui);
                edit
            });
            let typed = if self.value_field {
                NumberField::new(self.label.clone(), Bind::given(shown))
                    .range(self.range.clone())
                    .look(FieldLook::Inline)
                    .step(1.0)
                    .commit_decimals(0)
                    .max_decimals(0)
                    .show(ui)
                    .edit
                    .events
                    .committed()
                    .copied()
                    .flatten()
            } else {
                None
            };
            (row.inner, typed)
        });
        let (edit, typed) = stack.inner.unwrap_or((None, None));
        PanKnobOutput { edit: edit.unwrap_or_else(|| EditResponse::lifted(stack.output, Default::default(), None)), typed }
    }
}

/// What [`PanKnob::show`] returns.
pub struct PanKnobOutput {
    /// The dial's edit.
    pub edit: EditResponse<f64>,
    /// The value committed in the inline field this pass.
    pub typed: Option<f64>,
}

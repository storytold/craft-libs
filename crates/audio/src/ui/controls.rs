//! The fader, the pan knob and the parameter cell.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{Axis, EditEvent, EditEvents, Mixed, Proposal};
use craft_theme::Variant;
use craft_theme::variant::{CustomVariant, Emphasis, Tone, VariantLook};
use craft_ui::buttons::button::ButtonStyleKey;
use craft_ui::buttons::{Button, PushButtonLook};
use craft_ui::contract::{Bind, EditResponse, Gap, LeastHeight, LeastWidth, Pattern, Props, Show as _, ShowContainer as _, Sizing, Tooltip};
use craft_ui::display::{Shade, Text};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{StyleCx, TypeRole};
use craft_ui::text::{FieldLook, NumberField};
use craft_ui::value_drag::{AngleDial, DialDrag, DialFill, Slider, SliderScale, SliderThumb, TrackPress};
use egui::Ui;

use super::built_apart;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A vertical `Slider` (cap thumb, the given scale) with labelled marks; where their labels would overlap it keeps
/// `thin_marks` first and every other mark whose label still fits. At or below
/// the range start the text reads `floor_text`; `reset` is the double-click value.
#[must_use = "show the fader with `show`"]
#[derive(Pattern, Props)]
pub struct Fader<'a> {
    label: Label,
    value: Bind<'a, f64>,
    range: RangeInclusive<f64>,
    key: Option<std::sync::Arc<str>>,
    /// The slider's scale.
    #[prop]
    scale: SliderScale,
    /// Pointer fine and coarse bindings for the cap. Keys and wheel steps keep their bindings.
    #[prop]
    pointer_modifiers: craft_behavior::DragModifiers,
    /// When a press beside the cap sets the level. The default is on release or drag.
    #[prop]
    track_press: TrackPress,
    /// Whether pointer edits snap to nearby marks. Defaults to true.
    /// Set to false to keep the printed scale without attracting the thumb.
    #[prop]
    snap_to_marks: bool,
    /// The labelled marks, shown when they fit.
    #[prop]
    marks: Vec<f64>,
    /// The marks kept first when the labelled ones do not all fit.
    #[prop]
    thin_marks: Vec<f64>,
    /// The text shown at or below the range start. Infinity is no level on the scale: give a silent fader the range start.
    #[prop]
    floor_text: Option<Label>,
    /// The scale's unit, a caption over the scale.
    #[prop]
    unit: Option<Label>,
    /// The value a double click sets.
    #[prop]
    reset: Option<f64>,
    /// The fader's tooltip, how it is driven, in the host's words. Without one the fader says that a drag sets it (and
    /// a double click resets it, with a `reset`), so its keyed cap is always hinted (L-196).
    #[prop(into)]
    tooltip: Option<Tooltip>,
}

craft_ui::words! {
    /// The words of a [`Fader`].
    pub struct FaderWords {
        /// The default tooltip of a fader: `{name}` is the fader's name.
        drag: template "fader.drag" = "Drag to set {name}";
        /// The default tooltip of a fader with a reset value: `{name}` is the fader's name.
        drag_reset: template "fader.dragReset" = "Drag to set {name}; double-click to reset it";
    }
}

impl<'a> Fader<'a> {
    /// A fader named `label` editing `value` over `range`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        Self {
            label: label.into(),
            value,
            range,
            key: None,
            scale: SliderScale::Linear,
            pointer_modifiers: craft_behavior::DragModifiers::default(),
            track_press: TrackPress::default(),
            snap_to_marks: true,
            marks: Vec::new(),
            thin_marks: Vec::new(),
            floor_text: None,
            unit: None,
            reset: None,
            tooltip: None,
        }
    }

    /// Names the fader for automation: the key names the slider, which takes focus, and `<key>.thumb` its cap, the part
    /// a press grabs and drags, as a keyed slider names them. A fader whose level is mixed, NaN or infinite has no cap;
    /// `<key>.track` names its track.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Draws the fader and reports the edit.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        let env = Env::of(ui);
        let text = |value: f64| -> Label {
            if value <= *self.range.start()
                && let Some(label) = &self.floor_text
            {
                return label.clone();
            }
            env.format().number(value, 0).into()
        };
        let marks: Vec<_> = self.marks.iter().copied().map(|value| (value, text(value))).collect();
        let fallback: Vec<_> = self.thin_marks.iter().copied().map(|value| (value, text(value))).collect();
        let floor = self.value.value().is_some_and(|value| *value <= *self.range.start());
        let tooltip = self.tooltip.clone().unwrap_or_else(|| {
            let words = env.words::<FaderWords>();
            let template = if self.reset.is_some() { &words.drag_reset } else { &words.drag };
            Tooltip::from(Label::from(template.fill(&[("name", self.label.as_str())])))
        });
        let mut value = self.value;
        if let Some(reset) = self.reset {
            value = value.reset(reset);
        }
        let mut slider = |ui: &mut Ui| {
            let mut slider = Slider::new(value.reborrowed(), self.range.clone())
                .axis(Axis::Y)
                .scale(self.scale)
                .pointer_modifiers(self.pointer_modifiers)
                .track_press(self.track_press)
                .snap_to_marks(self.snap_to_marks)
                .thumb(SliderThumb::Cap)
                .sizing(Sizing::FillHeight)
                .marks_labelled(marks.clone())
                .label(self.label.clone())
                .tooltip(tooltip.clone());
            if let Some(key) = &self.key {
                slider = slider.automation_key(key.clone());
            }
            if !fallback.is_empty() {
                slider = slider.fallback_marks_labelled(fallback.clone());
            }
            if floor && let Some(label) = &self.floor_text {
                slider = slider.value_text(label.clone());
            }
            slider.show(ui)
        };
        let Some(unit) = self.unit.clone() else { return slider(ui) };
        let stack = built_apart(|| Stack::new().sizing(Sizing::FillHeight).gap(Gap::None)).show(ui, |ui, _| {
            Text::new(unit.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            // The slider takes the height under the caption.
            built_apart(|| Row::new().sizing(Sizing::FillHeight).gap(Gap::None)).show(ui, |ui, _| slider(ui)).inner
        });
        stack.inner.flatten().unwrap_or_else(|| EditResponse::lifted(stack.output, Default::default(), None))
    }
}

/// How a [`ParamCell`] stacks its parts, top to bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParamLayout {
    /// The caption, the control, then the value text: an effect's parameter row, captioned like its other fields.
    #[default]
    CaptionAbove,
    /// The control, the caption, then the value text: an instrument's knob panel, each knob named under it.
    CaptionBelow,
}

/// A centred stack of a caption, a control and the value text, in its [`ParamLayout`]'s order: a dial over a range, or
/// a button stepping through labelled choices (a click steps forward, a secondary click back, both wrapping).
#[must_use = "show the cell with `show`"]
#[derive(Pattern, Props)]
pub struct ParamCell<'a> {
    label: Label,
    control: ParamControl<'a>,
    key: Option<Arc<str>>,
    /// The text under the control.
    #[prop(into)]
    value_text: Option<Label>,
    /// The control's tooltip, in the host's words: the dial's or the button's hint.
    #[prop(into)]
    tooltip: Option<Tooltip>,
    /// The order of the caption, the control and the value text.
    #[prop]
    layout: ParamLayout,
    /// Where a dial's accent arc begins. By default there is no arc. A choice button ignores this.
    #[prop]
    dial_fill: DialFill,
    /// Optional increment in dial units for a key, wheel notch or accessibility step.
    /// Pointer precision stays on the dial's original grid. A choice button ignores this.
    #[prop]
    dial_key_step: Option<f64>,
    /// Give the dial fine Shift arrows and coarse Ctrl or Command arrows, as on an
    /// adjacent bank of dials with the same setting. Choice buttons are unaffected.
    #[prop]
    shift_fine_arrows: bool,
    /// The least width for a choice button in a grid of dials. The button is centred in the
    /// dial's height, so the captions of top-aligned cells line up. A dial ignores this.
    #[prop]
    step_well: Option<LeastWidth>,
    /// The space between the control, caption and value. By default they touch.
    #[prop]
    gap: Gap,
}

impl<'a> ParamCell<'a> {
    /// A cell captioned `label` around `control`.
    pub fn new(label: impl Into<Label>, control: ParamControl<'a>) -> Self {
        Self {
            label: label.into(),
            control,
            key: None,
            value_text: None,
            tooltip: None,
            layout: ParamLayout::CaptionAbove,
            step_well: None,
            dial_fill: DialFill::None,
            dial_key_step: None,
            shift_fine_arrows: false,
            gap: Gap::None,
        }
    }

    /// Names the cell's control for automation, as `Fader` and `PanKnob` name theirs: the dial of a `Dial` cell or the
    /// button of a `Steps` cell takes the key whole, and the dial keys its own parts under it.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Draws the cell and reports the edit; a `Steps` edit is reported as its index.
    pub fn show(self, ui: &mut Ui) -> EditResponse<f64> {
        let ParamCell { label, mut control, key, value_text, tooltip, layout, dial_fill, dial_key_step, shift_fine_arrows, step_well, gap } = self;
        let stack = built_apart(|| Stack::new().gap(gap)).show(ui, |ui, _| {
            let caption = |ui: &mut Ui| {
                centred(ui, None, |ui| {
                    Text::new(label.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            };
            if layout == ParamLayout::CaptionAbove {
                caption(ui);
            }
            let height = match (&control, step_well) {
                (ParamControl::Steps(..), Some(_)) => {
                    Some(LeastHeight::Points(AngleDial::new(Bind::given(0.0)).with_changes(ui).measure_in(ui, Proposal::Ideal).y))
                }
                _ => None,
            };
            let edit = centred(ui, height, |ui| match &mut control {
                ParamControl::Dial(value, range) => dial(
                    ui,
                    &label,
                    (value, &*range, dial_key_step),
                    (dial_fill, shift_fine_arrows),
                    key.as_ref(),
                    value_text.as_ref(),
                    tooltip.as_ref(),
                ),
                ParamControl::Steps(index, choices) => steps(ui, &label, key.as_ref(), tooltip.as_ref(), index, choices, step_well),
            });
            if layout == ParamLayout::CaptionBelow {
                caption(ui);
            }
            if let Some(text) = &value_text {
                centred(ui, None, |ui| {
                    Text::new(text.clone()).role(TypeRole::Caption).show(ui);
                });
            }
            edit
        });
        stack.inner.flatten().unwrap_or_else(|| EditResponse::lifted(stack.output, Default::default(), None))
    }
}

/// Shows `content` centred across the cell's width.
fn centred<R>(ui: &mut Ui, height: Option<LeastHeight>, content: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let mut content = Some(content);
    let row = built_apart(|| {
        let row = Row::new().fill_width().align(RowAlign::Center);
        match height {
            Some(height) => row.least_height(height),
            None => row,
        }
    });
    row.show(ui, |ui, _| content.take().map(|content| content(ui))).inner.flatten()
}

/// The choice after `at` among `count` (`forward`) or before it, wrapping at both ends; `None` with no choices.
fn step_choice(at: usize, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let at = at.min(count - 1);
    // `at + count - 1`, not `at - 1`, so the step back from the first choice does not underflow.
    Some(if forward { (at + 1) % count } else { (at + count - 1) % count })
}

/// The `Dial` control: a relative `AngleDial` over `range` (sweep 135) named `label`, showing `value_text`. The reset is
/// the binding's and the double click's reset is the dial's own, so none is set here.
fn dial(
    ui: &mut Ui,
    label: &Label,
    (value, range, key_step): (&mut Bind<'_, f64>, &RangeInclusive<f64>, Option<f64>),
    (fill, shift_fine_arrows): (DialFill, bool),
    key: Option<&Arc<str>>,
    value_text: Option<&Label>,
    tooltip: Option<&Tooltip>,
) -> EditResponse<f64> {
    let mut dial = AngleDial::new(value.reborrowed())
        .label(label.clone())
        .range(range.clone())
        .drag(DialDrag::Relative)
        .sweep(135.0)
        .fill(fill)
        .shift_fine_arrows(shift_fine_arrows);
    if let Some(step) = key_step {
        dial = dial.key_step(step);
    }
    if let Some(text) = value_text {
        dial = dial.value_text(text.clone());
    }
    if let Some(key) = key {
        dial = dial.automation_key(key.clone());
    }
    if let Some(tooltip) = tooltip {
        dial = dial.tooltip(tooltip.clone());
    }
    dial.show(ui)
}

/// A stepped value is read like a dial's number. Keep it in the same well and
/// preserve the accent ink without outlining every value in a bank of controls.
const STEP_READOUT: CustomVariant = CustomVariant::new::<ButtonStyleKey>("craft_audio.step-readout", step_readout);

fn step_readout(tokens: &craft_theme::Tokens) -> VariantLook {
    let mut face = Variant::look(Emphasis::Filled, Tone::Accent).resolve(tokens);
    face.fill.rest = tokens.color.surface.sunken;
    face.text.rest = craft_theme::ensure_contrast(face.text.rest, face.fill.rest, craft_theme::text_contrast_min(craft_theme::Contrast::Standard));
    face
}

/// The `Steps` control: a button in the accent look that shows the chosen label and steps to the next choice on a click
/// or an activation key, and to the one before on a request for its context menu. A pass reports only the activation
/// its own input made, so a second pass of a frame steps nothing.
fn steps(
    ui: &mut Ui,
    label: &Label,
    key: Option<&Arc<str>>,
    tooltip: Option<&Tooltip>,
    index: &mut Bind<'_, usize>,
    choices: &[Label],
    step_well: Option<LeastWidth>,
) -> EditResponse<f64> {
    let at = match index.reborrow().get() {
        Some(Mixed::Same(at)) => at.min(choices.len().saturating_sub(1)),
        _ => 0,
    };
    let env = Env::of(ui);
    // Follow the host's push faces. Keep the accent on the value, with a perimeter
    // only for outlined themes or when high contrast is requested.
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let variant = if cx.env::<PushButtonLook>() == PushButtonLook::Filled && cx.contrast() == craft_theme::Contrast::Standard {
        Variant::Custom(STEP_READOUT)
    } else {
        Variant::look(Emphasis::Outline, Tone::Accent)
    };
    let mut button = Button::new(label.clone()).variant(variant);
    if let Some(width) = step_well {
        button = button.least_width(width);
    }
    if let Some(chosen) = choices.get(at) {
        button = button.painted(chosen.clone()).description(env.view().resolve(chosen).as_str().to_owned());
    }
    if let Some(key) = key {
        button = button.automation_key(key.clone());
    }
    if let Some(tooltip) = tooltip {
        button = button.tooltip(tooltip.clone());
    }
    let output = button.show(ui);
    let picked = match (output.clicks > 0, output.context) {
        (true, _) => step_choice(at, choices.len(), true),
        (false, true) => step_choice(at, choices.len(), false),
        (false, false) => None,
    };
    let mut events = EditEvents::default();
    let mut shown = at;
    if let Some(next) = picked.filter(|next| *next != at) {
        let name: Arc<str> = Arc::from(env.view().resolve(label).as_str());
        index.reborrow().apply(&EditEvent::set(Mixed::Same(at), next, name.clone(), None));
        events.push(EditEvent::set(Mixed::Same(at as f64), next as f64, name, None));
        shown = next;
    }
    EditResponse::lifted(output.response, events, Some(Mixed::Same(Arc::new(shown as f64))))
}

/// The control of a [`ParamCell`].
#[non_exhaustive]
pub enum ParamControl<'a> {
    /// An `AngleDial` over a range.
    Dial(Bind<'a, f64>, RangeInclusive<f64>),
    /// A button showing the chosen label and stepping through the choices.
    Steps(Bind<'a, usize>, &'a [Label]),
}

/// An `AngleDial` (relative, sweep 135, reset 0) whose value text is the pan value, with captions for its two ends and an
/// inline `NumberField` whose commit is `typed` and whose Enter ends the edit. L and R are physical sides, so the knob
/// does not mirror in RTL.
#[must_use = "show the knob with `show`"]
#[derive(Pattern, Props)]
pub struct PanKnob<'a> {
    label: Label,
    value: Bind<'a, f64>,
    key: Option<std::sync::Arc<str>>,
    value_key: Option<std::sync::Arc<str>>,
    /// The pan range.
    #[prop]
    range: RangeInclusive<f64>,
    /// The captions at the two ends (left, right).
    #[prop]
    captions: (Label, Label),
    /// Whether the inline number field shows.
    #[prop]
    value_field: bool,
    /// The dial's tooltip: how the knob is driven, in the host's words.
    #[prop(into)]
    tooltip: Option<Tooltip>,
    /// The decimals the readout writes, zeros included ("0.0"), and a typed value keeps: whole numbers by default.
    #[prop]
    decimals: usize,
    /// The tone the two end captions take, in place of the text's own ink: FilmCraft's Clip Mixer wrote its L and R in
    /// the accent.
    #[prop]
    captions_tone: Option<Tone>,
}

impl<'a> PanKnob<'a> {
    /// A knob named `label` editing `value`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>) -> Self {
        Self {
            label: label.into(),
            value,
            key: None,
            value_key: None,
            range: -100.0..=100.0,
            captions: ("L".into(), "R".into()),
            value_field: true,
            tooltip: None,
            decimals: 0,
            captions_tone: None,
        }
    }

    /// Names the dial for automation.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Names the inline number field for automation, with a key the host chooses whole (it need not sit under the
    /// dial's key).
    pub fn value_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.value_key = Some(key.into());
        self
    }

    /// Draws the knob.
    pub fn show(self, ui: &mut Ui) -> PanKnobOutput {
        let mut value = self.value;
        let shown = value.value().copied();
        let env = Env::of(ui);
        let decimals = self.decimals.min(3);
        let word = shown.map(|value| env.format().number(value, decimals));
        // The knob and its value stand centred over each other, as a strip's pan readout sits under its knob.
        let stack = Stack::new().show(ui, |ui, _| {
            let row = built_apart(|| Row::new().ltr_axis().fill_width().align(RowAlign::Center)).show(ui, |ui, _| {
                caption(self.captions.0.clone(), self.captions_tone).show(ui);
                let mut dial = AngleDial::new(value.reborrowed().reset(0.0))
                    .label(self.label.clone())
                    .range(self.range.clone())
                    .drag(DialDrag::Relative)
                    .sweep(135.0);
                if let Some(key) = &self.key {
                    dial = dial.automation_key(key.clone());
                }
                if let Some(word) = &word {
                    dial = dial.value_text(word.clone());
                }
                if let Some(tooltip) = &self.tooltip {
                    dial = dial.tooltip(tooltip.clone());
                }
                let edit = dial.show(ui);
                caption(self.captions.1.clone(), self.captions_tone).show(ui);
                edit
            });
            let typed = if self.value_field {
                Row::new()
                    .fill_width()
                    .align(RowAlign::Center)
                    .show(ui, |ui, _| {
                        let field = NumberField::new(self.label.clone(), Bind::given(shown));
                        let field = match &self.value_key {
                            Some(key) => field.automation_key(key.clone()),
                            None => field,
                        };
                        let field =
                            field.range(self.range.clone()).look(FieldLook::Inline).step(1.0).commit_decimals(decimals).max_decimals(decimals);
                        let field = if decimals > 0 { field.fixed_decimals(decimals) } else { field };
                        field.show(ui).edit.events.committed().copied().flatten()
                    })
                    .inner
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

/// An end caption of a pan knob, in `tone` when it has one.
fn caption(text: Label, tone: Option<Tone>) -> Text {
    match tone {
        Some(tone) => Text::new(text).tone(tone),
        None => Text::new(text),
    }
}

/// What [`PanKnob::show`] returns.
pub struct PanKnobOutput {
    /// The dial's edit.
    pub edit: EditResponse<f64>,
    /// The value committed in the inline field this pass.
    pub typed: Option<f64>,
}

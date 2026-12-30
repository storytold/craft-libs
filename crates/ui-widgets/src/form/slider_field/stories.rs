//! Stories of `SliderField`.

use super::SliderField;
use crate::contract::{Props as _, Show as _, ShowContainer as _, Validity};
use crate::layout_components::Stack;
use crate::runtime::env::{Message, UnitKind};
use crate::style::{DataChannel, Hue};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use crate::value_drag::{SliderScale, TrackPress};
use craft_behavior::Mixed;
use egui::Ui;

const PERCENT: std::ops::RangeInclusive<f64> = 0.0..=100.0;
const CAP: f64 = 80.0;

#[story(SliderField<'static>, covers = [], drive = Drive::Type("150"))]
fn slider_field_soft_range(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Gain", data.bind("gain", 75.0), PERCENT).numeric_range(0.0..=200.0).show(ui).into()
}

/// The caption and number field over the slider.
#[story(SliderField<'static>, covers = [Default], drive = Drive::Type("25"))]
fn slider_field(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Opacity", data.bind("opacity", 40.0), PERCENT).unit_kind(UnitKind::Percent).show(ui).into()
}

/// Words at the two ends of the track, as a softness or a contrast control names its extremes.
#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_end_words(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Softness", data.bind("softness", 50.0), PERCENT).marks_labelled([(0.0, "Soft"), (100.0, "Hard")]).show(ui).into()
}

#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_log(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Brush size", data.bind("size", 8.0), 1.0..=200.0).scale(SliderScale::Log).step(1.0).show(ui).into()
}

/// A whole-step slider whose field keeps finer typed values.
#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_typed_precision(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Size", data.bind("precise_size", 36.1231), 1.0..=100.0).step(1.0).typed_decimals(4).show(ui).into()
}

/// Fields that take typed values past the track: one held to -10..=10 over a 0..=1 track, one with no limit, as a
/// material input whose clamping is off. A value past the track puts the thumb at its nearer end.
#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_typed_range(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            let wide = SliderField::new("Strength", data.bind("strength", 4.0), 0.0..=1.0).typed_range(-10.0..=10.0).show(ui);
            SliderField::new("Offset", data.bind("offset", -2.5), 0.0..=1.0).typed_range(f64::NEG_INFINITY..=f64::INFINITY).show(ui);
            StoryOutput::from(wide)
        })
        .inner
        .unwrap_or_default()
}

/// A press on the track sets the value as the button goes down (`TrackPress::OnPress`): a brush setting whose
/// preview should answer the first touch.
#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_track_on_press(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Flow", data.bind("flow", 60.0), PERCENT).unit_kind(UnitKind::Percent).track_press(TrackPress::OnPress).show(ui).into()
}

/// The slider's fill in a channel's colour, as a colour panel's red channel reads.
#[story(SliderField<'static>, covers = [], drive = Drive::Type("25"), title = "Hued fill")]
fn slider_field_hued_fill(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Red", data.bind("red", 180.0), 0.0..=255.0).step(1.0).hue(Hue::from(DataChannel::Red)).show(ui).into()
}

#[story(SliderField<'static>, covers = [Mixed], drive = Drive::Never)]
fn slider_field_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    SliderField::new("Opacity", data.bind_mixed("mixed", Mixed::Mixed), PERCENT).show(ui).into()
}

#[story(SliderField<'static>, covers = [Invalid], drive = Drive::Never)]
fn slider_field_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_over = |value: &f64| if *value > CAP { Validity::Refuse(Message::new("Above the limit")) } else { Validity::Ok };
    SliderField::new("Opacity", data.bind("over", 95.0).check(refuse_over), PERCENT).show(ui).into()
}

#[story(SliderField<'static>, covers = [], drive = Drive::Type("25"), disabled_text = "Pick a layer first")]
fn slider_field_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tooltip = data.tooltip("The layer's opacity");
    SliderField::new("Opacity", data.bind("value", 40.0), PERCENT).tooltip(tooltip).show(ui).into()
}


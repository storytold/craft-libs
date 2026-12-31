//! Stories of `SliderField`.

use super::{SliderField, SliderFieldLayout};
use crate::choice::{Checkbox, CheckboxStyle};
use crate::contract::{Props as _, Show as _, ShowContainer as _, Validity};
use crate::layout_components::Stack;
use crate::runtime::env::{Message, UnitKind, with_env};
use crate::style::{Adjust, DataChannel, Hue, Stateful, States, SurfaceEdge};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use crate::text::NumberStyle;
use crate::value_drag::{SliderScale, SliderStyle, TrackPress};
use craft_behavior::Mixed;
use craft_theme::{Contrast, Rgba};
use egui::{Stroke, Ui, Vec2};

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

/// How far a compact track reaches, in points.
const SHORT_TRACK: f32 = 90.0;

/// A hollow ring for a knob, on a short track filled in the accent.
static RING_KNOB: Adjust<SliderStyle> = Adjust::new("story.ring-knob", |style, cx| {
    let color = &cx.tokens.color;
    let ring = |ink: Rgba| Stroke::new(cx.tokens.stroke.thick, cx.color(ink).egui());
    let knob = &mut style.knob.off;
    for (look, ink) in [
        (&mut knob.rest, color.text.normal),
        (&mut knob.hover, color.accent.indicator_hover),
        (&mut knob.pressed, color.accent.indicator_pressed),
        (&mut knob.disabled, color.text.disabled),
    ] {
        look.fill = cx.color(color.surface.panel).egui();
        look.edge = SurfaceEdge::Border(ring(ink));
        look.shadow = None;
    }
    style.thumb = Vec2::splat(cx.tokens.size.handle.md);
    style.length = SHORT_TRACK;
    let (on, off) = (cx.color(color.accent.indicator), cx.color(color.text.disabled));
    style.track.filled = Stateful::new(on).off(States::new(on, on, on, off));
});

/// The number as plain text, with no box round it. High contrast keeps the box.
static PLAIN_NUMBER: Adjust<NumberStyle> = Adjust::new("story.plain-number", |style, cx| {
    if cx.contrast() == Contrast::Standard {
        style.surface.kind = None;
        style.surface.border = None;
        style.surface.fill = Stateful::new(cx.color(Rgba::TRANSPARENT));
    }
});

/// A small box that keeps its fill when on, with its tick in the accent and no edge. High contrast keeps the edge.
static TICK: Adjust<CheckboxStyle> = Adjust::new("story.tick", |style, cx| {
    let color = &cx.tokens.color;
    let (well, tick, off) = (cx.color(color.surface.sunken), cx.color(color.accent.text), cx.color(color.text.disabled));
    style.well.fill = Stateful::new(well);
    if cx.contrast() == Contrast::Standard {
        style.well.border = None;
    }
    style.mark = Stateful::new(tick).off(States::new(tick, tick, tick, off));
    style.side = cx.tokens.size.icon.sm;
});

/// The same rows in the shared look and in an app's own, which starts from the shared one and changes a few values.
#[story(SliderField<'static>, covers = [], drive = Drive::Never)]
fn slider_field_adjusted_by_an_app(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    fn rows(ui: &mut Ui, data: &mut StoryData, key: &'static str) -> StoryOutput {
        let [size, flow, on] = match key {
            "shared" => ["shared_size", "shared_flow", "shared_on"],
            _ => ["app_size", "app_flow", "app_on"],
        };
        Stack::new()
            .show(ui, |ui, _| {
                let first = SliderField::new("Size", data.bind(size, 12.0), PERCENT).layout(SliderFieldLayout::Inline).show(ui);
                SliderField::new("Flow", data.bind(flow, 60.0), PERCENT).layout(SliderFieldLayout::Inline).show(ui);
                Checkbox::new(data.bind(on, true)).label("Follow path").show(ui);
                StoryOutput::from(first)
            })
            .inner
            .unwrap_or_default()
    }
    Stack::new()
        .show(ui, |ui, _| {
            let shared = rows(ui, data, "shared");
            with_env(
                ui,
                |app| {
                    app.adjust(&RING_KNOB).adjust(&PLAIN_NUMBER).adjust(&TICK);
                },
                |ui| rows(ui, data, "app"),
            );
            shared
        })
        .inner
        .unwrap_or_default()
}

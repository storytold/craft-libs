//! Stories of `Slider`, in the old gallery's groups: Values, Step, Disabled and Right to left as form rows, then the
//! groups the old gallery did not have.

use super::{Slider, SliderCapLook, SliderFill, SliderScale, SliderThumb, TrackPress};
use crate::contract::{Props as _, Show as _, ShowContainer as _, Validity};
use crate::display::Progress;
use crate::form::Field;
use crate::runtime::env::{Message, with_env};
use crate::style::{DataChannel, Hue, TrackFill};
use crate::testing::{Drive, Grip, StoryData, StoryOutput, story};
use crate::value_drag::{ControlSkin, TrackFace};
use craft_behavior::{Axis, Mixed};
use craft_theme::ControlSize;
use egui::Ui;

const RANGE: std::ops::RangeInclusive<f64> = 0.0..=100.0;
const CAP: f64 = 80.0;

#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Vertical table")]
fn slider_vertical_table(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const TABLE: &[(f64, f64)] = &[(0.0, 0.0), (25.0, 0.5), (100.0, 1.0)];
    Slider::new(data.bind("vertical", 25.0), RANGE)
        .axis(Axis::Y)
        .scale(SliderScale::Table(TABLE))
        .thumb(SliderThumb::Cap)
        .marks_labelled([(0.0, "Low"), (100.0, "High")])
        .label("Level")
        .show(ui)
        .into()
}

/// A mixing desk's cap with a ridged grip.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Ridged cap")]
fn slider_ridged_cap(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ridged(ui, data, SliderCapLook::Ridged)
}

#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Accented ridged cap")]
fn slider_accented_cap(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ridged(ui, data, SliderCapLook::AccentRidged)
}

fn ridged(ui: &mut Ui, data: &mut StoryData, look: SliderCapLook) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(look);
        },
        |ui| Slider::new(data.bind("level", 0.0), -24.0..=6.0).axis(Axis::Y).thumb(SliderThumb::Cap).label("Level").show(ui),
    )
    .into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Vertical tab")]
fn slider_vertical_tab(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("band", 0.0), -24.0..=24.0).axis(Axis::Y).thumb(SliderThumb::Tab).step(0.5).label("Band").show(ui).into()
}

/// A fader's cap slider in a scope whose `ControlSkin` is the console skin: a narrow dark slot and a tall lit cap with
/// a groove at the value. The marks and their labels stay the slider's own; keys, drags and the accessible value are
/// the same as the built-in look's.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Skins", title = "Console fader")]
fn slider_console_fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlSkin::console());
        },
        |ui| {
            Slider::new(data.bind("volume", 0.0).reset(0.0), -60.0..=12.0)
                .axis(Axis::Y)
                .thumb(SliderThumb::Cap)
                .marks_labelled([(12.0, "12"), (0.0, "0"), (-12.0, "-12"), (-30.0, "-30"), (-60.0, "-60")])
                .label("Volume")
                .show(ui)
        },
    )
    .into()
}

/// A disabled console fader: its cap is drawn flat in the theme's disabled colours, as a disabled built-in cap is.
#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Skins", title = "Console fader, disabled")]
fn slider_console_fader_disabled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlSkin::console());
        },
        |ui| {
            Slider::new(data.bind("volume", -12.0).reset(0.0), -60.0..=12.0)
                .axis(Axis::Y)
                .thumb(SliderThumb::Cap)
                .marks_labelled([(12.0, "12"), (0.0, "0"), (-12.0, "-12"), (-30.0, "-30"), (-60.0, "-60")])
                .label("Volume")
                .enabled(false)
                .show(ui)
        },
    )
    .into()
}

/// A slider of the "Values" group: `label` at `start` over 0 to 100.
fn value_row(ui: &mut Ui, data: &mut StoryData, label: &str, start: f64) -> StoryOutput {
    Slider::new(data.bind_ranged("value", start, RANGE), RANGE).label(label.to_owned()).show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Values", title = "Minimum")]
fn slider_minimum(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    value_row(ui, data, "Minimum", 0.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Middle")]
fn slider_middle(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    value_row(ui, data, "Middle", 50.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Values", title = "Maximum")]
fn slider_maximum(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    value_row(ui, data, "Maximum", 100.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Values", title = "Power 2")]
fn slider_power(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 25.0, RANGE), RANGE).scale(SliderScale::Power(2.0)).label("Power 2").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Step, group = "Values", title = "Log")]
fn slider_log(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const LOG: std::ops::RangeInclusive<f64> = 1.0..=1000.0;
    Slider::new(data.bind_ranged("value", 100.0, LOG), LOG).scale(SliderScale::Log).label("Log").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Values", title = "Marks")]
fn slider_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 50.0, RANGE), RANGE).marks(&[0.0, 25.0, 50.0, 100.0]).label("Marks").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Values", title = "Triangle, ticks")]
fn slider_triangle_ticks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 30.0, RANGE), RANGE).thumb(SliderThumb::Triangle).ticks(10).label("Triangle").show(ui).into()
}

/// A press on the track sets the value as the button goes down, not on its release (`TrackPress::OnPress`): the
/// thumb answers the first touch, as an editor's live preview wants.
#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Track press", title = "On press")]
fn slider_track_on_press(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 50.0, RANGE), RANGE).track_press(TrackPress::OnPress).label("On press").show(ui).into()
}

/// A slider of the "Step" group: steps of `step` from `start`.
fn step_row(ui: &mut Ui, data: &mut StoryData, step: f64, start: f64) -> StoryOutput {
    Slider::new(data.bind_ranged("value", start, RANGE), RANGE).step(step).label(format!("Step {step}")).show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Step, group = "Step", title = "Step 10")]
fn slider_step_10(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    step_row(ui, data, 10.0, 40.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Step, group = "Step", title = "Step 25")]
fn slider_step_25(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    step_row(ui, data, 25.0, 50.0)
}

/// A disabled slider of the "Disabled" group.
fn disabled_row(ui: &mut Ui, data: &mut StoryData, label: &str, start: f64) -> StoryOutput {
    Slider::new(data.bind_ranged("value", start, RANGE), RANGE).label(label.to_owned()).enabled(false).show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Disabled", title = "Disabled 1")]
fn slider_disabled_1(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    disabled_row(ui, data, "Disabled 1", 0.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Disabled", title = "Disabled 2")]
fn slider_disabled_2(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    disabled_row(ui, data, "Disabled 2", 30.0)
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Disabled", title = "Disabled 3")]
fn slider_disabled_3(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    disabled_row(ui, data, "Disabled 3", 100.0)
}

/// A slider of an app that sets `TrackFill::Accent` at its root: the filled part in the accent on an outline groove.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Accent fill")]
fn slider_accent_fill(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(TrackFill::Accent);
        },
        |ui| value_row(ui, data, "Opacity", 60.0),
    )
}

/// A slider of an app that sets `TrackFill::Plain` at its root: the groove alone, the thumb the one mark of the value.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Values", title = "Plain track")]
fn slider_plain_track(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(TrackFill::Plain);
        },
        |ui| value_row(ui, data, "Sensitivity", 60.0),
    )
}

/// With the direction set to right to left the label moves to the right; the slider keeps its geometry.
#[story(Slider<'static>, covers = [], drive = Drive::Step, group = "Right to left", title = "Opacity")]
fn slider_right_to_left(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 25.0, RANGE), RANGE).step(1.0).label("Opacity").show(ui).into()
}

#[story(Slider<'static>, covers = [Default], drive = Drive::Step, group = "Playground", title = "Opacity")]
fn slider(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let disabled = *data.value("disabled", false);
    let unfilled = *data.value("unfilled_track", false);
    Slider::new(data.bind_ranged("value", 40.0, RANGE), RANGE)
        .label("Opacity")
        .size(size)
        .enabled(!disabled)
        .fill(if unfilled { SliderFill::None } else { SliderFill::Start })
        .show(ui)
        .into()
}

#[story(Slider<'static>, covers = [Mixed], drive = Drive::Never, group = "States", title = "Mixed")]
fn slider_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_mixed("mixed", Mixed::Mixed), RANGE).label("Opacity").show(ui).into()
}

#[story(Slider<'static>, covers = [Invalid], drive = Drive::Never, group = "States", title = "Above the limit")]
fn slider_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_over = |value: &f64| if *value > CAP { Validity::Refuse(Message::new("Above the limit")) } else { Validity::Ok };
    Slider::new(data.bind("over", 95.0).check(refuse_over), RANGE).label("Opacity").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Looks", title = "Labelled marks")]
fn slider_labelled_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let marks = [(0.0, "Off"), (50.0, "Half"), (100.0, "Full")];
    Slider::new(data.bind("value", 50.0), RANGE).marks_labelled(marks).label("Opacity").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Looks", title = "Unfilled")]
fn slider_unfilled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("value", 40.0), RANGE).fill(SliderFill::None).label("Opacity").show(ui).into()
}

/// A value either side of zero: the fill runs from the zero mark to the thumb, as an exposure offset reads.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Fill", title = "Signed")]
fn slider_signed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const SIGNED: std::ops::RangeInclusive<f64> = -100.0..=100.0;
    Slider::new(data.bind_ranged("value", -30.0, SIGNED), SIGNED).fill(SliderFill::From(0.0)).label("Exposure").show(ui).into()
}

/// A value round a neutral middle: the fill runs from the middle mark to the thumb.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Fill", title = "Centred")]
fn slider_centred(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const SCALE: std::ops::RangeInclusive<f64> = 0.0..=200.0;
    Slider::new(data.bind_ranged("value", 140.0, SCALE), SCALE).fill(SliderFill::From(100.0)).label("Scale").show(ui).into()
}

/// The fill in a channel's colour, as a red channel's level reads.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Fill", title = "Hued fill")]
fn slider_hued_fill(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind_ranged("value", 60.0, RANGE), RANGE).hue(Hue::from(DataChannel::Red)).label("Red").show(ui).into()
}

/// A vertical track that rises from the bottom, as a size weight beside a preview reads.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), group = "Vertical", title = "Size weight")]
fn slider_vertical(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const WEIGHT: std::ops::RangeInclusive<f64> = 0.0..=1.0;
    Slider::new(data.bind_ranged("value", 0.4, WEIGHT), WEIGHT).step(0.05).axis(Axis::Y).label("Size weight").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Vertical", title = "Disabled")]
fn slider_vertical_disabled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const WEIGHT: std::ops::RangeInclusive<f64> = 0.0..=1.0;
    Slider::new(data.bind_ranged("value", 0.4, WEIGHT), WEIGHT).step(0.05).axis(Axis::Y).label("Size weight").enabled(false).show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Looks", title = "Value in words")]
fn slider_value_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("value", 40.0), RANGE).value_text("40 percent").label("Opacity").show(ui).into()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Looks", title = "Track face")]
fn slider_track_face(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("value", 40.0), RANGE).track_face(TrackFace::new(Progress::new(1.0).label("Track"))).label("Hue").show(ui).into()
}

/// A slider shown in a field: the story's subject is the slider, and its value changes through its own thumb.
#[story(Slider<'static>, covers = [], drive = Drive::Drag(Grip::new(Slider::THUMB)), title = "In a field")]
fn slider_in_a_field(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Field::new("Opacity").show(ui, |ui, _| Slider::new(data.bind("value", 40.0), 0.0..=100.0).label("Opacity").show(ui));
    shown.inner.map(StoryOutput::from).unwrap_or_default()
}

#[story(Slider<'static>, covers = [], drive = Drive::Never, group = "Marks", title = "Fallback marks")]
fn slider_fallback_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("fallback_marks", 50.0), RANGE)
        .marks_labelled([(0.0, "Low"), (25.0, "Quarter"), (50.0, "Middle"), (75.0, "Three quarters"), (100.0, "High")])
        .fallback_marks_labelled([(0.0, "Low"), (50.0, "Middle"), (100.0, "High")])
        .label("Level")
        .show(ui)
        .into()
}

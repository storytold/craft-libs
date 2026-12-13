//! Stories of `AngleDial`.

use super::{AngleDial, AngleOrientation, DialDrag, DialLook, FACE};
use crate::contract::{Props as _, Show as _, Validity};
use crate::runtime::env::{Message, with_env};
use crate::testing::{Drive, Grip, StoryData, StoryOutput, story};
use crate::value_drag::ControlSkin;
use craft_behavior::Mixed;
use craft_theme::ControlSize;
use egui::Ui;

const ANGLE: f64 = 120.0;
const CAP: f64 = 90.0;

#[story(AngleDial<'static>, covers = [Default], drive = Drive::Step)]
fn angle_dial(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let ranges = [("-180 to 180", -180.0..=180.0), ("-360 to 360", -360.0..=360.0), ("0 to 90", 0.0..=90.0)];
    let range = data.choice("range", -180.0..=180.0, &ranges).clone();
    let orientation = *data.choice(
        "orientation",
        AngleOrientation::CounterClockwise,
        &[("counter-clockwise", AngleOrientation::CounterClockwise), ("Clockwise", AngleOrientation::Clockwise)],
    );
    let size = *data.choice("size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let disabled = *data.value("disabled", false);
    AngleDial::new(data.bind_ranged("angle", ANGLE, 0.0..=360.0))
        .label("Angle")
        .range(range)
        .orientation(orientation)
        .size(size)
        .enabled(!disabled)
        .show(ui)
        .into()
}

#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)))]
fn angle_dial_drag(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", ANGLE)).label("Angle").show(ui).into()
}

#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)))]
fn angle_dial_relative_sweep(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 0.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui).into()
}

/// A pan dial in an app that sets `DialLook::Ring` at its root: an open ring and a needle in the ring's ink, brighter
/// under the pointer, with nothing filled and no centre dot or sweep arc.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Variants", title = "Ring")]
fn angle_dial_ring(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DialLook::Ring);
        },
        |ui| AngleDial::new(data.bind("angle", 0.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui),
    )
    .into()
}

/// A pan dial in a scope whose `ControlSkin` is the console skin: a shaded knob with a ring and a pointer, inside an
/// arc lit from its centre to the value. Keys, drags, the focus ring and the accessible value are the dial's own.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Variants", title = "Console skin")]
fn angle_dial_console(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlSkin::console());
        },
        |ui| AngleDial::new(data.bind("angle", -45.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui),
    )
    .into()
}

#[story(AngleDial<'static>, covers = [Mixed], drive = Drive::Never)]
fn angle_dial_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind_mixed("mixed", Mixed::Mixed)).label("Angle").show(ui).into()
}

#[story(AngleDial<'static>, covers = [Invalid], drive = Drive::Never)]
fn angle_dial_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_over = |angle: &f64| if *angle > CAP { Validity::Refuse(Message::new("Above the limit")) } else { Validity::Ok };
    AngleDial::new(data.bind("over", ANGLE).check(refuse_over)).label("Angle").show(ui).into()
}

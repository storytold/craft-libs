//! Stories of `AngleDial`.

use super::{AngleDial, AngleOrientation, DialDrag, DialDragAxes, DialFill, DialLook, DialSize, DialTravel, FACE};
use crate::contract::{Props as _, Show as _, ShowContainer as _, Validity};
use crate::layout_components::Row;
use crate::runtime::env::{Message, with_env};
use crate::testing::{Drive, Grip, StoryData, StoryOutput, story};
use crate::value_drag::ControlSkin;
use craft_behavior::Mixed;
use craft_theme::ControlSize;
use egui::Ui;

const ANGLE: f64 = 120.0;
const CAP: f64 = 90.0;
/// A level knob's range and step: a share of its travel, as a mixer's volume and pitch knobs read it.
const LEVEL: std::ops::RangeInclusive<f64> = 0.0..=1.0;
const LEVEL_STEP: f64 = 0.01;
/// Half a level knob's travel, clockwise each side of 12 o'clock: three quarters of a turn in all.
const KNOB_SWEEP: f64 = 135.0;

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
    AngleDial::new(data.bind_ranged("angle", ANGLE, 0.0..=360.0).reset(0.0))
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

/// A relative dial that turns only with vertical movement.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE).toward(egui::Vec2::Y)), group = "Variants", title = "Vertical drag")]
fn angle_dial_vertical_drag(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DialDragAxes::Vertical);
        },
        |ui| AngleDial::new(data.bind("angle", 0.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui),
    )
    .into()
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

/// A mixing desk's rotary knob. Its index stays legible even in densely packed rows of icon-sized controls.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Variants", title = "Rotary knob")]
fn angle_dial_knob(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice(
        "size",
        DialSize::Small,
        &[("Icon", DialSize::Icon), ("Small", DialSize::Small), ("Panel", DialSize::Panel), ("Standard", DialSize::Standard)],
    );
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DialLook::Knob).set(size);
        },
        |ui| {
            AngleDial::new(data.bind("volume", 0.8).reset(0.8))
                .label("Volume")
                .range(LEVEL)
                .step(LEVEL_STEP)
                .drag(DialDrag::Relative)
                .sweep(KNOB_SWEEP)
                .fill(DialFill::FromStart)
                .show(ui)
        },
    )
    .into()
}

/// A pan dial in an app that sets `DialTravel::Fixed` at its root: a drag of that many points goes over the whole range.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Variants", title = "Long travel")]
fn angle_dial_travel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DialTravel::Fixed(280));
        },
        |ui| AngleDial::new(data.bind("angle", 0.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui),
    )
    .into()
}

/// A master volume knob: the value lit along the sweep from the range's start, with no scale. A plain click on the
/// face moves nothing and comes out as the response's click, which a host can act on (a send that connects on a
/// click); the readout counts them.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Fills", title = "Lit arc from start")]
fn angle_dial_fill_from_start(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = AngleDial::new(data.bind("volume", 0.8).reset(0.8))
        .label("Volume")
        .range(LEVEL)
        .step(LEVEL_STEP)
        .drag(DialDrag::Relative)
        .sweep(KNOB_SWEEP)
        .fill(DialFill::FromStart)
        .show(ui);
    let clicks = data.value("clicks", 0_u32);
    if shown.events.is_empty() && crate::contract::clicked(&shown.response) {
        *clicks += 1;
    }
    let readout = format!("Plain clicks: {clicks}");
    StoryOutput::from(shown).readout(readout)
}

/// A master pitch knob: its default is the centre, so the value is lit from the middle of the sweep, over a scale of
/// twenty dots.
#[story(AngleDial<'static>, covers = [], drive = Drive::Drag(Grip::new(FACE)), group = "Fills", title = "Lit arc from centre with scale")]
fn angle_dial_fill_from_centre(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("pitch", 0.65).reset(0.5))
        .label("Pitch")
        .range(LEVEL)
        .step(LEVEL_STEP)
        .drag(DialDrag::Relative)
        .sweep(KNOB_SWEEP)
        .fill(DialFill::FromCentre)
        .scale(20)
        .show(ui)
        .into()
}

/// A dial at each size from a full control through a parameter bank, header and icon.
#[story(AngleDial<'static>, covers = [], drive = Drive::Never, group = "Sizes", title = "Dial sizes")]
fn angle_dial_sizes(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Row::new()
        .show(ui, |ui, _| {
            for (size, label) in [(DialSize::Standard, "Standard"), (DialSize::Panel, "Panel"), (DialSize::Small, "Small"), (DialSize::Icon, "Icon")]
            {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(size);
                    },
                    |ui| {
                        AngleDial::new(data.bind(label, 0.65).reset(0.5))
                            .label(label)
                            .range(LEVEL)
                            .step(LEVEL_STEP)
                            .drag(DialDrag::Relative)
                            .sweep(KNOB_SWEEP)
                            .fill(DialFill::FromCentre)
                            .id_salt(label)
                            .show(ui);
                    },
                );
            }
        })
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

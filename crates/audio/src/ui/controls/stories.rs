//! Stories of the mixer controls.

use super::{Fader, PanKnob};
use craft_behavior::PartKey;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use craft_ui::value_drag::{ControlSkin, Slider};
use egui::Ui;

const MARKS: &[f64] = &[-96.0, -60.0, -30.0, -18.0, -12.0, -6.0, 0.0, 6.0, 15.0];
const THIN: &[f64] = &[-96.0, -30.0, -12.0, 0.0, 15.0];

fn fader_at(ui: &mut Ui, data: &mut StoryData, value: f64) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", value), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .thin_marks(THIN.to_vec())
        .floor_text("-∞".into())
        .reset(0.0)
        .show(ui)
        .into()
}

#[story(Fader<'static>, covers = [], drive = Drive::DragChild(Grip::new(Slider::THUMB).toward(egui::Vec2::Y)))]
fn fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    fader_at(ui, data, 0.0)
}

#[story(Fader<'static>, covers = [], drive = Drive::Never)]
fn fader_short(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ui.set_max_height(Env::of(ui).tokens.size.length.track);
    fader_at(ui, data, 0.0)
}

#[story(Fader<'static>, covers = [], drive = Drive::Never)]
fn fader_floor(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    fader_at(ui, data, -96.0)
}

#[story(Fader<'static>, covers = [], drive = Drive::Never)]
fn fader_unit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .thin_marks(THIN.to_vec())
        .floor_text("-∞".into())
        .unit("dB".into())
        .show(ui)
        .into()
}

#[story(PanKnob<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))))]
fn pan_knob(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    PanKnob::new("Pan", data.bind("pan", 0.0)).show(ui).edit.into()
}

#[story(PanKnob<'static>, covers = [], drive = Drive::Never)]
fn pan_knob_left(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    PanKnob::new("Pan", data.bind("pan", -75.0)).show(ui).edit.into()
}

/// The fader and the pan knob in a scope whose `ControlSkin` is the console skin, as a mixing console draws them; their
/// marks, captions and value field are the controls' own.
#[story(Fader<'static>, covers = [], drive = Drive::DragChild(Grip::new(Slider::THUMB).toward(egui::Vec2::Y)), group = "Skins", title = "Console")]
fn fader_console(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlSkin::console());
        },
        |ui| fader_at(ui, data, 0.0),
    )
}

/// The pan knob under the console skin: see [`fader_console`].
#[story(PanKnob<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))), group = "Skins", title = "Console")]
fn pan_knob_console(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlSkin::console());
        },
        |ui| PanKnob::new("Pan", data.bind("pan", -45.0)).show(ui).edit,
    )
    .into()
}

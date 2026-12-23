//! Stories of the mixer controls.

use super::{Fader, PanKnob, ParamCell, ParamControl, ParamLayout};
use craft_behavior::{ColumnWidth, PartKey};
use craft_ui::contract::{LeastWidth, ShowContainer as _};
use craft_ui::layout_components::Grid;
use craft_ui::runtime::env::{Env, Label, with_env};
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

/// A fader with the host's tooltip in place of the default "Drag to set ..." (L-196).
#[story(Fader<'static>, covers = [], drive = Drive::Never)]
fn fader_tooltip(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .reset(0.0)
        .tooltip("Drag to set the track's volume; double-click for 0 dB")
        .show(ui)
        .into()
}

#[story(PanKnob<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))))]
fn pan_knob(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    PanKnob::new("Pan", data.bind("pan", 0.0)).show(ui).edit.into()
}

/// A dial cell: the parameter's name over a knob, dragged up or down from where it is pressed, hinted by the host's
/// tooltip.
#[story(ParamCell<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))))]
fn param_cell_dial(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ParamCell::new("Mix", ParamControl::Dial(data.bind("mix", 0.5), 0.0..=1.0)).tooltip("Drag up or down to set the mix").show(ui).into()
}

/// An instrument's knob cell (`ParamLayout::CaptionBelow`): the knob, the parameter's name under it, then its value.
#[story(ParamCell<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))), title = "Caption below the dial")]
fn param_cell_caption_below(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ParamCell::new("Attack", ParamControl::Dial(data.bind("attack", 0.3), 0.0..=1.0))
        .value_text("120 ms")
        .layout(ParamLayout::CaptionBelow)
        .show(ui)
        .into()
}

/// The lowest frequency of the log range story, in Hz.
const LOG_LOW: f64 = 20.0;
/// The highest frequency of the log range story, in Hz.
const LOG_HIGH: f64 = 20_000.0;

/// A dial over a wide range: the host turns the knob over 0 to 1 and reads it in Hz on a log taper, so the text under
/// the knob is the frequency and not the knob's own value.
#[story(ParamCell<'static>, covers = [], drive = Drive::DragChild(Grip::new(PartKey::new("face"))))]
fn param_cell_log_range(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let turn = *data.value("cutoff", 0.5_f64);
    let hertz = LOG_LOW * (turn.clamp(0.0, 1.0) * (LOG_HIGH / LOG_LOW).log2()).exp2();
    let text = format!("{} Hz", Env::of(ui).format().number(hertz, 0));
    ParamCell::new("Cutoff", ParamControl::Dial(data.bind("cutoff", 0.5), 0.0..=1.0)).value_text(text).show(ui).into()
}

/// A choice cell: a button showing the chosen filter type; a click steps to the next type and a secondary click back,
/// both wrapping.
#[story(ParamCell<'static>, covers = [], drive = Drive::Activate)]
fn param_cell_steps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let choices: [Label; 3] = ["Low pass".into(), "Band pass".into(), "High pass".into()];
    ParamCell::new("Filter", ParamControl::Steps(data.bind("filter", 0usize), &choices)).show(ui).into()
}

/// A bank of knobs with filled push buttons leaves its choice values in the accent ink.
#[story(ParamCell<'static>, covers = [], drive = Drive::Activate)]
fn param_cell_filled_steps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(craft_ui::buttons::PushButtonLook::Filled);
        },
        |ui| {
            let choices: [Label; 3] = ["Off".into(), "Low pass".into(), "High pass".into()];
            ParamCell::new("Filter", ParamControl::Steps(data.bind("filter", 0usize), &choices))
                .layout(ParamLayout::CaptionBelow)
                .step_well(LeastWidth::StripLarge)
                .show(ui)
                .into()
        },
    )
}

/// A plugin's parameters as a six-column grid of cells, dials and choices mixed, as a device panel lays them out. Each
/// cell is keyed `plugin.<parameter>` (`ParamCell::automation_key`), so a script finds and drives it by name.
#[story(ParamCell<'static>, covers = [], drive = Drive::Never)]
fn param_cell_grid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const DIALS: [(&str, &str, f64); 5] =
        [("Drive", "drive", 0.3), ("Tone", "tone", 0.6), ("Attack", "attack", 0.1), ("Release", "release", 0.4), ("Mix", "mix", 1.0)];
    let shapes: [Label; 3] = ["Sine".into(), "Square".into(), "Saw".into()];
    let modes: [Label; 2] = ["Stereo".into(), "Mono".into()];
    let shown = Grid::new(&[ColumnWidth::Content; 6]).show(ui, |ui, _| {
        ParamCell::new("Shape", ParamControl::Steps(data.bind("shape", 0usize), &shapes)).automation_key("plugin.shape").show(ui);
        for (label, name, at) in DIALS {
            ParamCell::new(label, ParamControl::Dial(data.bind(name, at), 0.0..=1.0)).automation_key(format!("plugin.{name}")).show(ui);
        }
        ParamCell::new("Mode", ParamControl::Steps(data.bind("mode", 0usize), &modes)).automation_key("plugin.mode").show(ui);
    });
    shown.output.into()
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

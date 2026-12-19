//! Stories of `Switch`.

use super::Switch;
use crate::contract::{Props as _, Show as _, ShowContainer as _, Validity};
use crate::display::Divider;
use crate::layout_components::Stack;
use crate::runtime::env::Message;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::Mixed;
use egui::Ui;

/// A label too long for one line of the card: it wraps, the track on its first line.
const LONG_LABEL: &str = "Show the transform controls on the selected layer whenever the move tool is active";

/// The settings list's rows: value name, label and starting state. The last row is disabled.
const SETTINGS: [(&str, &str, bool); 4] = [
    ("autosave", "Autosave every five minutes", true),
    ("rulers", "Show rulers", false),
    ("snap", "Snap to the pixel grid", true),
    ("gpu", "Use the graphics card", true),
];

/// The switches of an app that sets `ChoiceLook::Well` at its root: off, the edged well with a ringed knob; on, the track
/// lit in the normal ink under a knob of the panel's colour.
#[story(Switch<'static>, covers = [], drive = Drive::Never, group = "Looks", title = "Well")]
fn switch_well(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut output = StoryOutput::default();
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::super::ChoiceLook::Well);
        },
        |ui| {
            Stack::new().show(ui, |ui, _| {
                output = Switch::new(data.bind("on", true)).label("Reduce Rumble").show(ui).into();
                Switch::new(data.bind("off", false)).label("Reduce Noise").show(ui);
                Switch::new(data.bind("disabled", true)).label("Disabled (on)").enabled(false).show(ui);
            })
        },
    );
    output
}

/// Lamp switches, as in a rack row. Only the enabled off lamp has a dash. Each keeps its accessible name.
#[story(Switch<'static>, covers = [], group = "Looks", title = "Lamp")]
fn switch_lamp(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut output = StoryOutput::default();
    Stack::new().show(ui, |ui, _| {
        output = Switch::new(data.bind("on", true)).look(super::SwitchLook::Lamp).label("Synth on").show(ui).into();
        Switch::new(data.bind("off", false)).look(super::SwitchLook::Lamp).label("Drums on").show(ui);
        Switch::new(data.bind("disabled", true)).look(super::SwitchLook::Lamp).label("Bass on").enabled(false).show(ui);
        Switch::new(data.bind("disabled_off", false)).look(super::SwitchLook::Lamp).label("Lead on").enabled(false).show(ui);
        Switch::new(data.bind_mixed("mixed", Mixed::Mixed)).look(super::SwitchLook::Lamp).label("Group on").show(ui);
    });
    output
}

/// Switches in the field lamp look (`SwitchLook::FieldLamp`), as a dialog's on/off settings: each lamp fills a
/// control-high square in the field column beside its row's label; on, off, and a disabled one that is on.
#[story(Switch<'static>, covers = [], group = "Looks", title = "Field lamp")]
fn switch_field_lamp(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut output = StoryOutput::default();
    Stack::new().show(ui, |ui, _| {
        crate::form::Field::new("Master effects").id_salt("on").show(ui, |ui, _| {
            output = Switch::new(data.bind("on", true)).look(super::SwitchLook::FieldLamp).label("Master effects").show(ui).into();
        });
        crate::form::Field::new("Dither").id_salt("off").show(ui, |ui, _| {
            Switch::new(data.bind("off", false)).look(super::SwitchLook::FieldLamp).label("Dither").show(ui);
        });
        crate::form::Field::new("Loop").id_salt("disabled").enabled(false).show(ui, |ui, _| {
            Switch::new(data.bind("disabled", true)).look(super::SwitchLook::FieldLamp).label("Loop").show(ui);
        });
    });
    output
}

#[story(Switch<'static>, covers = [Default], group = "States", title = "Off")]
fn switch(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind("on", false)).label("Show rulers").show(ui).into()
}

#[story(Switch<'static>, covers = [], group = "States", title = "On")]
fn switch_on(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind("on", true)).label("Show rulers").show(ui).into()
}

#[story(Switch<'static>, covers = [], group = "States", title = "Long label")]
fn switch_long_label(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind("on", true)).label(LONG_LABEL).show(ui).into()
}

#[story(Switch<'static>, covers = [Mixed], drive = Drive::Never)]
fn switch_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind_mixed("mixed", Mixed::Mixed)).label("Show rulers").show(ui).into()
}

#[story(Switch<'static>, covers = [Invalid], drive = Drive::Never)]
fn switch_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_on = |on: &bool| if *on { Validity::Refuse(Message::new("This cannot be on")) } else { Validity::Ok };
    Switch::new(data.bind("invalid", true).check(refuse_on)).label("Lock aspect").show(ui).into()
}

#[story(Switch<'static>, covers = [], disabled_text = "Turn on the grid first")]
fn switch_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tooltip = data.tooltip("Snap to the grid");
    Switch::new(data.bind("on", false)).label("Snap").tooltip(tooltip).show(ui).into()
}

#[story(Switch<'static>, covers = [], drive = Drive::Never, group = "States", title = "Disabled off")]
fn switch_disabled_off(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind("off", false)).label("Disabled (off)").enabled(false).show(ui).into()
}

#[story(Switch<'static>, covers = [], drive = Drive::Never, group = "States", title = "Disabled on")]
fn switch_disabled_on(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Switch::new(data.bind("on", true)).label("Disabled (on)").enabled(false).show(ui).into()
}

/// A settings list: one switch per row between dividers, the last one disabled.
#[story(Switch<'static>, covers = [], drive = Drive::Never, group = "Settings", title = "Settings")]
fn switch_settings(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            for (at, (name, label, on)) in SETTINGS.into_iter().enumerate() {
                if at > 0 {
                    Divider::horizontal().show(ui);
                }
                Switch::new(data.bind(name, on)).label(label).enabled(at + 1 < SETTINGS.len()).show(ui);
            }
        })
        .into()
}

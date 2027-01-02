//! Stories of `Lamp`.

use super::Lamp;
use crate::contract::{Show as _, ShowContainer as _};
use crate::layout_components::Row;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_theme::variant::Tone;
use egui::Ui;

/// Every tone with its name, in the order the tones' lamps show.
const TONES: [(Tone, &str); 6] =
    [(Tone::Neutral, "Neutral"), (Tone::Accent, "Accent"), (Tone::Good, "Good"), (Tone::Warn, "Warn"), (Tone::Bad, "Bad"), (Tone::Info, "Info")];

#[story(Lamp, covers = [Default], drive = Drive::Never, group = "Levels", title = "Off")]
fn lamp(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Lamp::new("Recording", 0.0).tone(Tone::Bad).show(ui).into()
}

/// A lamp half lit, as one is halfway through easing on or off.
#[story(Lamp, covers = [], drive = Drive::Never, group = "Levels", title = "Half")]
fn lamp_half(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Lamp::new("Recording", 0.5).tone(Tone::Bad).show(ui).into()
}

#[story(Lamp, covers = [], drive = Drive::Never, group = "Levels", title = "On")]
fn lamp_on(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Lamp::new("Recording", 1.0).tone(Tone::Bad).show(ui).into()
}

#[story(Lamp, covers = [], drive = Drive::Never, group = "Levels", title = "Activity dot")]
fn lamp_dot(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Lamp::new("Playing", 1.0).tone(Tone::Good).dot().show(ui).into()
}

/// A lit lamp in every tone, each named by its tone.
#[story(Lamp, covers = [], drive = Drive::Never, group = "Tones", title = "Each tone")]
fn lamp_tones(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Row::new()
        .show(ui, |ui, _| {
            for (tone, name) in TONES {
                Lamp::new(name, 1.0).tone(tone).show(ui);
            }
        })
        .into()
}

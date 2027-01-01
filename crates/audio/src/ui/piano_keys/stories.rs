//! Stories of `PianoKeys`: a vertical gutter alone, with pad names and with a chord held, and a horizontal keyboard.

use super::{PianoKeys, PianoKeysAxis};
use crate::ui::pads::{Pad, PadGrid, PadSlide};
use craft_behavior::keyed;
use craft_ui::contract::{Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The pad names of a drum kit's first eight keys, from C2; the keys after them keep their note names.
fn pad_name(key: u8) -> Option<String> {
    const PADS: [&str; 8] = ["Kick", "Rim", "Snare", "Clap", "Low tom", "Closed hat", "Mid tom", "Open hat"];
    PADS.get(usize::from(key.checked_sub(24)?)).map(|name| (*name).to_string())
}

/// Two octaves from C4, in the gutter's own rows: every white key named.
#[story(PianoKeys<'static>, covers = [Default], drive = Drive::Never, title = "Standalone")]
fn piano_keys_standalone(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    PianoKeys::new("Keys", 48..=71).show(ui).into()
}

/// A kit's keys: the pads go by their names, black keys too, and the keys past them by their note names.
#[story(PianoKeys<'static>, covers = [], drive = Drive::Never, title = "Pad names")]
fn piano_keys_pad_names(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    PianoKeys::new("Pads", 24..=35).names(&pad_name).show(ui).into()
}

/// A C major chord the host holds, from a MIDI keyboard: every held key lit.
#[story(PianoKeys<'static>, covers = [], drive = Drive::Never, title = "A chord held")]
fn piano_keys_chord_held(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    PianoKeys::new("Keys", 48..=71).held(&[60, 64, 67]).show(ui).into()
}

/// A playing keyboard of two octaves from C4, its first black key held.
#[story(PianoKeys<'static>, covers = [], drive = Drive::Never, title = "Horizontal, two octaves, black key held")]
fn piano_keys_horizontal(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    PianoKeys::new("Keyboard", 48..=71).axis(PianoKeysAxis::Horizontal).held(&[49]).show(ui).into()
}

/// A bank and a keyboard sharing one pointer press in either direction.
#[story(PianoKeys<'static>, covers = [], drive = Drive::Never, title = "Slide from pads to keys")]
fn piano_keys_with_pads(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    // The pads are wider than the keyboard: the stack around both is the story's own node, and it mirrors them together.
    let shown = Stack::new().show(ui, |ui, _| {
        let mut slide = PadSlide::default();
        let notes = [60u8, 62, 64, 65];
        let pads = PadGrid::new("Pads")
            .slide_with_keys(&mut slide)
            .show_items(ui, &keyed(&notes, |note| *note), &mut |note, _| Pad::new(super::note_name(*note)));
        StoryOutput::from(PianoKeys::new("Keyboard", 60..=71).axis(PianoKeysAxis::Horizontal).with_pads(slide, &pads).show(ui))
    });
    let keys = shown.inner.unwrap_or_default();
    StoryOutput { id: StoryOutput::from(shown.output).id, ..keys }
}

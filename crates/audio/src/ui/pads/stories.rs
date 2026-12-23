//! Stories of `PadGrid` and `Pad`: a bank of sixteen pads bottom-up, a named kit with its notes in the corners, pads
//! the host holds, a selected pad, and the empty and one-pad grids.

use super::{Pad, PadGrid, PadLayout, PadOrder, pad_key};
use craft_behavior::{Selection, keyed};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowCollection as _};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The automation key of the stories' grids.
const GRID: &str = "pads";

/// The pads of a bank: one per index.
fn bank(count: usize) -> Vec<usize> {
    (0..count).collect()
}

/// The face of the pad at `index`, numbered from 1 and keyed by its index.
fn numbered(index: usize) -> Pad {
    Pad::new(format!("{}", index + 1)).automation_key(pad_key(GRID, index))
}

/// The names of a drum kit's first pads, from C2.
const KIT: [&str; 8] = ["Kick", "Rim", "Snare", "Clap", "Low tom", "Closed hi-hat", "Mid tom", "Open hi-hat with a long tail"];

/// The note letters of a pad's key, counted from C2.
const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Sixteen empty pads, four by four, the first at the bottom start and the numbers rising upward.
#[story(PadGrid<'static, usize>, covers = [Default, Many], drive = Drive::Never)]
fn pad_grid_sixteen_empty_bottom_up(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let pads = bank(16);
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Pads").automation_key(GRID).order(PadOrder::BottomUp).show_items(ui, &source, &mut |key, _| numbered(*key)).into()
}

/// A kit of eight pads named after their sounds, each with its note in the top end corner; the long name elides.
#[story(PadGrid<'static, usize>, covers = [], drive = Drive::Never)]
fn pad_grid_named_with_corner_text(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let pads = bank(KIT.len());
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Kit")
        .automation_key(GRID)
        .order(PadOrder::BottomUp)
        .show_items(ui, &source, &mut |key, _| numbered(*key).name(KIT[*key]).corner(format!("{}2", NOTES[*key % NOTES.len()])))
        .into()
}

/// Sixteen pads, the third and the sixth held by the host (a MIDI keyboard playing them): the pressed face.
#[story(PadGrid<'static, usize>, covers = [], drive = Drive::Never)]
fn pad_grid_held(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    const HELD: [usize; 2] = [2, 5];
    let pads = bank(16);
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Pads")
        .automation_key(GRID)
        .order(PadOrder::BottomUp)
        .show_items(ui, &source, &mut |key, _| numbered(*key).lit(HELD.contains(key)))
        .into()
}

/// A kit of eight pads, the last four empty and the second muted: those read dim, and the held fifth, though empty,
/// keeps the pressed face's ink.
#[story(PadGrid<'static, usize>, covers = [], drive = Drive::Never)]
fn pad_grid_dim(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    const LOADED: usize = 4;
    const MUTED: usize = 1;
    const HELD: usize = 4;
    let pads = bank(KIT.len());
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Kit")
        .automation_key(GRID)
        .order(PadOrder::BottomUp)
        .show_items(ui, &source, &mut |key, _| {
            let pad = if *key < LOADED { numbered(*key).name(KIT[*key]) } else { numbered(*key) };
            pad.dim(*key >= LOADED || *key == MUTED).lit(*key == HELD)
        })
        .into()
}

/// Sixteen pads with the sixth selected, showing the selection fill and optional accent edge.
#[story(PadGrid<'static, usize>, covers = [], drive = Drive::Never)]
fn pad_grid_selected(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let pads = bank(16);
    let source = keyed(&pads, |pad: &usize| *pad);
    let selection = data.value("selection", Selection::single(5usize));
    PadGrid::new("Pads")
        .automation_key(GRID)
        .order(PadOrder::BottomUp)
        .selection(Bind::bound(selection))
        .show_items(ui, &source, &mut |key, _| numbered(*key).selection_edge())
        .into()
}

/// A grid with no pads.
#[story(PadGrid<'static, usize>, covers = [Empty], drive = Drive::Never)]
fn pad_grid_empty(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let pads = bank(0);
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Pads").empty("No pads").automation_key(GRID).show_items(ui, &source, &mut |key, _| numbered(*key)).into()
}

/// A grid of one pad, named.
#[story(PadGrid<'static, usize>, covers = [One], drive = Drive::Never)]
fn pad_grid_one(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let pads = bank(1);
    let source = keyed(&pads, |pad: &usize| *pad);
    PadGrid::new("Pads").automation_key(GRID).show_items(ui, &source, &mut |key, _| numbered(*key).name(KIT[0])).into()
}

/// A note pad on a playing surface, showing its note in the centre while held.
#[story(Pad, covers = [], drive = Drive::Never, title = "Centred note")]
fn pad_centred_note(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    Pad::new("C#5").layout(PadLayout::Centered).lit(true).show(ui).into()
}

/// One pad alone, with its number, name and corner text.
#[story(Pad, covers = [Default], drive = Drive::Never)]
fn pad_alone(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    Pad::new("1").name(KIT[0]).corner("C2").show(ui).into()
}

//! Stories of `BlendPair`.

use super::{BlendArrangement, BlendPair};
use crate::ui::mock::FakeLayers;
use crate::ui::rows::LayerPropertyEdit;
use crate::ui::tree::LayerTree as _;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// The opacity of the story's layer.
const OPACITY: f64 = 80.0;

/// What the pair belongs to.
const OWNER: &str = "Layer 1";

/// Shows the pair over the story's mode and opacity and applies what it reports, as an app applies it to its layer.
fn show(ui: &mut Ui, data: &mut StoryData, arrangement: BlendArrangement, off: bool) -> StoryOutput {
    show_listed(ui, data, arrangement, off, false)
}

/// [`show`], its open mode list as tall as its modes when `every` ([`BlendPair::lists_every_option`]).
fn show_listed(ui: &mut Ui, data: &mut StoryData, arrangement: BlendArrangement, off: bool, every: bool) -> StoryOutput {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let (mode, opacity) = data.value("pair", (String::from("multiply"), OPACITY));
    let mut pair = BlendPair::new(modes, mode.as_str(), *opacity).arrangement(arrangement).name(OWNER);
    if off {
        pair = pair.off();
    }
    if every {
        pair = pair.lists_every_option();
    }
    let out = pair.show(ui);
    for event in &out.events {
        match event {
            LayerPropertyEdit::Blend(edit) => {
                if let Some(picked) = edit.value() {
                    mode.clone_from(picked);
                }
            }
            LayerPropertyEdit::Opacity(edit) => {
                if let Some(value) = edit.value() {
                    *opacity = *value;
                }
            }
            _ => {}
        }
    }
    out.into()
}

#[story(BlendPair, covers = [Default], drive = Drive::Never, group = "Arrangements", title = "Stacked")]
fn blend_pair_stacked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, BlendArrangement::Stacked, false)
}

#[story(BlendPair, covers = [], drive = Drive::Never, group = "Arrangements", title = "Inline")]
fn blend_pair_inline(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, BlendArrangement::Inline, false)
}

#[story(BlendPair, covers = [], drive = Drive::Never, disabled_text = "Off", group = "Arrangements", title = "Off")]
fn blend_pair_off(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, BlendArrangement::Stacked, true)
}

/// A pair whose mode list opens tall enough for every mode (TextureCraft's), so a long list reads as a whole.
#[story(BlendPair, covers = [], drive = Drive::Never, group = "Arrangements", title = "Every mode listed")]
fn blend_pair_every_mode(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show_listed(ui, data, BlendArrangement::Stacked, false, true)
}

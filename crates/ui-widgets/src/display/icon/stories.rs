//! Stories of `Icon`.

use super::Icon;
use crate::contract::{Props as _, Show as _, ShowContainer as _};
use crate::layout_components::Grid;
use crate::primitives::IconSpec;
use crate::style::Ink;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::{ColumnWidth, IconId};
use craft_theme::ControlSize;
use craft_theme::variant::Tone;
use egui::Ui;

#[story(Icon<'static>, covers = [Default], drive = Drive::Never)]
fn icon(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Icon::new(IconSpec::svg(IconId::new("settings"))).label("Settings").show(ui).into()
}

/// An icon in the panel's ink beside one in the muted ink, which marks its neighbour without drawing the eye.
#[story(Icon<'static>, covers = [], drive = Drive::Never)]
fn icon_muted(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; 2];
    Grid::new(COLUMNS)
        .show(ui, |ui, _| {
            Icon::new(IconSpec::svg(IconId::new("eyedropper"))).id_salt("panel").show(ui);
            Icon::new(IconSpec::svg(IconId::new("eyedropper")).ink(Ink::Muted)).id_salt("muted").show(ui);
        })
        .into()
}

/// Six icons at each control size (an icon's side is its control size's icon side), then one in each tone.
#[story(Icon<'static>, covers = [], drive = Drive::Never)]
fn icon_sizes(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const ICONS: [&str; 6] = ["settings", "undo", "redo", "copy", "trash", "eye"];
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; 6];
    let sizes = [("Sm", ControlSize::Sm), ("Md", ControlSize::Md)];
    let tones = [Tone::Neutral, Tone::Accent, Tone::Info, Tone::Good, Tone::Warn, Tone::Bad];
    Grid::new(COLUMNS)
        .show(ui, |ui, _| {
            for (name, size) in sizes {
                for icon in ICONS {
                    Icon::new(IconSpec::svg(IconId::new(icon))).size(size).id_salt((name, icon)).show(ui);
                }
            }
            for (tone, icon) in tones.into_iter().zip(ICONS) {
                Icon::new(IconSpec::svg(IconId::new(icon))).tone(tone).id_salt(("tone", icon)).show(ui);
            }
        })
        .into()
}

/// An icon with a status mark in each status tone: a dot in the tone's ink at the icon's bottom-trailing corner. The
/// label says the status too, so colour is not its only signal.
#[story(Icon<'static>, covers = [], drive = Drive::Never, title = "Status marks")]
fn icon_status_marks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content; 4];
    let marks = [(Tone::Good, "Running"), (Tone::Warn, "Paused"), (Tone::Bad, "Failed"), (Tone::Info, "Updating")];
    Grid::new(COLUMNS)
        .show(ui, |ui, _| {
            for (tone, status) in marks {
                Icon::new(IconSpec::svg(IconId::new("settings")).status_badge(tone)).label(status).id_salt(status).show(ui);
            }
        })
        .into()
}

//! Stories of `PlaceholderBlock`.

use super::{PlaceholderBlock, PlaceholderSize};
use crate::contract::{Gap, Props as _, Show as _, ShowContainer as _};
use crate::layout_components::Stack;
use crate::list::ThumbSize;
use crate::style::TypeRole;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(PlaceholderBlock, covers = [Default], drive = Drive::Never)]
fn placeholder_block(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    PlaceholderBlock::new(PlaceholderSize::Line(TypeRole::Body)).label("Loading").show(ui).into()
}

/// A block for each thing it can stand for: a line of text, a control and a picture.
#[story(PlaceholderBlock, covers = [], drive = Drive::Never)]
fn placeholder_block_sizes(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let sizes = [PlaceholderSize::Line(TypeRole::Title), PlaceholderSize::Control, PlaceholderSize::Thumb(ThumbSize::Large)];
    let shown = Stack::new().fill_width().show(ui, |ui, _| {
        for (at, size) in sizes.into_iter().enumerate() {
            PlaceholderBlock::new(size).id_salt(at).show(ui);
        }
    });
    shown.into()
}

/// A list that is loading: cards of a sample, a name and a detail, each card fainter than the one above.
#[story(PlaceholderBlock, covers = [], drive = Drive::Never)]
fn placeholder_block_cards(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    /// The widths of each card's three blocks, as shares of the list.
    const CARDS: [[f32; 3]; 4] = [[0.8, 0.4, 0.55], [0.65, 0.3, 0.45], [0.85, 0.45, 0.4], [0.55, 0.35, 0.5]];
    let shown = Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
        for (at, widths) in CARDS.into_iter().enumerate() {
            Stack::new().fill_width().gap(Gap::Tight).id_salt(at).show(ui, |ui, _| {
                let lines = [PlaceholderSize::Control, PlaceholderSize::Line(TypeRole::Body), PlaceholderSize::Line(TypeRole::Caption)];
                for (line, (size, width)) in lines.into_iter().zip(widths).enumerate() {
                    PlaceholderBlock::new(size).width(width).nth(at, CARDS.len()).id_salt(line).show(ui);
                }
            });
        }
    });
    shown.into()
}

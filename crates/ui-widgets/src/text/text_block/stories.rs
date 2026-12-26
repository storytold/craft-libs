//! Stories of `TextBlock`.

use super::TextBlock;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const LOG: &str = "\
10:02:11 starting the machine
10:02:12 disk: 40 GB, attached to the first port
10:02:12 display: 1280 x 800
10:02:13 network: a shared connection, port 2222 on this computer goes to port 22 in the machine
10:02:19 the machine answers
10:04:40 warning: the shared folder is read-only
10:05:02 the machine is off";

#[story(TextBlock<'static>, covers = [Default], drive = Drive::Never)]
fn text_block(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    TextBlock::new("Log", LOG).show(ui).into()
}

/// Four lines at most: the rest scrolls.
#[story(TextBlock<'static>, covers = [LongText], drive = Drive::Never)]
fn text_block_lines(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    TextBlock::new("Log", LOG).lines(4).show(ui).into()
}

/// Long lines stay whole, and the box scrolls sideways to their end.
#[story(TextBlock<'static>, covers = [], drive = Drive::Never)]
fn text_block_unwrapped(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    TextBlock::new("Log", LOG).wrap(false).lines(4).show(ui).into()
}

/// A live log: the box shows the newest lines.
#[story(TextBlock<'static>, covers = [], drive = Drive::Never)]
fn text_block_follows_end(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    TextBlock::new("Log", LOG).lines(4).follows_end().show(ui).into()
}

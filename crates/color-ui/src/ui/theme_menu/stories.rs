//! Stories of the scheme colour menu.

use super::ThemeColorMenu;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(ThemeColorMenu<'static>, covers = [Default], drive = Drive::Never)]
fn theme_color_menu(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("wg.F8")
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Never)]
fn theme_color_menu_none(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("wg.F8")
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Never)]
fn theme_color_menu_hex(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("wg.F8")
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Never)]
fn theme_color_menu_tints(_: &mut Ui, _: &mut StoryData) -> StoryOutput {
    todo!("wg.F8")
}

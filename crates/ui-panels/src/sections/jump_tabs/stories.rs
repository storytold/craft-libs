//! Stories of `JumpTabs`: each hosts the strip in a panel's strip, over a panel body of the sections it names.

use super::{JumpSection, JumpTabs};
use crate::contract::{PastEnd, Props as _, ShowContainer as _};
use crate::primitives::IconSpec;
use crate::sections::sample::body;
use crate::sections::{Panel, Section};
use crate::tabs::TabShows;
use crate::testing::{Drive, StoryData, StoryOutput, room_height, stage_fitting, story};
use craft_behavior::IconId;
use egui::Ui;
use std::cell::Cell;

/// The sections of the stories: the key, the tab's title and its icon.
fn sections() -> Vec<JumpSection<u8>> {
    [(0, "Layout", "settings"), (1, "Fill", "open"), (2, "Stroke", "undo"), (3, "Effects", "more")]
        .into_iter()
        .map(|(key, title, icon)| JumpSection { key, title: title.into(), icon: IconSpec::svg(IconId::new(icon)) })
        .collect()
}

/// A panel whose strip holds the jump tabs over its sections; `sections_shown` cuts the body to its first sections.
/// `jump` asks the section of that key to start at the view's start, as a tab click does. The panel fills the room of
/// its card, as a docked panel fills its dock, so a body taller than that room scrolls under the strip.
fn jump_panel(ui: &mut Ui, sections_shown: usize, jump: Option<u8>) -> StoryOutput {
    jump_panel_showing(ui, sections_shown, jump, TabShows::Title)
}

/// [`jump_panel`] with its tabs showing `shows`.
fn jump_panel_showing(ui: &mut Ui, sections_shown: usize, jump: Option<u8>, shows: TabShows) -> StoryOutput {
    let sections = sections();
    let jumped = Cell::new(jump);
    let height = room_height(ui);
    let room = stage_fitting(ui, |_| height);
    let shown = Panel::new("Properties")
        .past_end(PastEnd::WhenScrolling)
        .strip(|ui, cx| {
            let out = JumpTabs::new(&sections).shows(shows).label("Sections").show(ui, cx);
            if out.jumped.is_some() {
                jumped.set(out.jumped);
            }
        })
        .show_at(ui, room, |ui, _| {
            let jump = jumped.get();
            for section in sections.iter().take(sections_shown) {
                JumpTabs::section(ui, &section.key, jump.as_ref(), None, |ui| {
                    Section::new(section.title.clone()).id_salt(section.key).show(ui, |ui, _| body(ui));
                });
            }
        });
    shown.output.into()
}

#[story(JumpTabs<'static, u8>, covers = [Default], drive = Drive::Never)]
fn jump_tabs(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    jump_panel(ui, 4, None)
}

/// Icon-only tabs ([`TabShows::Icon`]): each section's icon alone, named and tooltipped by its title.
#[story(JumpTabs<'static, u8>, covers = [], drive = Drive::Never)]
fn jump_tabs_icons(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    jump_panel_showing(ui, 4, None, TabShows::Icon)
}

/// The view brought to the third section, as a click on its tab leaves it.
#[story(JumpTabs<'static, u8>, covers = [], drive = Drive::Never)]
fn jump_tabs_jumped(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The jump is a request of one pass: the story sends it on its first run only.
    let first = std::mem::replace(data.note("asked", true), false);
    jump_panel(ui, 4, first.then_some(2))
}

/// A body shorter than its view: the view cannot move, so the first section stays lit.
#[story(JumpTabs<'static, u8>, covers = [], drive = Drive::Never)]
fn jump_tabs_with_short_content(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    jump_panel(ui, 1, None)
}

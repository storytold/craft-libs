//! Stories of the File view.

use super::{BackLook, BackstageEntry, BackstageEvent, BackstageView};
use craft_behavior::IconId;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, stage, story};
use egui::Ui;

#[story(BackstageView<'static, u32>, covers = [Default], drive = Drive::Never)]
fn backstage(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, true, false, BackLook::Labelled)
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_no_document(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, false, false, BackLook::Labelled)
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Custom(focus_home))]
fn backstage_focused_entry(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, true, false, BackLook::Labelled)
}

#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_long_labels(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, true, true, BackLook::Labelled)
}

/// `BackLook::Glyph`: the Back control is the back glyph alone.
#[story(BackstageView<'static, u32>, covers = [], drive = Drive::Never)]
fn backstage_back_glyph(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, true, false, BackLook::Glyph)
}

const HOME: u32 = 0;
const NEW: u32 = 1;
const OPEN: u32 = 2;
const INFO: u32 = 3;
const SAVE: u32 = 4;
const EXPORT: u32 = 5;
const ABOUT: u32 = 6;
const OPTIONS: u32 = 7;

fn focus_home(fixture: &mut Fixture) {
    if let Some(home) = fixture.by_label("Home") {
        fixture.access(AccessActionKind::Focus, &home);
    }
}

fn show(ui: &mut Ui, data: &mut StoryData, document: bool, long: bool, back_look: BackLook) -> StoryOutput {
    let room = stage(ui);
    let shown = data.value("shown", HOME);
    let top = [
        BackstageEntry::page(HOME, "Home", IconId::new("home")),
        BackstageEntry::page(NEW, if long { "Create a presentation from a template" } else { "New" }, IconId::new("new_file")),
        BackstageEntry::page(OPEN, "Open", IconId::new("open")),
    ];
    let file = [
        BackstageEntry::page(INFO, "Info", IconId::new("info")),
        BackstageEntry::action(SAVE, "Save", IconId::new("save")),
        BackstageEntry::action(EXPORT, "Export", IconId::new("arrow_down")).enabled(false),
    ];
    let bottom = [
        BackstageEntry::page(ABOUT, "About", IconId::new("info")),
        BackstageEntry::action(OPTIONS, if long { "Application and document preferences" } else { "Options" }, IconId::new("settings")),
    ];
    Stack::new()
        .fill()
        .show_at(ui, room, |ui, cx| {
            let mut view = BackstageView::new(*shown).back(document).back_look(back_look).group(&top).bottom(&bottom);
            if document {
                view = view.group(&file);
            }
            let out = view.heading("Presentation").show(ui, cx, |ui, _| {
                Text::new("Create, open and manage presentations.").show(ui);
            });
            if let Some(BackstageEvent::Show(key)) = out.event {
                *shown = key;
            }
        })
        .into()
}

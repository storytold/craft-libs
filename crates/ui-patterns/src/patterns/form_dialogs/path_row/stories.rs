//! Stories of `PathRow`.

use super::{BrowseLook, PathAction, PathEntry, PathRow, PathRowLook};
use crate::contract::{Bind, ShowContainer as _};
use crate::form::Field;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_host::PickRequest;
use egui::Ui;

/// The row in its labelled field, over `path`.
fn row(ui: &mut Ui, path: &mut String) -> StoryOutput {
    let mut shown = StoryOutput::default();
    Field::new("Image").show(ui, |ui, _| {
        shown = PathRow::new("Image", Bind::bound(&mut *path)).placeholder("No file chosen").show(ui).into();
    });
    shown
}

#[story(PathRow<'static>, covers = [Default], drive = Drive::Never)]
fn path_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data.value("path", "/photos/trip/sunrise.png".to_owned()))
}

/// A row whose Browse is off, with the reason as the button's tooltip.
#[story(PathRow<'static>, covers = [], drive = Drive::Never)]
fn path_row_browse_disabled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (path, path_at) = data.value_at("path", "/photos/trip/sunrise.png".to_owned());
    let mut shown = StoryOutput::default();
    Field::new("Image").show(ui, |ui, _| {
        shown = PathRow::new("Image", path_at.bind(&mut *path)).browse_reason("Browsing needs the file service.").show(ui).into();
    });
    shown
}

/// Browse as a folder icon, its words the button's name and tooltip.
#[story(PathRow<'static>, covers = [], drive = Drive::Never)]
fn path_row_icon(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let path = data.value("path", "/photos/trip/sunrise.png".to_owned());
    let mut shown = StoryOutput::default();
    Field::new("Image").show(ui, |ui, _| {
        shown = PathRow::new("Image", Bind::bound(&mut *path)).browse_look(BrowseLook::Icon).show(ui).into();
    });
    shown
}

/// Two folder locations as read-only readouts: one with Open only, one with Open, Default and a Browse that picks a
/// folder through the host's file service, under its own words.
#[story(PathRow<'static>, covers = [], drive = Drive::Never)]
fn path_row_location(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let data_path = data.value("data", "/home/user/Music/Sessions/Recordings/Takes".to_owned());
    Field::new("Data folder").show(ui, |ui, _| {
        let _ = PathRow::new("Data folder", Bind::bound(&mut *data_path))
            .look(PathRowLook::Location)
            .actions([PathAction::Open])
            .automation_key("files.data")
            .show(ui);
    });
    let backup_path = data.value("backup", "/home/user/Backups".to_owned());
    let mut shown = StoryOutput::default();
    Field::new("Backup folder").show(ui, |ui, _| {
        shown = PathRow::new("Backup folder", Bind::bound(&mut *backup_path))
            .look(PathRowLook::Location)
            .actions([PathAction::Open, PathAction::Reset])
            .button("Choose…")
            .pick(PickRequest::folder("backup"))
            .automation_key("files.backup")
            .show(ui)
            .into();
    });
    shown
}

/// A picked-only path: the field is read-only, and a click on it browses as Browse does.
#[story(PathRow<'static>, covers = [], drive = Drive::Never)]
fn path_row_picked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let path = data.value("picked path", "/exports/brick/textures".to_owned());
    let mut shown = StoryOutput::default();
    Field::new("Output directory").show(ui, |ui, _| {
        shown = PathRow::new("Output directory", Bind::bound(&mut *path)).entry(PathEntry::Picked).show(ui).into();
    });
    shown
}

#[story(PathRow<'static>, covers = [], drive = Drive::Never)]
fn path_row_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    row(ui, data.value("empty", String::new()))
}

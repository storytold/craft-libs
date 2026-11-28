//! Stories of `ViewportWindow`. Each window shows while the story's `open` value is on; closing it turns the value off.

use super::{ViewportWindow, ViewportWindowKind};
use crate::contract::Show as _;
use crate::display::Text;
use crate::runtime::overlay::Backdrop;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(ViewportWindow, covers = [], drive = Drive::Never)]
fn viewport_window(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", true);
    if !*open {
        return StoryOutput::default();
    }
    let shown = ViewportWindow::new("Tool Window").show(ui, |ui, _| {
        let _ = Text::new("Other windows keep taking input.").show(ui);
    });
    *open = shown.close_requested.is_none();
    shown.into()
}

#[story(ViewportWindow, covers = [], drive = Drive::Never)]
fn viewport_window_over_full_screen(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", true);
    if !*open {
        return StoryOutput::default();
    }
    let shown = ViewportWindow::new("Presenter View").opens_over_full_screen().show(ui, |ui, _| {
        let _ = Text::new("Stays a window of its own while the gallery is full screen.").show(ui);
    });
    *open = shown.close_requested.is_none();
    shown.into()
}

/// An ordinary window of the app: the OS frame carries the title, and the body fills the window.
#[story(ViewportWindow, covers = [], drive = Drive::Never)]
fn viewport_window_app(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", true);
    if !*open {
        return StoryOutput::default();
    }
    let shown = ViewportWindow::new("Second Window").kind(ViewportWindowKind::App).show(ui, |ui, _| {
        let _ = Text::new("A window of the app beside its main window, with a taskbar entry.").show(ui);
    });
    *open = shown.close_requested.is_none();
    shown.into()
}

#[story(ViewportWindow, covers = [], drive = Drive::Never)]
fn viewport_window_app_modal(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", true);
    if !*open {
        return StoryOutput::default();
    }
    let shown = ViewportWindow::new("Export Log").app_modal(Backdrop::Scrim).show(ui, |ui, _| {
        let _ = Text::new("The export finished.").show(ui);
    });
    *open = shown.close_requested.is_none();
    shown.into()
}

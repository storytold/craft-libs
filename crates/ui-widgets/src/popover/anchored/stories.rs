//! Stories of `Popover`.

use super::Popover;
use crate::bars::{Bar, BarItem, BarItems, BarKind};
use crate::buttons::{Button, IconButton};
use crate::contract::{BodyCx, Props as _, Show as _, ShowContainer as _};
use crate::display::Text;
use crate::layout_components::{Row, Stack};
use crate::runtime::commands::EditCommands;
use crate::runtime::focus::Initial;
use crate::runtime::words::common::CommonWords;
use crate::style::SurfaceKind;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::IconId;
use egui::Ui;

/// What the story popovers hold: two buttons; whether one was clicked.
fn body(ui: &mut Ui) -> bool {
    Stack::new()
        .show(ui, |ui, _| {
            let snap = Button::new("Snap to grid").show(ui);
            let rulers = Button::new("Show rulers").show(ui);
            crate::contract::clicked(&snap) || crate::contract::clicked(&rulers)
        })
        .inner
        .unwrap_or(false)
}

/// What the bar story popover holds: a floating bar, the popover's one surface; whether an item was clicked.
fn floating_bar(ui: &mut Ui) -> bool {
    Bar::new("Tools", BarKind::Tool)
        .surface(SurfaceKind::Floating)
        .show(ui, |ui, _| {
            let items =
                BarItems::new(vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Redo), BarItem::new(EditCommands::Cut).section(1)])
                    .show(ui);
            crate::contract::clicked(&items.response)
        })
        .inner
        .unwrap_or(false)
}

/// Shows `story` in a row as wide as the room: the opener sits at the start edge and the popup hangs from it, so the
/// popup's place mirrors with the direction.
fn in_row(ui: &mut Ui, mut story: impl FnMut(&mut Ui) -> StoryOutput) -> StoryOutput {
    let shown = Stack::new().fill().show(ui, |ui, _| story(ui));
    match shown.inner {
        Some(output) => output,
        None => shown.output.into(),
    }
}

fn popover_with(ui: &mut Ui, data: &mut StoryData, build: impl Fn(Popover<'_>) -> Popover<'_>, body: fn(&mut Ui) -> bool) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Grid").show(ui);
        let mut clicked = false;
        let shown = build(Popover::new("Grid options", data.bind("open", true)).opened_by(&opener)).show(ui, |ui, _| {
            clicked = body(ui);
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= clicked;
        output
    })
}

#[story(Popover<'static>, covers = [Default], drive = Drive::Never)]
fn popover(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let resizable = *data.value("resizable", false);
    let enter = *data.value("enter", false);
    popover_with(ui, data, |popover| popover.resizable(resizable).close_on_enter(enter), body)
}

/// A popover as wide as the panel its opener is in, less the panel's padding.
#[story(Popover<'static>, covers = [], drive = Drive::Never)]
fn popover_fill_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let panel = Stack::new().fill().surface(SurfaceKind::Panel);
    let shown = panel.show(ui, |ui, _| popover_with(ui, data, |popover| popover.fill_panel(), body));
    match shown.inner {
        Some(output) => output,
        None => shown.output.into(),
    }
}

#[story(Popover<'static>, covers = [], drive = Drive::Never)]
fn popover_resizable_closing_on_enter(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    popover_with(ui, data, |popover| popover.resizable(true).close_on_enter(true).initial_focus(Initial::First), body)
}

/// The titled popover's header: its title and a Close action, which closes it as requested.
fn title_row(ui: &mut Ui, cx: &mut BodyCx<'_>) {
    let name = cx.env.words::<CommonWords>().close.clone();
    let close = Row::new()
        .show(ui, |ui, _| {
            Text::new("Grid options").show(ui);
            crate::contract::clicked(&IconButton::new(IconId::new("close")).label(name.clone()).show(ui))
        })
        .inner
        .unwrap_or(false);
    if close {
        cx.request_close();
    }
}

/// A header with the title and a Close action over the body; dragging the header moves the popover.
#[story(Popover<'static>, covers = [], drive = Drive::Never)]
fn popover_titled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    popover_with(ui, data, |popover| popover.header(title_row), body)
}

/// What the strip story's popover holds: one row of controls; whether one was clicked.
fn strip(ui: &mut Ui) -> bool {
    Row::new()
        .show(ui, |ui, _| {
            let snap = Button::new("Snap to grid").show(ui);
            let rulers = Button::new("Show rulers").show(ui);
            crate::contract::clicked(&snap) || crate::contract::clicked(&rulers)
        })
        .inner
        .unwrap_or(false)
}

/// A one-row popover with a move grip at the start of its line in place of a header; dragging the grip moves it.
#[story(Popover<'static>, covers = [], drive = Drive::Never)]
fn popover_with_a_move_grip(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    popover_with(ui, data, |popover| popover.move_grip("Move"), strip)
}

#[story(Popover<'static>, covers = [], drive = Drive::Never)]
fn popover_bar_on_the_canvas(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    popover_with(ui, data, |popover| popover.content_surface(), floating_bar)
}

//! Stories of the bars.

use super::{
    Bar, BarBackgroundPress, BarGroup, BarHome, BarItem, BarItems, BarKind, BarTool, ItemDisplay, StatusItem, StatusMessage, StatusProgress,
    StatusReadout, StatusValues,
};
use crate::buttons::{Button, Link};
use crate::choice::{Checkbox, Segmented};
use crate::contract::{Bind, Entry, Props as _, clicked};
use crate::contract::{Show as _, ShowContainer as _};
use crate::display::{Divider, Picture, PictureSize, Shade, Text};
use crate::form::Field;
use crate::layout_components::{Row, Stack};
use crate::list::{ThumbAspect, ThumbSize};
use crate::menu::{Menu, MenuItem};
use crate::pickers::Select;
use crate::runtime::commands::EditCommands;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use crate::text::NumberField;
use craft_behavior::IconId;
use craft_behavior::kurbo::Size;
use craft_theme::ControlSize;
use craft_theme::variant::Tone;
use egui::{Key, Modifiers, Ui};
use std::cell::Cell;

/// A width that holds the first items of `items` and not the rest.
const NARROW: f32 = 80.0;
/// The widths of the old status bar stories.
const STATUS_WIDTH: f32 = 640.0;
const STATUS_NARROW: f32 = 480.0;
/// A width that holds two or three of the tool buttons of a row and not all of them.
const TOOLS_NARROW: f32 = 220.0;
/// The document the status readout zooms, in document units.
const DOCUMENT: Size = Size::new(2000.0, 1500.0);

fn items() -> Vec<BarItem> {
    vec![
        BarItem::new(EditCommands::Undo),
        BarItem::new(EditCommands::Redo),
        BarItem::new(EditCommands::Cut).section(1),
        BarItem::new(EditCommands::Copy).section(1),
        BarItem::new(EditCommands::Paste).section(1),
    ]
}

#[story(Bar<'static>, covers = [Default], drive = Drive::Never)]
fn bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Bar::new("Tools", BarKind::Tool)
        .show(ui, |ui, _| {
            BarItems::new(items()).show(ui);
        })
        .into()
}

/// A tool bar whose members are at the small control size: the icon buttons sit closer together than the standard bar's.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_small_controls(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Bar::new("Tools", BarKind::Tool)
        .control_size(ControlSize::Sm)
        .show(ui, |ui, _| {
            BarItems::new(items()).show(ui);
        })
        .into()
}

/// Shows the button `name` in a bar and notes a click on it in `pressed`.
fn member(ui: &mut Ui, name: &'static str, pressed: &Cell<bool>) {
    pressed.set(pressed.get() | clicked(&Button::new(name).show(ui)));
}

/// What a story of a bar with buttons of its own reports: a press in a bar keeps the focus where it is and the bar
/// reports no click, so a click on a button is the story's.
fn reported(shown: impl Into<StoryOutput>, pressed: &Cell<bool>) -> StoryOutput {
    let mut output = shown.into();
    output.clicked |= pressed.get();
    output
}

/// The pill scrim and its ghost members remain legible over both light and dark picture content.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn over_picture(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let stage = Picture::painter("Checker stage", ThumbAspect::new(16, 9), |cx, rect| cx.checker(rect))
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .show(ui)
        .rect;
    // The bar stands at the top of the stage, over the picture.
    let shown = Stack::new().show_at(ui, stage, |ui, _| {
        Bar::new("Picture tools", BarKind::Tool)
            .over_picture()
            .show(ui, |ui, _| {
                BarItems::new(items()).show(ui);
            })
            .output
    });
    match shown.inner {
        Some(bar) => bar.into(),
        None => shown.output.into(),
    }
}

/// Empty bar space owns the press while the member still activates; the stage remains a separate target.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_background_press(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut stage_clicks = *data.value("stage clicks", 0usize);
    let mut member_clicks = *data.value("member clicks", 0usize);
    let before = (stage_clicks, member_clicks);
    let stage = Picture::painter("Press stage", ThumbAspect::new(16, 9), |cx, rect| cx.checker(rect))
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .show(ui)
        .rect;
    if clicked(&Button::new("Stage").show_at(ui, stage)) {
        stage_clicks += 1;
    }
    // The bar stands at the top of the stage, over the stage's button.
    let shown = Stack::new().show_at(ui, stage, |ui, _| {
        Bar::new("Absorbing bar", BarKind::Tool)
            .over_picture()
            .background_press(BarBackgroundPress::Absorb)
            .show(ui, |ui, _| {
                if clicked(&Button::new("Member").show(ui)) {
                    member_clicks += 1;
                }
            })
            .output
    });
    *data.value("stage clicks", 0usize) = stage_clicks;
    *data.value("member clicks", 0usize) = member_clicks;
    let mut output = match shown.inner {
        Some(bar) => StoryOutput::from(bar),
        None => StoryOutput::from(shown.output),
    };
    // The bar reports no click of its own: a click on either button is the story's.
    output.clicked |= (stage_clicks, member_clicks) != before;
    output.readout(format!("Stage activations: {stage_clicks}; member activations: {member_clicks}"))
}

/// A bar made to wrap: its members continue on a new line in a narrow stage instead of scrolling.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_wrapping(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let pressed = Cell::new(false);
    let shown = crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(TOOLS_NARROW);
        Bar::new("Tools", BarKind::Tool)
            .wrap()
            .show(ui, |ui, _| {
                for name in ["Undo", "Redo", "Cut", "Copy", "Paste", "Delete"] {
                    member(ui, name, &pressed);
                }
            })
            .output
    });
    reported(shown, &pressed)
}

/// A bar of three groups whose middle drops to its own centred line: a wide stage keeps the readouts and the view
/// choices on one line, a narrow one moves the choices under the readouts.
fn middle_drops(ui: &mut Ui, width: f32) -> StoryOutput {
    let entries = [Entry::new(0u8, "Fit"), Entry::new(1, "200%")];
    let pressed = Cell::new(false);
    let shown = crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(width);
        Bar::new("Monitor controls", BarKind::Options).show_middle_drops(ui, |ui, group| match group {
            BarGroup::Start => {
                Text::new("00:00:01:12").show(ui);
            }
            BarGroup::Middle => {
                Select::new("Zoom", Bind::given(0u8), &entries).show(ui);
                member(ui, "Settings", &pressed);
            }
            _ => {
                Text::new("00:00:30:00").shade(Shade::Muted).show(ui);
            }
        })
    });
    reported(shown, &pressed)
}

/// The three groups on one line in a wide stage.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_middle_drops_wide(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    middle_drops(ui, STATUS_WIDTH)
}

/// The middle group on its own centred line in a narrow stage.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_middle_drops_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    middle_drops(ui, TOOLS_NARROW)
}

/// A bar whose members sit in ranked rows in a narrow stage: the row of the lowest rank leaves first, the unranked row
/// stays.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn ranked_row_in_a_narrow_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let pressed = Cell::new(false);
    let shown = crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(TOOLS_NARROW);
        Bar::new("Tools", BarKind::Tool)
            .show(ui, |ui, _| {
                Row::new().fit_rank(1).show(ui, |ui, _| member(ui, "Low", &pressed));
                Row::new().fit_rank(2).show(ui, |ui, _| member(ui, "Mid", &pressed));
                Row::new().show(ui, |ui, _| member(ui, "Keep", &pressed));
            })
            .output
    });
    reported(shown, &pressed)
}

/// The widths of `bar_nested_fit`, wide to narrow: one that holds every member, one that holds some of the ranked
/// members, and one that holds little more than the unranked row.
const NESTED_WIDTHS: [f32; 3] = [STATUS_WIDTH, TOOLS_NARROW + 60.0, NARROW + 40.0];

/// A bar whose ranked group holds a ranked part, at three widths: the part ranked below everything leaves first, the
/// low-ranked row next, then the group with the rest of its members; the unranked row stays at every width.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_nested_fit(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut output = StoryOutput::default();
    let pressed = Cell::new(false);
    Stack::new().show(ui, |ui, _| {
        for (at, width) in NESTED_WIDTHS.into_iter().enumerate() {
            let shown = crate::testing::memory::scoped_by(ui, at, |ui| {
                ui.set_max_width(width);
                Bar::new(format!("Transport {}", at + 1), BarKind::Tool)
                    .show(ui, |ui, _| {
                        Row::new().fit_rank(3).show(ui, |ui, _| {
                            member(ui, "Volume", &pressed);
                            Row::new().fit_rank(1).show(ui, |ui, _| member(ui, "Pitch", &pressed));
                        });
                        Row::new().fit_rank(2).show(ui, |ui, _| member(ui, "Seek through the song", &pressed));
                        Row::new().show(ui, |ui, _| member(ui, "Play", &pressed));
                    })
                    .output
            });
            if at == 0 {
                output = shown.into();
            }
        }
    });
    reported(output, &pressed)
}

/// The brush tool's bar: Home and the tool, the brush cells, a rule, the sampling group and its hint, then commit
/// and cancel.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_options(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let modes = [Entry::new(0u8, "Normal"), Entry::new(1, "Multiply"), Entry::new(2, "Screen")];
    let mut home = *data.value("home", false);
    let (mut size, mut opacity) = (*data.value("size", Some(30.0)), *data.value("opacity", Some(100.0)));
    let (mut mode, mut sample_all) = (*data.value("mode", 0u8), *data.value("sample all", false));
    let shown = Bar::new("Brush options", BarKind::Options).commit_cancel("Commit transform", "Cancel transform").show(ui, |ui, _| {
        BarHome::new("Home", Bind::bound(&mut home)).show(ui);
        BarTool::new(IconId::new("brush"), "Brush").show(ui);
        Field::new("Size").show(ui, |ui, _| NumberField::new("Size", Bind::bound(&mut size)).range(1.0..=5000.0).show(ui));
        Field::new("Opacity").show(ui, |ui, _| NumberField::new("Opacity", Bind::bound(&mut opacity)).range(1.0..=100.0).show(ui));
        Field::new("Mode").show(ui, |ui, _| Select::new("Mode", Bind::bound(&mut mode), &modes).show(ui));
        Divider::vertical().show(ui);
        Checkbox::new(Bind::bound(&mut sample_all)).label("Sample All Layers").show(ui);
        Text::new("Samples the visible image").shade(Shade::Faint).show(ui);
    });
    *data.value("home", false) = home;
    *data.value("size", Some(30.0)) = size;
    *data.value("opacity", Some(100.0)) = opacity;
    *data.value("mode", 0u8) = mode;
    *data.value("sample all", false) = sample_all;
    shown.into()
}

#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_captioned(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let themes = [Entry::new(0u8, "ArtCraft"), Entry::new(1, "Paper")];
    let modes = [Entry::new(0u8, "Light"), Entry::new(1, "Dark"), Entry::new(2, "System")];
    Bar::new("Appearance", BarKind::Options)
        .trailing(|ui, _| {
            Field::new("Workspace").show(ui, |ui, _| Segmented::new("Workspace", Bind::given(0u8), &modes).show(ui));
        })
        .show(ui, |ui, _| {
            Field::new("Theme").show(ui, |ui, _| Select::new("Theme", Bind::given(0u8), &themes).show(ui));
            Field::new("Mode").show(ui, |ui, _| Segmented::new("Mode", Bind::given(1u8), &modes).show(ui));
        })
        .into()
}

/// PhotoCraft's status bar: the zoom and the chosen readout, the message, and the render path in the trailing group.
fn status_bar(ui: &mut Ui, data: &mut StoryData, message: StatusMessage, width: f32) -> StoryOutput {
    let values = StatusValues { document_sizes: Some((26_100_000, 31_400_000)), ..StatusValues::default() };
    let mut item = *data.value("item", StatusItem::DocumentSizes);
    let (zoom, zoom_at) = data.value_at("zoom", 0.6667);
    let shown = crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(width.min(ui.available_width()));
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                Link::new("CPU Rendering").tone(Tone::Warn).show(ui);
            })
            .show(ui, |ui, _| {
                if let Some(picked) = StatusReadout::new(zoom_at.bind(zoom), DOCUMENT, item, &values).show(ui).item {
                    item = picked;
                }
                message.show(ui);
            })
            .output
    });
    *data.value("item", StatusItem::DocumentSizes) = item;
    shown.into()
}

#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_status(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    status_bar(ui, data, StatusMessage::new("Saved to Documents"), STATUS_WIDTH)
}

/// A tool bar with a group at each end that stays put while the items between them scroll.
#[story(Bar<'static>, covers = [], drive = Drive::Never)]
fn bar_leading_and_trailing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let pressed = Cell::new(false);
    let shown = Bar::new("Tools", BarKind::Tool).leading(|ui, _| member(ui, "Home", &pressed)).trailing(|ui, _| member(ui, "Share", &pressed)).show(
        ui,
        |ui, _| {
            BarItems::new(items()).show(ui);
        },
    );
    reported(shown, &pressed)
}

#[story(StatusMessage, covers = [Default], drive = Drive::Never)]
fn status_message_error(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    status_bar(ui, data, StatusMessage::new("Couldn't save: the disk is full").tone(Tone::Bad), STATUS_WIDTH)
}

/// A message with a command shows as a link with a tooltip.
#[story(StatusMessage, covers = [], drive = Drive::Never)]
fn status_message_link(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let message = StatusMessage::new("Rendering on the CPU").tone(Tone::Warn).command(EditCommands::Undo).tooltip("Open the rendering settings");
    status_bar(ui, data, message, STATUS_WIDTH)
}

/// FilmCraft's message (`StatusMessageLook::Caption`, set at the app's root): the caption type in the muted ink.
#[story(StatusMessage, covers = [], drive = Drive::Never, title = "Caption")]
fn status_message_caption(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(crate::bars::StatusMessageLook::Caption);
        },
        |ui| status_bar(ui, data, StatusMessage::new("Click to select, or drag to marquee select"), STATUS_WIDTH),
    )
}

/// The message gives way in a narrow bar; the trailing group keeps its width.
#[story(StatusMessage, covers = [], drive = Drive::Never)]
fn status_message_narrow(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    status_bar(ui, data, StatusMessage::new("Exported 14 layers to the folder Documents/Exports/2026"), STATUS_NARROW)
}

/// A job's progress alone in the trailing group.
#[story(StatusProgress, covers = [Default], drive = Drive::Never)]
fn status_progress(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(STATUS_WIDTH.min(ui.available_width()));
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                StatusProgress::new("Blur", Some(0.45)).cancel("Cancel").show(ui);
            })
            .show(ui, |_, _| {})
            .output
    })
    .into()
}

/// A job that cannot be cancelled: the button is disabled and its tooltip says why.
#[story(StatusProgress, covers = [], drive = Drive::Never)]
fn status_progress_refused(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(STATUS_WIDTH.min(ui.available_width()));
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                StatusProgress::new("Saving", Some(0.8)).cancel("Cancel").cancel_refused("Saving cannot be cancelled once it has begun").show(ui);
            })
            .show(ui, |_, _| {})
            .output
    })
    .into()
}

/// An export that estimates the time it still needs: the time left follows the percentage.
#[story(StatusProgress, covers = [], drive = Drive::Never)]
fn status_progress_with_time_left(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(STATUS_WIDTH.min(ui.available_width()));
        Bar::new("Status", BarKind::Status)
            .trailing(|ui, _| {
                StatusProgress::new("Exporting", Some(0.46)).remaining(Some(std::time::Duration::from_secs(5395))).cancel("Cancel").show(ui);
            })
            .show(ui, |_, _| {})
            .output
    })
    .into()
}

/// The same export under `StatusProgressLayout::Caption`: the name, percentage and time left read as one caption
/// before the bar, FilmCraft's job status.
#[story(StatusProgress, covers = [], drive = Drive::Never)]
fn status_progress_caption(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(STATUS_WIDTH.min(ui.available_width()));
        crate::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(super::StatusProgressLayout::Caption);
            },
            |ui| {
                Bar::new("Status", BarKind::Status)
                    .trailing(|ui, _| {
                        StatusProgress::new("Exporting…", Some(0.4)).remaining(Some(std::time::Duration::from_secs(95))).cancel("Cancel").show(ui);
                    })
                    .show(ui, |_, _| {})
                    .output
            },
        )
    })
    .into()
}

#[story(BarItems, covers = [Default], drive = Drive::Never)]
fn bar_items(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let labelled = items().into_iter().map(|item| item.display(ItemDisplay::IconText)).take(2);
    BarItems::new(labelled.chain(items().into_iter().skip(2)).collect()).show(ui).into()
}

fn open_overflow(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

#[story(BarItems, covers = [Open], drive = Drive::Custom(open_overflow))]
fn bar_items_overflow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(NARROW);
        BarItems::new(items()).show(ui)
    })
    .into()
}

#[story(BarHome<'static>, covers = [], drive = Drive::Never)]
fn bar_home(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut home = *data.value("home", false);
    let shown = Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
        BarHome::new("Home", Bind::bound(&mut home)).show(ui);
        Text::new("Tool options").show(ui);
    });
    *data.value("home", false) = home;
    shown.into()
}

/// The tool icon with its context menu: Reset Tool and Reset All Tools.
#[story(BarTool, covers = [], drive = Drive::Never)]
fn bar_tool(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Bar::new("Options", BarKind::Options)
        .show(ui, |ui, _| {
            let tool = BarTool::new(IconId::new("brush"), "Brush").show(ui);
            Menu::context("Brush", &tool.response).show(ui, |ui, _| {
                MenuItem::new("Reset Tool").show(ui);
                MenuItem::new("Reset All Tools").show(ui);
            });
            Text::new("Tool options").show(ui);
        })
        .into()
}

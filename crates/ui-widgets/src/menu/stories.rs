//! Stories of the menu rows and the menu.

use super::{Alternate, Menu, MenuDetailPlace, MenuFieldRow, MenuIcon, MenuIconRow, MenuItem, PanelMenu, PanelRow, ValueMark};
use crate::buttons::{Button, IconButton};
use crate::choice::SwatchTable;
use crate::contract::{ActivateOn, Bind, Entry, Props as _, Show as _, ShowContainer as _, Trigger};
use crate::display::Divider;
use crate::fonts::FontRef;
use crate::layout_components::{Row, Stack};
use crate::list::ThumbAspect;
use crate::primitives::{DocRun, DocText, FacePaint};
use crate::runtime::commands::EditCommands;
use crate::style::DataColor;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use crate::text::TextField;
use craft_behavior::{Axis, IconId, Selection};
use craft_keymap::Mods;
use craft_theme::{ControlSize, Srgba};
use egui::{Color32, CornerRadius, Ui, pos2};

/// A sample that paints a colour ramp from `from` to `to` across its cell, as a style or colour preset row previews
/// its look.
fn ramp_sample(key: u64, from: Color32, to: Color32) -> FacePaint {
    FacePaint::new(key, move |cx, rect| {
        cx.ramp(rect, CornerRadius::ZERO, &[(0.0, DataColor::new(from)), (1.0, DataColor::new(to))], Axis::X);
    })
}

const WARM: (Color32, Color32) = (Color32::from_rgb(250, 200, 60), Color32::from_rgb(220, 60, 40));
const COOL: (Color32, Color32) = (Color32::from_rgb(80, 200, 220), Color32::from_rgb(40, 60, 200));

/// Rows with a sample between the label and the shortcut; the disabled row fades its sample.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_ramp_samples(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let wide = ThumbAspect::new(3, 1);
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::new("Sunset").sample(wide, ramp_sample(1, WARM.0, WARM.1)).shortcut("Ctrl+Alt+1").show(ui);
            MenuItem::new("Ocean").sample(wide, ramp_sample(2, COOL.0, COOL.1)).shortcut("Ctrl+Alt+2").show(ui);
            MenuItem::new("Ember").sample(wide, ramp_sample(3, WARM.1, WARM.0)).enabled(false).show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// Rows whose sample stands in for the label; the label stays each row's name.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_sample_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let wide = ThumbAspect::new(3, 1);
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::new("Warm").sample(wide, ramp_sample(1, WARM.0, WARM.1)).sample_only().show(ui);
            MenuItem::new("Cool").sample(wide, ramp_sample(2, COOL.0, COOL.1)).sample_only().show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// A command row that hides its command's chord, under one that shows it.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_hidden_shortcut(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::command(EditCommands::Paste).show(ui);
            MenuItem::command(EditCommands::Copy).hide_shortcut().show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(MenuItem<'static>, covers = [Default], drive = Drive::Activate)]
fn menu_item(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    MenuItem::new("Save a Copy").shortcut("Ctrl+Shift+S").show(ui).into()
}

#[story(MenuItem<'static>, covers = [], disabled_text = "The clipboard is empty")]
fn menu_item_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    MenuItem::new("Paste").tooltip(data.tooltip("Paste the clipboard")).show(ui).into()
}

#[story(MenuItem<'static>, covers = [LongText], drive = Drive::Never)]
fn menu_item_long_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| MenuItem::new("Export the selected layers as separate files in the folder of the document").detail("PNG").show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// Recent-file rows with the detail after the label on one line ([`MenuDetailPlace::After`]), muted, beside a row with
/// the detail under its label.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_detail_after(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::new("Drum machine.loop").detail("~/Music/Sketches").detail_place(MenuDetailPlace::After).show(ui);
            MenuItem::new("Night bus.loop").detail("no longer there").detail_place(MenuDetailPlace::After).show(ui);
            MenuItem::new("Export Audio…").detail("WAV, 48 kHz").show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_marks_and_submenu(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::new("Show Rulers").check(true).show(ui);
            MenuItem::new("Snap to Grid").check(false).show(ui);
            MenuItem::new("Fit in Window").radio_mark(true).show(ui);
            MenuItem::submenu("Open Recent").show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// Label rows of a text-only menu, each with its colour's swatch in the mark column; the checked row shows its check
/// instead, so a row has one mark.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_swatches(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            MenuItem::new("None").no_icon(true).show(ui);
            MenuItem::new("Red").no_icon(true).swatch(Srgba::rgb(0.86, 0.24, 0.2)).show(ui);
            MenuItem::new("Green").no_icon(true).swatch(Srgba::rgb(0.3, 0.7, 0.32)).show(ui);
            MenuItem::new("Blue").no_icon(true).swatch(Srgba::rgb(0.22, 0.42, 0.86)).check(true).show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// A sample of `font` that paints "Handgloves" across its cell, as a font menu shows a family.
fn family_sample(key: u64, font: FontRef, italic: bool) -> FacePaint {
    FacePaint::new(key, move |painter, rect| {
        let mut run = DocRun::new("Handgloves", font.clone(), rect.height() * 0.75, DataColor::new(painter.ink()));
        if italic {
            run = run.italic();
        }
        let runs = [run];
        let layout = painter.layout(&DocText { wrap: Some(rect.width()), ..DocText::new(&runs) }.elide());
        let at = pos2(rect.left(), rect.center().y - layout.size().y / 2.0);
        painter.painter.galley(at, layout.galley, Color32::PLACEHOLDER);
    })
}

/// A "Font family" menu: each row shows its face in the level's sample column, between the label and the shortcut.
#[story(MenuItem<'static>, covers = [], drive = Drive::Never)]
fn menu_item_samples(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Menu::inline("Font family").show(ui, |ui, _| {
        let families = [
            (1, "Sans", FontRef::proportional(), false, "Ctrl+1"),
            (2, "Sans Italic", FontRef::proportional(), true, "Ctrl+2"),
            (3, "Mono", FontRef::monospace(), false, "Ctrl+3"),
        ];
        for (key, label, font, italic, shortcut) in families {
            MenuItem::new(label).shortcut(shortcut).sample(ThumbAspect::new(4, 1), family_sample(key, font, italic)).show(ui);
        }
    });
    StoryOutput::from(shown.output)
}

/// Shows `story` in a row as wide as the room: the opener sits at the start edge and the menu hangs from it, so the
/// menu's place mirrors with the direction.
fn in_row(ui: &mut Ui, mut story: impl FnMut(&mut Ui) -> StoryOutput) -> StoryOutput {
    let shown = Stack::new().fill().show(ui, |ui, _| story(ui));
    match shown.inner {
        Some(output) => output,
        None => shown.output.into(),
    }
}

#[story(Menu<'static>, covers = [Default], drive = Drive::Never)]
fn menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let icons = *data.value("icons", false);
    let icon = move |item: MenuItem<'static>, name: &'static str| if icons { item.icon(IconId::new(name)) } else { item };
    in_row(ui, |ui| {
        let opener = Button::new("File").show(ui);
        let mut ran = false;
        let shown = Menu::new("File").size(size).open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            ran |= icon(MenuItem::new("&New").shortcut("Ctrl+N"), "image").show(ui).ran;
            ran |= icon(MenuItem::new("Open").shortcut("Ctrl+O"), "settings").show(ui).ran;
            MenuItem::submenu("Open Recent").show(ui);
            Divider::horizontal().show(ui);
            ran |= MenuItem::new("Show Rulers").check(true).show(ui).ran;
            ran |= MenuItem::new("Revert").enabled(false).show(ui).ran;
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// A menu taller than the window: strips above and below its rows scroll it.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn menu_taller_than_the_window(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Fonts").show(ui);
        let mut ran = false;
        let shown = Menu::new("Fonts").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for name in FONTS {
                ran |= MenuItem::new(name).show(ui).ran;
            }
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// A menu taller than the window that shows a scroll bar beside its rows instead of the strips.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn menu_with_a_scroll_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Fonts").show(ui);
        let mut ran = false;
        let menu = Menu::new("Fonts").scroll_bar(true).open(data.bind("open", true)).opened_by(&opener, Trigger::Click);
        let shown = menu.show(ui, |ui, _| {
            for name in FONTS {
                ran |= MenuItem::new(name).show(ui).ran;
            }
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// A panel menu whose Undo row runs Redo while Alt is held, and shows it then, as the bar's rows with an alternate do.
#[story(PanelMenu, covers = [], drive = Drive::Never)]
fn panel_menu_alternate(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Panel menu").show(ui);
        let shown = Menu::new("Panel menu").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let undo = PanelRow::Alternated(EditCommands::Undo.into(), Alternate::new(Mods::ALT, EditCommands::Redo));
            PanelMenu::new(vec![undo], vec![PanelRow::Command(EditCommands::Copy.into())]).show(ui);
        });
        StoryOutput::from(shown.output)
    })
}

/// Enough font names to run past any window the gallery shows.
const FONTS: [&str; 48] = [
    "Arial",
    "Avenir",
    "Baskerville",
    "Bodoni",
    "Calibri",
    "Cambria",
    "Candara",
    "Caslon",
    "Century",
    "Charter",
    "Cochin",
    "Consolas",
    "Constantia",
    "Corbel",
    "Courier",
    "Didot",
    "Franklin",
    "Frutiger",
    "Futura",
    "Garamond",
    "Georgia",
    "Gill Sans",
    "Helvetica",
    "Hoefler",
    "Impact",
    "Inter",
    "Jenson",
    "Lato",
    "Lucida",
    "Menlo",
    "Minion",
    "Monaco",
    "Myriad",
    "Noto Sans",
    "Noto Serif",
    "Optima",
    "Palatino",
    "Perpetua",
    "Roboto",
    "Rockwell",
    "Sabon",
    "Segoe",
    "Source Sans",
    "Tahoma",
    "Times",
    "Trebuchet",
    "Univers",
    "Verdana",
];

#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn menu_of_values(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Zoom").show(ui);
        let entries = [Entry::new(0u8, "Fit in Window").checked(true), Entry::new(1, "Fill Screen"), Entry::separator(), Entry::new(2, "100%")];
        let picked = Menu::new("Zoom").values().open(data.bind("open", true)).opened_by(&opener, Trigger::Click).pick(ui, &entries);
        let ran = picked.picked.is_some();
        let mut output = StoryOutput::from(picked);
        output.clicked |= ran;
        output
    })
}

/// The value menu under `ValueMark::Fill`: no radio marks, the current value in the selection fill.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn menu_of_values_filled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(ValueMark::Fill);
        },
        |ui| {
            in_row(ui, |ui| {
                let opener = Button::new("Zoom").show(ui);
                let entries =
                    [Entry::new(0u8, "Fit in Window").checked(true), Entry::new(1, "Fill Screen"), Entry::separator(), Entry::new(2, "100%")];
                let picked = Menu::new("Zoom").values().open(data.bind("open", true)).opened_by(&opener, Trigger::Click).pick(ui, &entries);
                let ran = picked.picked.is_some();
                let mut output = StoryOutput::from(picked);
                output.clicked |= ran;
                output
            })
        },
    )
}

/// A menu opened from a button with a formatting bar above it in its own layer, its list open.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn menu_with_companion(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Format").show(ui);
        let mut bar = |ui: &mut Ui| {
            Row::new().show(ui, |ui, _| {
                for (icon, label) in [("bold", "Bold"), ("italic", "Italic"), ("underline", "Underline")] {
                    IconButton::new(IconId::new(icon)).label(label).id_salt(icon).show(ui);
                }
            });
        };
        let mut ran = false;
        let shown = Menu::new("Format").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).companion(&mut bar).show(ui, |ui, _| {
            ran |= MenuItem::new("Copy").shortcut("Ctrl+C").show(ui).ran;
            ran |= MenuItem::new("Paste").shortcut("Ctrl+V").show(ui).ran;
            Divider::horizontal().show(ui);
            ran |= MenuItem::new("Clear formatting").show(ui).ran;
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// An export menu with a value row: the file name suffix is edited in the menu, which stays open while it is; the menu
/// starts closed and its button opens it.
#[story(Menu<'static>, covers = [], drive = Drive::Never, title = "Menu with a value row")]
fn menu_with_value_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_row(ui, |ui| {
        let opener = Button::new("Export").show(ui);
        let mut suffix = data.value("suffix", "_basecolor".to_owned()).clone();
        let mut ran = false;
        let shown = Menu::new("Export").open(data.bind("open", false)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            ran |= MenuItem::new("Export PNG").show(ui).ran;
            ran |= MenuItem::new("Export EXR").show(ui).ran;
            Divider::horizontal().show(ui);
            Menu::field_row(ui, "Suffix", TextField::new("Suffix", Bind::bound(&mut suffix)));
        });
        *data.value("suffix", String::new()) = suffix;
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// A value row on its own: its label and the field at its end.
#[story(MenuFieldRow<'static>, covers = [Default], drive = Drive::Never)]
fn menu_field_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let field = TextField::new("File suffix", Bind::bound(data.value("suffix", "_basecolor".to_owned())));
    MenuFieldRow::new("Suffix", field, |_| {}).show(ui).into()
}

/// A disabled value row: its field is disabled with it.
#[story(MenuFieldRow<'static>, covers = [], drive = Drive::Never)]
fn menu_field_row_disabled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let field = TextField::new("File suffix", Bind::bound(data.value("suffix", "_basecolor".to_owned())));
    MenuFieldRow::new("Suffix", field, |_| {}).enabled(false).show(ui).into()
}

/// The Edit menu of a context menu: shortcuts, icons, a disabled row, check and radio rows and submenus two deep.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn context_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let icons = *data.value("icons", true);
    let icon = move |item: MenuItem<'static>, name: &'static str| if icons { item.icon(IconId::new(name)) } else { item };
    in_row(ui, |ui| {
        let target = Button::new("Right-click, or focus and press Shift+F10").show(ui);
        let mut ran = false;
        let shown = Menu::context("Edit", &target).show(ui, |ui, _| {
            ran |= icon(MenuItem::new("Undo").shortcut("Ctrl+Z"), "undo").show(ui).ran;
            ran |= icon(MenuItem::new("Redo").shortcut("Ctrl+Shift+Z").enabled(false), "redo").show(ui).ran;
            Divider::horizontal().show(ui);
            ran |= MenuItem::new("Cut").shortcut("Ctrl+X").show(ui).ran;
            ran |= icon(MenuItem::new("Copy").shortcut("Ctrl+C"), "copy").show(ui).ran;
            ran |= MenuItem::new("Paste").shortcut("Ctrl+V").show(ui).ran;
            ran |= icon(MenuItem::new("Delete").shortcut("Delete"), "trash").show(ui).ran;
            Divider::horizontal().show(ui);
            Menu::submenu_row(ui, "View", |ui, _| {
                ran |= MenuItem::new("Rulers").check(true).shortcut("Ctrl+R").show(ui).ran;
                ran |= MenuItem::new("Grid").check(false).show(ui).ran;
                ran |= MenuItem::new("Snap").check(true).enabled(false).show(ui).ran;
                Divider::horizontal().show(ui);
                Menu::submenu_row(ui, "Zoom", |ui, _| {
                    ran |= MenuItem::new("Fit on Screen").shortcut("Ctrl+0").show(ui).ran;
                    ran |= MenuItem::new("50%").show(ui).ran;
                    ran |= MenuItem::new("100%").shortcut("Ctrl+1").show(ui).ran;
                    ran |= MenuItem::new("200%").show(ui).ran;
                });
            });
            Menu::submenu_row(ui, "Mode", |ui, _| {
                ran |= MenuItem::new("RGB Color").radio_mark(true).show(ui).ran;
                ran |= MenuItem::new("CMYK Color").radio_mark(false).show(ui).ran;
                ran |= MenuItem::new("Grayscale").radio_mark(false).show(ui).ran;
            });
            Menu::submenu_row_enabled(ui, "Empty", false, |ui, _| {
                MenuItem::new("Nothing to run").enabled(false).show(ui);
            });
            Divider::horizontal().show(ui);
            ran |= MenuItem::new("Show Guides (stays open)").check(true).keep_open(true).show(ui).ran;
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// A context menu with a "Color" submenu whose body is a swatch table, not menu rows: a swatch picked there closes the
/// whole menu chain (`Menu::close_after_pick`), as running a row does.
#[story(Menu<'static>, covers = [], drive = Drive::Never)]
fn context_menu_with_swatch_submenu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let swatches: Vec<(crate::runtime::env::Label, Srgba)> = [
        ("Red", Srgba::rgb(0.86, 0.24, 0.2)),
        ("Orange", Srgba::rgb(0.94, 0.55, 0.18)),
        ("Green", Srgba::rgb(0.3, 0.7, 0.32)),
        ("Blue", Srgba::rgb(0.22, 0.42, 0.86)),
        ("Violet", Srgba::rgb(0.55, 0.3, 0.8)),
        ("Grey", Srgba::rgb(0.5, 0.5, 0.5)),
    ]
    .into_iter()
    .map(|(name, color)| (name.into(), color))
    .collect();
    in_row(ui, |ui| {
        let target = Button::new("Right-click, or focus and press Shift+F10").show(ui);
        let mut ran = false;
        let shown = Menu::context("Track", &target).show(ui, |ui, _| {
            ran |= MenuItem::new("Rename").show(ui).ran;
            Menu::submenu_row(ui, "Color", |ui, _| {
                let table = SwatchTable::new("Color", &swatches)
                    .per_row(3)
                    .activate(ActivateOn::Click)
                    .selection(data.bind("color", Selection::single(0usize)))
                    .show_all(ui);
                if table.selected.is_some() {
                    ran = true;
                    Menu::close_after_pick(ui);
                }
            });
        });
        let mut output = StoryOutput::from(shown.output);
        output.clicked |= ran;
        output
    })
}

/// The context menu of an app that hides a context menu's shortcuts (`ContextMenuShortcuts::Hidden`, FilmCraft's): its
/// rows and its submenu's show no shortcut column, while the click menu beside it keeps its shortcuts.
#[story(Menu<'static>, covers = [], drive = Drive::Never, title = "Context menu without shortcuts")]
fn context_menu_shortcuts_hidden(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::ContextMenuShortcuts::Hidden);
        },
        |ui| {
            in_row(ui, |ui| {
                let target = Button::new("Right-click, or focus and press Shift+F10").show(ui);
                let mut ran = false;
                let shown = Menu::context("Edit", &target).open(Bind::bound(data.value("open", true))).show(ui, |ui, _| {
                    ran |= MenuItem::new("Cut").shortcut("Ctrl+X").show(ui).ran;
                    ran |= MenuItem::new("Copy").shortcut("Ctrl+C").show(ui).ran;
                    ran |= MenuItem::new("Paste").shortcut("Ctrl+V").show(ui).ran;
                    Divider::horizontal().show(ui);
                    Menu::submenu_row(ui, "Zoom", |ui, _| {
                        ran |= MenuItem::new("Fit on Screen").shortcut("Ctrl+0").show(ui).ran;
                        ran |= MenuItem::new("100%").shortcut("Ctrl+1").show(ui).ran;
                    });
                });
                let tools = Button::new("Click menu").show(ui);
                let _ = Menu::new("Tools").opened_by(&tools, Trigger::Click).show(ui, |ui, _| {
                    ran |= MenuItem::new("Undo").shortcut("Ctrl+Z").show(ui).ran;
                });
                let mut output = StoryOutput::from(shown.output);
                output.clicked |= ran;
                output
            })
        },
    )
}

/// The menu of an app whose menus show no icons (`MenuIcons::Hidden`, FilmCraft's): rows that name an icon start their
/// labels at the menu's edge like the rest, and the check and swatch marks stay.
#[story(Menu<'static>, covers = [], drive = Drive::Never, title = "Menu without icons")]
fn menu_icons_hidden(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::MenuIcons::Hidden);
        },
        |ui| {
            in_row(ui, |ui| {
                let opener = Button::new("File").show(ui);
                let mut ran = false;
                let shown = Menu::new("File").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    ran |= MenuItem::new("New").icon(IconId::new("image")).shortcut("Ctrl+N").show(ui).ran;
                    ran |= MenuItem::new("Open").icon(IconId::new("settings")).shortcut("Ctrl+O").show(ui).ran;
                    Divider::horizontal().show(ui);
                    ran |= MenuItem::new("Show Rulers").check(true).show(ui).ran;
                    ran |= MenuItem::new("Red").swatch(Srgba::rgb(0.86, 0.24, 0.2)).show(ui).ran;
                });
                let mut output = StoryOutput::from(shown.output);
                output.clicked |= ran;
                output
            })
        },
    )
}

/// A quiet text menu, as an app sets it at its root (LoopCraft's): no icons (`MenuIcons::Hidden`), shortcuts slanted in
/// the label's type (`MenuShortcutType::Slanted`), no underlined letters (`MenuMnemonics::Hidden`), the submenu arrow a
/// chevron (`SubmenuArrow::Chevron`) and the active row in the hover tint (`CommandHighlight::Hover`); exclusive choices
/// show radio marks.
#[story(Menu<'static>, covers = [], drive = Drive::Never, title = "Quiet text menu")]
fn menu_quiet(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides
                .values
                .set(super::MenuIcons::Hidden)
                .set(super::MenuShortcutType::Slanted)
                .set(super::MenuMnemonics::Hidden)
                .set(crate::controls::disclosure::SubmenuArrow::Chevron)
                .set(crate::list::CommandHighlight::Hover);
        },
        |ui| {
            in_row(ui, |ui| {
                let opener = Button::new("Edit").show(ui);
                let mut ran = false;
                let shown = Menu::new("Edit").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    ran |= MenuItem::new("&Undo").icon(IconId::new("undo")).shortcut("Ctrl+Z").show(ui).ran;
                    ran |= MenuItem::new("Redo").shortcut("Ctrl+Shift+Z").enabled(false).show(ui).ran;
                    Divider::horizontal().show(ui);
                    ran |= MenuItem::new("Noise & Tone").shortcut("Ctrl+C").show(ui).ran;
                    ran |= MenuItem::new("Snap to bar").radio_mark(true).show(ui).ran;
                    ran |= MenuItem::new("Snap to beat").radio_mark(false).show(ui).ran;
                    MenuItem::submenu("Recent").show(ui);
                });
                let mut output = StoryOutput::from(shown.output);
                output.clicked |= ran;
                output
            })
        },
    )
}

/// The menu of an app whose menu headings are overlines (`MenuHeadingLook::Overline`, TextureCraft's): the heading over
/// the rows it names reads in small capitals, its accessible name as written.
#[story(Menu<'static>, covers = [], drive = Drive::Never, title = "Menu with overline headings")]
fn menu_heading_overline(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::MenuHeadingLook::Overline);
        },
        |ui| {
            in_row(ui, |ui| {
                let opener = Button::new("Add effect").show(ui);
                let mut ran = false;
                let shown = Menu::new("Add effect menu").open(data.bind("open", true)).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::heading("Add effect").show(ui);
                    ran |= MenuItem::new("Blur").show(ui).ran;
                    ran |= MenuItem::new("Levels").show(ui).ran;
                });
                let mut output = StoryOutput::from(shown.output);
                output.clicked |= ran;
                output
            })
        },
    )
}

/// An open context menu with a row of alignment icons between two rows, its middle icon disabled.
#[story(MenuIconRow<'static>, covers = [Default], drive = Drive::Never)]
fn menu_icon_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let icons = [
        MenuIcon::new(IconId::new("align_edge_left"), "Align Left Edges"),
        MenuIcon::new(IconId::new("align_edge_hcenter"), "Align Centres").enabled(false),
        MenuIcon::new(IconId::new("align_edge_right"), "Align Right Edges"),
    ];
    in_row(ui, |ui| {
        let target = Button::new("Right-click, or focus and press Shift+F10").show(ui);
        let mut ran = false;
        let shown = Menu::context("Arrange", &target).open(Bind::bound(data.value("open", true))).show(ui, |ui, _| {
            ran |= MenuItem::new("Group").shortcut("Ctrl+G").show(ui).ran;
            let row = MenuIconRow::new("Align", &icons).show(ui);
            ran |= MenuItem::new("Ungroup").shortcut("Ctrl+Shift+G").show(ui).ran;
            StoryOutput::from(row)
        });
        let mut output = match shown.inner {
            Some(row) => row,
            None => StoryOutput::from(shown.output),
        };
        output.clicked |= ran;
        output
    })
}

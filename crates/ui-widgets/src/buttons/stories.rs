//! Stories of the buttons.

use super::{
    Arrangement, Button, ButtonChord, CommandSearch, ControlPlace, GroupLevel, IconButton, IconButtonShape, Link, LinkLook, PopupMark, PressFocus,
    PushButtonLook, SplitButton, SplitMenu, SplitMenuEnablement, ToggleButton,
};
use crate::contract::{Bind, BodyCx, Entry, LeastWidth, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger, Validity, clicked};
use crate::display::{Picture, PictureSize, Shade, Text};
use crate::layout_components::{Grid, Row, Stack};
use crate::list::{ThumbAspect, ThumbSize};
use crate::menu::{Menu, MenuItem};
use crate::primitives::{AppIcons, HAlign, IconMark, IconSpec, register_app_icons};
use crate::runtime::commands::{CommandState, CommandStates, EditCommands};
use crate::runtime::env::{Message, with_env};
use crate::style::{DataColor, SurfaceKind, TextInk};
use crate::testing::pictures::sample_picture;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_behavior::{ColumnWidth, IconId, Mixed, Proposal};
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ControlSize, Variant};
use egui::{Color32, Key, Modifiers, Ui};

const SIZES: [(&str, ControlSize); 2] = [("Sm", ControlSize::Sm), ("Md", ControlSize::Md)];

/// Accent ink on a ghost face, with and without an icon.
#[story(Button<'static>, covers = [], drive = Drive::Never)]
fn button_ghost_accent(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            for enabled in [true, false] {
                for icon in [false, true] {
                    let mut button = Button::new("Hear this voice")
                        .variant(Variant::look(Emphasis::Ghost, Tone::Accent))
                        .enabled(enabled)
                        .id_salt((enabled, icon));
                    if icon {
                        button = button.icon(IconId::new("play"));
                    }
                    button.show(ui);
                }
            }
        })
        .into()
}

/// Effect slots, as closed dropdowns (`ButtonFrame::Dropdown`) with the menu arrow: an item in use, a set-aside one in
/// the muted text ink (a bypassed effect: still on and usable) and a disabled one, so the muted ink reads between the
/// two.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Muted ink")]
fn button_muted_ink(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .show(ui, |ui, _| {
            for (label, ink, enabled) in [("Reverb", TextInk::Normal, true), ("Delay", TextInk::Muted, true), ("Chorus", TextInk::Normal, false)] {
                Button::new(label)
                    .frame(super::ButtonFrame::Dropdown)
                    .size(ControlSize::Sm)
                    .align(HAlign::Start)
                    .trailing_icon(IconId::new("chevron_down"))
                    .ink(ink)
                    .enabled(enabled)
                    .id_salt(label)
                    .show(ui);
            }
        })
        .into()
}

/// Drag-only source controls, including an unavailable source.
#[story(IconButton<'static>, covers = [], drive = Drive::Never)]
fn icon_button_drag_source(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    for (icon, label, enabled) in [("film", "Drag video", true), ("audio", "Drag audio", true), ("copy", "Drag both", false)] {
        IconButton::new(IconId::new(icon))
            .label(label)
            .tooltip(label)
            .enabled(enabled)
            .drag_source(label, crate::contract::DragPreview::None)
            .show(ui);
    }
    StoryOutput::default()
}

/// Push buttons that are drag sources and still click: a mixer's channel names, which a drag moves and a click picks.
#[story(Button<'static>, covers = [], drive = Drive::Activate)]
fn button_drag_source(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Row::new()
        .show(ui, |ui, _| {
            let mut output = StoryOutput::from(Button::new("Drums").drag_source("Drums", crate::contract::DragPreview::None).show(ui));
            for name in ["Bass", "Keys"] {
                output.clicked |= StoryOutput::from(Button::new(name).drag_source(name, crate::contract::DragPreview::None).show(ui)).clicked;
            }
            output
        })
        .inner
        .unwrap_or_default()
}

/// Every variant at each size (rows, each under its name) at rest, disabled and loading (columns). Where the full grid
/// is wider than the room, the loading column is left out.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Variants")]
fn button_variants(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const ALL: &[ColumnWidth] = &[ColumnWidth::Content; 4];
    const STATES: [(&str, bool, bool); 3] = [("rest", true, false), ("disabled", false, false), ("loading", true, true)];
    let variants = [("Primary", Variant::PRIMARY), ("Secondary", Variant::SECONDARY), ("Ghost", Variant::GHOST), ("Danger", Variant::DANGER)];
    let label = data.value("label", String::from("Button")).clone();
    let rows = |ui: &mut Ui, states: &[(&str, bool, bool)]| {
        for (name, variant) in variants {
            for (size_name, size) in SIZES {
                Text::new(format!("{name} {size_name}").to_lowercase()).shade(Shade::Muted).show(ui);
                for &(state, enabled, loading) in states {
                    Button::new(label.clone())
                        .variant(variant)
                        .size(size)
                        .enabled(enabled)
                        .loading(loading)
                        .id_salt((name, size_name, state))
                        .show(ui);
                }
            }
        }
    };
    let full = Grid::new(ALL).with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| rows(ui, &STATES));
    let (columns, states) = if full.x <= ui.available_width() { (ALL, &STATES[..]) } else { (&ALL[..3], &STATES[..2]) };
    Grid::new(columns).show(ui, |ui, _| rows(ui, states)).into()
}

/// The push buttons of an app that sets `PushButtonLook::Filled` at its root: a button, a split button and a disabled
/// button at each size, filled neutral tiles with no edge at rest. Under the pointer they take the hover fill and the
/// control edge, pressed the pressed fill and the accent edge.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Filled")]
fn button_filled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    let shown = with_env(
        ui,
        |overrides| {
            overrides.values.set(PushButtonLook::Filled);
        },
        |ui| {
            Grid::new(&[ColumnWidth::Content; 3]).show(ui, |ui, _| {
                for (size_name, size) in SIZES {
                    Button::new("Cancel").size(size).id_salt(("rest", size_name)).show(ui);
                    SplitButton::new("Trace", &entries).size(size).id_salt(("split", size_name)).show(ui);
                    Button::new("Unavailable").size(size).enabled(false).id_salt(("disabled", size_name)).show(ui);
                }
            })
        },
    );
    shown.into()
}

#[story(Button<'static>, covers = [Default], group = "Playground", title = "Playground")]
fn button(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let variants = [("Primary", Variant::PRIMARY), ("Secondary", Variant::SECONDARY), ("Ghost", Variant::GHOST), ("Danger", Variant::DANGER)];
    let variant = *data.choice("variant", Variant::PRIMARY, &variants);
    let size = *data.choice("size", ControlSize::Md, &SIZES);
    let icon = *data.choice("icon", Some("save"), &[("None", None), ("Save", Some("save")), ("chevron_right", Some("chevron_right"))]);
    let disabled = *data.value("disabled", false);
    let loading = *data.value("loading", false);
    let label = data.value("label", String::from("Save the document as a copy")).clone();
    let mut button = Button::new(label).variant(variant).size(size).enabled(!disabled).loading(loading);
    if let Some(icon) = icon {
        button = button.icon(IconId::new(icon));
    }
    let shown = button.show(ui);
    shown.into()
}

#[story(Button<'static>, covers = [], disabled_text = "Nothing to save", group = "Playground", title = "With reason")]
fn button_with_reason(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Button::new("Save").tooltip(data.tooltip("Save the document")).show(ui).into()
}

#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Playground", title = "Loading")]
fn button_loading(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Button::new("Saving").icon(IconId::new("save")).loading(true).show(ui).into()
}

/// The command the search opener stories fire: an app command, so it is enabled in a story with no focused field. Its
/// set is registered in every test binary that links the stories, so its chord keeps clear of the chords trials bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "buttonStory", story)]
enum SearchStoryCommand {
    #[command(label = "Search", default = "Cmd+Shift+F")]
    Open,
}

/// The command-search opener: the search glyph, the placeholder and the chord of its command at the end.
#[story(CommandSearch, covers = [Default])]
fn command_search(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    CommandSearch::new(SearchStoryCommand::Open, "Search commands and settings").show(ui).into()
}

/// In a narrow room the chord keeps its width and the placeholder is cut; the tooltip shows it whole.
#[story(CommandSearch, covers = [LongText], drive = Drive::Never, title = "Narrow")]
fn command_search_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(ui.available_width() * 0.3);
    CommandSearch::new(SearchStoryCommand::Open, "Search commands and settings").show(ui).into()
}

#[story(CommandSearch, covers = [], drive = Drive::Never, title = "Disabled")]
fn command_search_disabled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    CommandSearch::new(SearchStoryCommand::Open, "Search commands and settings").enabled(false).show(ui).into()
}

/// A right-to-left placeholder: the glyph at the reading start and the chord, which keeps its left-to-right order, at
/// the reading end.
#[story(CommandSearch, covers = [], drive = Drive::Never, group = "Right to left", title = "Right to left")]
fn command_search_rtl(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    CommandSearch::new(SearchStoryCommand::Open, "חיפוש פקודות והגדרות").show(ui).into()
}

#[story(IconButton<'static>, covers = [Default])]
fn icon_button(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    IconButton::new(IconId::new("settings")).label("Settings").show(ui).into()
}

/// The round shape: the fill under the pointer and while pressed is the button's inscribed circle, as on a title row's
/// bare close x.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Round")]
fn icon_button_round(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    IconButton::new(IconId::new("close")).label("Close").size(ControlSize::Md).shape(IconButtonShape::Round).show(ui).into()
}

/// The glyph alone, as wide as it is, for the end of a line of text.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Glyph")]
fn icon_button_glyph(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    IconButton::new(IconId::new("refresh")).label("Refresh").shape(IconButtonShape::Glyph).show(ui).into()
}

/// While what it started is under way: a spinner in the glyph's place.
#[story(IconButton<'static>,covers = [], drive = Drive::Never, title = "Loading")]
fn icon_button_loading(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    IconButton::new(IconId::new("refresh")).label("Refresh").loading(true).show(ui).into()
}

/// A menu button that picks one of its menu's rows, as an Align To button does: it reads as a combo box named by its
/// label, with the picked row as its value, and the picked row carries the check mark.
#[story(IconButton<'static>, covers = [], title = "Choice")]
fn icon_button_choice(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const CHOICES: [&str; 3] = ["Align to Selection", "Align to Key Object", "Align to Artboard"];
    let picked = *data.value("picked", 0_usize);
    let button = IconButton::new(IconId::new("align_edge_left"))
        .label("Align To")
        .popup(PopupKind::Menu)
        .popup_mark(PopupMark::Menu)
        .choice(CHOICES[picked])
        .show(ui);
    Menu::new("Align To").opened_by(&button.response, Trigger::Press).show(ui, |ui, _| {
        for (at, choice) in CHOICES.into_iter().enumerate() {
            if MenuItem::new(choice).check(at == picked).id_salt(at).show(ui).ran {
                *data.value("picked", 0_usize) = at;
            }
        }
    });
    button.into()
}

/// A button whose press leaves the editor focused. Its click moves no focus, so the story reports it as its own.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Keep focus")]
fn icon_button_keep_focus(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        crate::text::TextField::new("Text", Bind::bound(data.value("focus_text", String::new()))).show(ui);
        clicked(&IconButton::new(IconId::new("close")).label("Close").press_focus(PressFocus::Keep).show(ui))
    });
    let closed = shown.inner == Some(true);
    let mut output = StoryOutput::from(shown);
    output.clicked |= closed;
    output
}

/// A tool strip: the first tool selected, as the gallery card shows it.
#[story(IconButton<'static>, covers = [], drive = Drive::Never)]
fn icon_button_selected(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (i, (icon, label)) in
            [("undo", "Undo"), ("redo", "Redo"), ("copy", "Copy"), ("trash", "Delete"), ("settings", "Settings")].into_iter().enumerate()
        {
            IconButton::new(IconId::new(icon)).label(label).selected(i == 0).id_salt(icon).show(ui);
        }
    });
    shown.into()
}

/// A menu button that is on beside the same button off, as a view's channel menu shows a channel other than its
/// default: the on one takes a toggle's on look.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Menu button on")]
fn a_menu_button_that_is_on(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for on in [true, false] {
            Button::new("Red")
                .trailing_icon(crate::controls::disclosure::DisclosureGlyph::menu_button())
                .popup(PopupKind::Menu)
                .selected(on)
                .id_salt(if on { "on" } else { "off" })
                .show(ui);
        }
    });
    shown.into()
}

/// Icon buttons with a colour badge on their icon, enabled and then disabled: a disabled button dims each badge and
/// keeps its hue.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Badge")]
fn icon_button_badge(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const BADGES: [(&str, Color32); 2] = [("Red", Color32::from_rgb(230, 51, 51)), ("Blue", Color32::from_rgb(51, 102, 230))];
    let shown = Row::new().show(ui, |ui, _| {
        for enabled in [true, false] {
            for (name, color) in BADGES {
                IconButton::new(IconSpec::svg(IconId::new("eyedropper")).badge(DataColor::new(color)))
                    .label(name)
                    .enabled(enabled)
                    .id_salt((name, enabled))
                    .show(ui);
            }
        }
    });
    shown.into()
}

/// Icon buttons with a data-colour bar across the bottom of the icon: the default thickness and a weighted one (a
/// pen's width), enabled and then disabled.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Bar mark")]
fn icon_button_bar_mark(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let color = DataColor::new(Color32::from_rgb(230, 180, 30));
    let marks = [("Highlight", IconMark::bar(color)), ("Pen", IconMark::weighted_bar(color, 4.0))];
    let shown = Row::new().show(ui, |ui, _| {
        for enabled in [true, false] {
            for (name, mark) in marks {
                IconButton::new(IconSpec::svg(IconId::new("eyedropper")).with_mark(mark))
                    .label(name)
                    .enabled(enabled)
                    .id_salt((name, enabled))
                    .show(ui);
            }
        }
    });
    shown.into()
}

/// Playing and paused controls keep their scrim and white ink legible over a photograph.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Over a picture")]
fn icon_button_over_picture(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let image = || sample_picture(3, [256, 128]);
    let photo = Picture::new("", 3, image).aspect(ThumbAspect::new(2, 1)).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui);
    Row::new()
        .show_at(ui, photo.rect, |ui, _| {
            IconButton::new(IconId::new("pause")).label("Pause").variant(IconButton::OVER_PICTURE).id_salt("playing").show(ui);
            IconButton::new(IconId::new("play")).label("Play").variant(IconButton::OVER_PICTURE).id_salt("paused").show(ui);
        })
        .into()
}

/// The cap's ink stroke overlaps its fixed colour; a disc and ring distinguish enabled and disabled looks.
const TWO_INK_PEN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M5 15 L14 6 L18 10 L9 19 L5 19 Z" fill="black"/><rect class="accent" x="3" y="21" width="18" height="2" fill="black"/><circle class="fixed" cx="18" cy="5" r="2" fill="#d04848"/><path d="M16 5 H20" fill="none" stroke="black"/><g class="on"><circle cx="3" cy="5" r="2" fill="black"/></g><g class="off"><circle cx="8" cy="5" r="2" fill="none" stroke="black"/></g></svg>"##;

/// The pen's name in [`STORY_ICONS`]; the icon-id scan reads only catalog ids written as literals, so the story names
/// its app icon through this constant.
const TWO_INK_PEN_NAME: &str = "story_two_ink_pen";

/// The stories' own app icon set, under a name no other story or app uses.
static STORY_ICONS: AppIcons = AppIcons::new("ui-widgets-stories", None, &[(TWO_INK_PEN_NAME, TWO_INK_PEN)]);

/// Enabled runs preserve overlapping ink and fixed colour; disabled parts share one silhouette.
#[story(IconButton<'static>, covers = [], drive = Drive::Never, title = "Two-look icon")]
fn icon_button_two_ink(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    // A second registration of the same set is a no-op, so the story registers it on every run.
    register_app_icons(&STORY_ICONS);
    let shown = Row::new().show(ui, |ui, _| {
        for enabled in [true, false] {
            IconButton::new(IconId::new(TWO_INK_PEN_NAME)).label("Pen").enabled(enabled).id_salt(enabled).show(ui);
        }
    });
    shown.into()
}

/// Stacked buttons, the icon over the label, with a one-line and a two-line label at each size.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Stacked")]
fn button_stacked(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (size_name, size) in SIZES {
            for label in ["Paste", "Insert page break"] {
                Button::new(label).icon(IconId::new("copy")).arrangement(Arrangement::Stacked).size(size).id_salt((size_name, label)).show(ui);
            }
        }
    });
    shown.into()
}

/// Buttons that keep room for their widest text: "1%" and "500%" with room for "500%" are equally wide, beside "1%"
/// without it.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Room for the widest text")]
fn button_room_for(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for label in ["1%", "500%"] {
            Button::new(label).room_for("500%").variant(Variant::GHOST).id_salt(label).show(ui);
        }
        Button::new("1%").variant(Variant::GHOST).id_salt("no room").show(ui);
    });
    shown.into()
}

/// Stacked buttons with a rendered picture in the icon's place: square and wide.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Stacked with a picture")]
fn button_stacked_picture(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (label, key, aspect, pixels) in [("Equation", 3, ThumbAspect::SQUARE, [64, 64]), ("Fraction", 5, ThumbAspect::new(2, 1), [128, 64])] {
            let image = move || sample_picture(key, pixels);
            let picture = Picture::new("", key, image);
            Button::new(label).picture(aspect, picture).arrangement(Arrangement::Stacked).id_salt(label).show(ui);
        }
    });
    shown.into()
}

/// A pad that holds the pointer while it is pressed: dragging it adds its motion to the readout beside it, on past the
/// window's edge, with the pointer hidden until the release puts it back where the press began.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Press and hold", title = "Hold pad")]
fn button_hold_pad(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let travel = data.value("travel", egui::Vec2::ZERO);
    let shown = Row::new().show(ui, |ui, _| {
        let image = || sample_picture(7, [64, 64]);
        let pad = Button::new("Move").picture(ThumbAspect::SQUARE, Picture::new("", 7, image)).holds_pointer().show(ui);
        *travel += pad.drag_delta;
        Text::new(format!("{:.0}, {:.0}", travel.x, travel.y)).show(ui);
    });
    shown.into()
}

/// The same inline buttons at full size and inside a compact group, where they drop their labels and keep them as
/// their names and tooltips.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Compact in a group")]
fn button_compact_in_group(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    let shown = Row::new().show(ui, |ui, _| {
        Button::new("Save").icon(IconId::new("save")).id_salt("full").show(ui);
        SplitButton::new("Trace", &entries).icon(IconId::new("image")).id_salt("full split").show(ui);
        with_env(
            ui,
            |overrides| {
                overrides.values.set(GroupLevel::Compact);
            },
            |ui| {
                Button::new("Save").icon(IconId::new("save")).id_salt("compact").show(ui);
                SplitButton::new("Trace", &entries).icon(IconId::new("image")).id_salt("compact split").show(ui);
            },
        );
    });
    shown.into()
}

/// A page's side menu: full-width ghost buttons on the brand surface, in the `SideMenu` place, at least the side
/// menu's width, one of them current, as a File page's list of pages shows them.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "In a side menu")]
fn button_in_side_menu(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Stack::new().surface(SurfaceKind::Brand).least_width(LeastWidth::SideMenu).show(ui, |ui, _| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::SideMenu);
            },
            |ui| {
                for enabled in [true, false] {
                    for (name, icon) in [("Home", IconId::new("home")), ("Open", IconId::new("open")), ("Save", IconId::new("save"))] {
                        Button::new(name)
                            .icon(icon)
                            .variant(Variant::GHOST)
                            .sizing(Sizing::FillWidth)
                            .align(HAlign::Start)
                            .selected(name == "Open")
                            .enabled(enabled)
                            .id_salt((name, enabled))
                            .show(ui);
                    }
                }
            },
        );
    });
    shown.into()
}

/// A page's call to action: a primary button with its icon in the `CallToAction` place, `size.page.action` high,
/// beside a standard one.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "As a call to action")]
fn button_as_call_to_action(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::CallToAction);
            },
            |ui| {
                Button::new("Join the community").icon(IconId::new("note")).variant(Variant::PRIMARY).show(ui);
            },
        );
        Button::new("Open").show(ui);
    });
    shown.into()
}

/// A start page's New and Open in the `PageAction` place: at least `size.page.button` high with at least
/// `size.page.button_side` beside their labels (a push button's own in the built-in size sets).
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "As page actions")]
fn button_as_page_action(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlPlace::PageAction);
        },
        |ui| {
            Row::new().show(ui, |ui, _| {
                Button::new("New file").variant(Variant::PRIMARY).show(ui);
                Button::new("Open").show(ui);
            })
        },
    )
    .into()
}

/// The two states of a labelled toggle with a filled resting face.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never)]
fn toggle_button_filled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(super::TextToggleLook::new(super::ActiveLook::Solid).filled());
        },
        |ui| toggle_button_on(ui, data),
    )
}

/// One toggle off and one on with an icon, as the gallery card shows them.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never)]
fn toggle_button_on(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        ToggleButton::new("Snap to grid", data.bind("snap", false)).id_salt("snap").show(ui);
        ToggleButton::new("Guides", data.bind("on", true)).icon(IconId::new("eye")).id_salt("guides").show(ui);
    });
    shown.into()
}

/// The story remembers the last activation's count so the readout survives settling passes.
#[story(ToggleButton<'static>, covers = [], title = "Double click")]
fn toggle_button_double_click(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = ToggleButton::new("Snap to grid", data.bind("double_click", false)).show(ui);
    let clicks = data.value("clicks", 0);
    if shown.clicks != 0 {
        *clicks = shown.clicks;
    }
    let words = match *clicks {
        0 => "No click",
        1 => "Single click",
        2 => "Double click",
        _ => "Multiple clicks",
    };
    StoryOutput::from(shown).readout(words)
}

/// Icon-only toggles in the glyph-only on looks, off and on: [`ActiveLook::Ink`] (the glyph in the accent while on, a
/// keyframe stopwatch) and [`ActiveLook::Bare`] (no change but the on icon, an effect's on/off switch).
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Glyph-only on looks")]
fn toggle_button_glyph_looks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (look, name) in [(super::ActiveLook::Ink, "ink"), (super::ActiveLook::Bare, "bare")] {
            crate::runtime::env::with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    let keys: [(&'static str, bool); 2] =
                        if name == "ink" { [("ink.off", false), ("ink.on", true)] } else { [("bare.off", false), ("bare.on", true)] };
                    for (key, on) in keys {
                        ToggleButton::new(key, data.bind(key, on)).icon(IconId::new("eye")).icon_only().id_salt(key).show(ui);
                    }
                },
            );
        }
    });
    shown.into()
}

/// Labelled toggles that ask for their own on look, off and on: [`ActiveLook::Solid`](super::ActiveLook::Solid), a
/// track's name on its targeting switch, a solid accent tile while on.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Own on look")]
fn toggle_button_own_look(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (key, on) in [("V1", false), ("A1", true)] {
            ToggleButton::new(key, data.bind(key, on))
                .variant(Variant::GHOST)
                .active_look(super::ActiveLook::Solid)
                .size(ControlSize::Sm)
                .id_salt(key)
                .show(ui);
        }
    });
    shown.into()
}

/// Full-width toggles that are the rows of a list, their labels at the reading start
/// ([`HAlign::Start`](crate::primitives::HAlign::Start)): one off, one on, and one on with a trailing icon, which
/// stays at the reading end.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Labels at the reading start")]
fn toggle_button_start_aligned(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Stack::new().least_width(LeastWidth::SideMenu).show(ui, |ui, _| {
        for (key, on, checked) in [("Name (A–Z)", false, false), ("Date added", true, false), ("Size", true, true)] {
            let toggle = ToggleButton::new(key, data.bind(key, on))
                .variant(Variant::GHOST)
                .active_look(super::ActiveLook::Solid)
                .sizing(Sizing::FillWidth)
                .align(HAlign::Start)
                .id_salt(key);
            let toggle = if checked { toggle.trailing_icon(IconId::new("check")) } else { toggle };
            toggle.show(ui);
        }
    });
    shown.into()
}

/// An app whose labelled toggles have their own on look ([`TextToggleLook`](super::TextToggleLook)): its icon toggles
/// show on in the scope's [`ActiveLook::Pressed`](super::ActiveLook::Pressed) fill, its labelled ones as a solid accent
/// tile, side by side in one panel.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Labelled toggles' own look")]
fn toggle_button_text_look(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::ActiveLook::Pressed);
            overrides.values.set(super::TextToggleLook::new(super::ActiveLook::Solid));
        },
        |ui| {
            Row::new().show(ui, |ui, _| {
                for (key, on) in [("bold", true), ("italic", false)] {
                    ToggleButton::new(key, data.bind(key, on))
                        .icon(IconId::new(if on { "text_bold" } else { "text_italic" }))
                        .icon_only()
                        .id_salt(key)
                        .show(ui);
                }
                for (key, on) in [("L", true), ("R", false)] {
                    ToggleButton::new(key, data.bind(key, on)).size(ControlSize::Sm).id_salt(key).show(ui);
                }
            })
        },
    );
    shown.into()
}

/// An app whose labelled toggles are flat while off ([`TextToggleLook::flat`](super::TextToggleLook::flat)): an off
/// toggle is its label alone until the pointer is over it, an on one the solid accent tile (FilmCraft's effect editors).
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Labelled toggles flat while off")]
fn toggle_button_text_look_flat(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = crate::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(super::TextToggleLook::new(super::ActiveLook::Solid).flat());
        },
        |ui| {
            Row::new().show(ui, |ui, _| {
                for (key, on) in [("Solo", true), ("Bypass", false), ("Limiter", false)] {
                    ToggleButton::new(key, data.bind(key, on)).id_salt(key).show(ui);
                }
            })
        },
    );
    shown.into()
}

#[story(ToggleButton<'static>, covers = [Default])]
fn toggle_button(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("size", ControlSize::Md, &SIZES);
    let disabled = *data.value("disabled", false);
    let label = data.value("label", String::from("Snap to grid")).clone();
    ToggleButton::new(label, data.bind("on", false)).icon(IconId::new("eye")).size(size).enabled(!disabled).show(ui).into()
}

/// A stacked toggle, off and on.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Stacked")]
fn toggle_button_stacked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        ToggleButton::new("Gridlines", data.bind("grid", false)).icon(IconId::new("eye")).arrangement(Arrangement::Stacked).id_salt("grid").show(ui);
        ToggleButton::new("Show rulers", data.bind("rulers", true))
            .icon(IconId::new("eye"))
            .arrangement(Arrangement::Stacked)
            .id_salt("rulers")
            .show(ui);
    });
    shown.into()
}

/// Dropdown buttons in a rack of dense rows, as a mixer strip's effect slots: a caption line high, an empty slot's
/// box as tall as a named one. The empty slot paints no label and keeps an accessible name.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "In a rack")]
fn button_in_rack(ui: &mut Ui, _data: &mut StoryData) -> StoryOutput {
    let shown = with_env(
        ui,
        |overrides| {
            overrides.values.set(super::ControlPlace::Rack);
        },
        |ui| {
            Stack::new().gap(crate::contract::Gap::Tight).show(ui, |ui, _| {
                for (at, (name, painted)) in [("Reverb", "Reverb"), ("Compressor", "Compressor"), ("Empty effect slot", "")].into_iter().enumerate() {
                    Button::new(name)
                        .painted(painted)
                        .frame(super::ButtonFrame::Dropdown)
                        .sizing(Sizing::FillWidth)
                        .trailing_icon(IconId::new("chevron_down"))
                        .id_salt(at)
                        .show(ui);
                }
            })
        },
    );
    shown.into()
}

/// Stacked buttons in a ribbon group: flat at rest, one height for a one-line label and a label that names its break
/// (`"Page\nNumber"`, its chevron on the second line), icons on one line, and toggles flat off and on the plate on.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Stacked in a ribbon")]
fn toggle_button_stacked_in_ribbon(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = with_env(
        ui,
        |overrides| {
            overrides.values.set(super::ControlPlace::Ribbon);
        },
        |ui| {
            Row::new().show(ui, |ui, _| {
                Button::new("Pictures").icon(IconId::new("image")).arrangement(Arrangement::Stacked).id_salt("pictures").show(ui);
                Button::new("Page\nNumber")
                    .icon(IconId::new("copy"))
                    .trailing_icon(IconId::new("chevron_down"))
                    .arrangement(Arrangement::Stacked)
                    .id_salt("page number")
                    .show(ui);
                ToggleButton::new("Track\nChanges", data.bind("track", false))
                    .icon(IconId::new("eye"))
                    .arrangement(Arrangement::Stacked)
                    .id_salt("track")
                    .show(ui);
                ToggleButton::new("Select", data.bind("select", true))
                    .icon(IconId::new("eye"))
                    .arrangement(Arrangement::Stacked)
                    .id_salt("select")
                    .show(ui);
            })
        },
    );
    shown.into()
}

/// A strip's Mute, Solo and Record under the status look (`SwitchTones::Status`): small filled tiles, Mute and Record on
/// in their own tones, Solo off; a transport's icon-only Record lit in its tone; and a labelled Record pill that lights
/// only its dot (`ActiveLook::Ink`).
#[story(ToggleButton<'static>, covers = [], drive = Drive::Never, title = "Status tones")]
fn toggle_button_status_tones(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = with_env(
        ui,
        |overrides| {
            overrides.values.set(super::SwitchTones::Status);
        },
        |ui| {
            Row::new().show(ui, |ui, _| {
                ToggleButton::new("M", data.bind("mute", true)).meaning(super::SwitchMeaning::Mute).id_salt("mute").show(ui);
                ToggleButton::new("S", data.bind("solo", false)).meaning(super::SwitchMeaning::Solo).id_salt("solo").show(ui);
                ToggleButton::new("R", data.bind("arm", true)).meaning(super::SwitchMeaning::Record).id_salt("arm").show(ui);
                ToggleButton::new("Record", data.bind("record", true))
                    .icon(IconId::new("circle_filled"))
                    .icon_only()
                    .meaning(super::SwitchMeaning::Record)
                    .id_salt("record")
                    .show(ui);
                ToggleButton::new("Record", data.bind("pill", true))
                    .icon(IconId::new("circle_filled"))
                    .meaning(super::SwitchMeaning::Record)
                    .active_look(super::ActiveLook::Ink)
                    .id_salt("pill")
                    .show(ui);
            })
        },
    );
    shown.into()
}

/// Rests the pointer on the toggle, clicks it and stays: its output reports the click while the pointer stays.
fn click_and_stay(fixture: &mut Fixture) {
    if let Some(toggle) = fixture.by_label("Snap to grid") {
        fixture.click(&toggle);
    }
    fixture.idle(2);
}

/// A toggle clicked with the pointer still over it: the output's `hover` is over and clicked until the pointer leaves.
#[story(ToggleButton<'static>, covers = [], drive = Drive::Custom(click_and_stay), title = "Clicked under the pointer")]
fn toggle_button_clicked_under_pointer(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = ToggleButton::new("Snap to grid", data.bind("snap_hover", false)).icon(IconId::new("eye")).show(ui);
    // The hold is the component's own state, which a measuring run does not carry: the story words it in its readout,
    // not in its data, which the purity probe compares.
    let clicked = shown.hover.clicked;
    StoryOutput::from(shown).readout(if clicked { "Clicked, pointer still over" } else { "Not clicked" })
}

#[story(ToggleButton<'static>, covers = [Mixed], drive = Drive::Never)]
fn toggle_button_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ToggleButton::new("Snap to grid", data.bind_mixed("mixed", Mixed::Mixed)).show(ui).into()
}

#[story(ToggleButton<'static>, covers = [Invalid], drive = Drive::Never)]
fn toggle_button_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_on = |on: &bool| if *on { Validity::Refuse(Message::new("Snapping is not available here")) } else { Validity::Ok };
    ToggleButton::new("Snap to grid", data.bind("invalid", true).check(refuse_on)).show(ui).into()
}

fn presets() -> [Entry<u8>; 4] {
    [
        Entry::new(0, "Black and white").icon(IconId::new("eye")).checked(true),
        Entry::new(1, "Colour"),
        Entry::separator(),
        Entry::new(2, "Grayscale").enabled(false),
    ]
}

#[story(SplitButton<'static, u8>, covers = [Default], drive = Drive::Activate)]
fn split_button(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    SplitButton::new("Trace", &entries).icon(IconId::new("image")).arrow_label("Tracing presets").show(ui).into()
}

/// The main part keeps its name as its tooltip while the arrow names its own options.
#[story(SplitButton<'static, u8>, covers = [], drive = Drive::Never, title = "Icon only")]
fn split_button_icon_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    SplitButton::new("Bullets", &entries).icon(IconId::new("list")).icon_only().arrow_label("Bullets options").show(ui).into()
}

fn open_menu(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

#[story(SplitButton<'static, u8>, covers = [Open], drive = Drive::Custom(open_menu))]
fn split_button_open(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    SplitButton::new("Trace", &entries).icon(IconId::new("image")).arrow_label("Tracing presets").show(ui).into()
}

/// A stacked split button: the icon is the main part, the label and its chevron the arrow part under it.
#[story(SplitButton<'static, u8>, covers = [], drive = Drive::Never, title = "Stacked")]
fn split_button_stacked(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let entries = presets();
    SplitButton::new("Trace", &entries).icon(IconId::new("image")).arrow_label("Tracing presets").arrangement(Arrangement::Stacked).show(ui).into()
}

/// The rows a split button's body shows.
fn paste_rows(ui: &mut Ui, _: &mut BodyCx<'_>) {
    MenuItem::new("Keep source formatting").show(ui);
    MenuItem::new("Merge formatting").show(ui);
    MenuItem::new("Keep text only").show(ui);
}

/// A split button whose arrow opens a menu the caller draws, open.
#[story(SplitButton<'static, u8>, covers = [Open], drive = Drive::Custom(open_menu), title = "Body")]
fn split_button_body(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SplitButton::<u8>::body("Paste", paste_rows).icon(IconId::new("copy")).show(ui).into()
}

/// A split button whose main part is the Paste command, stacked as a ribbon shows it, its menu the paste options.
#[story(SplitButton<'static, u8>, covers = [], drive = Drive::Never, title = "Command")]
fn split_button_command(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SplitButton::<u8>::command(EditCommands::Paste, SplitMenu::Body(Box::new(paste_rows)))
        .icon(IconId::new("copy"))
        .arrow_label("Paste options")
        .arrangement(Arrangement::Stacked)
        .show(ui)
        .into()
}

/// The command states the independent-menu story runs under: its main command, Cut, is disabled.
fn cut_disabled(states: &mut CommandStates) {
    states.set(EditCommands::Cut, CommandState::new().enabled(false));
}

/// A split button whose main command is disabled while its menu, which names an available action, stays reachable.
#[story(SplitButton<'static, u8>, covers = [], drive = Drive::Custom(open_menu), title = "Independent menu", commands = cut_disabled)]
fn split_button_independent_menu(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    SplitButton::<u8>::command(
        EditCommands::Cut,
        SplitMenu::Body(Box::new(|ui, _| {
            MenuItem::command(EditCommands::Cut).show(ui);
            MenuItem::command(EditCommands::Copy).show(ui);
        })),
    )
    .menu_enablement(SplitMenuEnablement::Independent)
    .body_menu_available(true)
    .icon(IconId::new("scissors"))
    .arrow_label("Cut options")
    .show(ui)
    .into()
}

#[story(Link, covers = [Default])]
fn link(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Link::new("Show all your shortcuts").url("https://example.com/shortcuts").show(ui).into()
}

/// A link in the link colour alone (`LinkLook::Plain`), as a start page's list of links shows it.
#[story(Link, covers = [], title = "Plain")]
fn link_plain(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(LinkLook::Plain);
        },
        |ui| Link::new("Source code on the web").url("https://example.com/source").show(ui),
    )
    .into()
}

/// A link underlined only while the pointer is over it or it shows the focus ring (`LinkLook::Hovered`).
#[story(Link, covers = [], title = "Hovered")]
fn link_hovered(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(LinkLook::Hovered);
        },
        |ui| Link::new("Source code on the web").url("https://example.com/source").show(ui),
    )
    .into()
}

/// A plain link in the muted text shade (`Link::shade`), as a status bar's language readout opens its setting.
#[story(Link, covers = [], title = "Muted shade")]
fn link_muted(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(LinkLook::Plain);
        },
        |ui| Link::new("English (United States)").shade(crate::display::Shade::Muted).show(ui),
    )
    .into()
}

/// A command button showing its command's chord after the label.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Chord")]
fn button_chord(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Button::command(EditCommands::Copy).chord(ButtonChord::Trailing).show(ui).into()
}

/// A long label with the chord: the chord shows while the whole label fits beside it.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Chord, long text")]
fn button_chord_long_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Button::command(EditCommands::Copy).chord(ButtonChord::Trailing).label("Copy the selected objects to the clipboard").show(ui).into()
}

/// A room too short for label and chord together: the chord is dropped and the label stays whole.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "Chord, narrow room")]
fn button_chord_narrow_room(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let width = |chord| Button::command(EditCommands::Copy).chord(chord).with_changes(ui).measure_in(ui, Proposal::Ideal).x;
    // Halfway between the button without its chord and with it: room for the whole label, not for the chord too.
    let room = (width(ButtonChord::Hidden) + width(ButtonChord::Trailing)) / 2.0;
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_width(room.min(ui.available_width()));
        Button::command(EditCommands::Copy).chord(ButtonChord::Trailing).show(ui)
    })
    .into()
}

/// A button with a muted second line under its icon and label.
#[story(Button<'static>, covers = [], drive = Drive::Never, group = "Variants", title = "With detail")]
fn button_with_detail(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Button::new("Quick start").icon(IconId::new("eye")).detail("Learn the basics of drawing in five minutes").show(ui).into()
}

/// A link inside a sentence short enough to stay on one line at every text size. It has no closing stop: a neutral
/// end moves under right-to-left and changes the run's width.
#[story(Link, covers = [], drive = Drive::Never, title = "In a sentence")]
fn link_in_sentence(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        Text::new("See").show(ui);
        Link::new("the shortcuts guide").url("https://example.com/shortcuts").id_salt("guide").show(ui);
        Text::new("to change a key").show(ui);
    });
    shown.into()
}

/// An icon button reporting that it is held, from the press to the release, also after the pointer leaves it.
#[story(IconButton<'static>, covers = [], title = "Press and hold")]
fn icon_button_held(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let out = IconButton::new(IconId::new("eye")).label("Hold to preview").show(ui);
    Text::new(if out.held { "Held" } else { "Not held" }).shade(Shade::Muted).show(ui);
    out.into()
}

/// A preview that is its own button: the picture is the whole face at the size the row gives it, the label "Enlarge
/// preview" names it, and the selected look marks the enlarged window as open.
#[story(Button<'static>, covers = [], drive = Drive::Never, title = "Picture face")]
fn button_picture_face(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let open = data.value("open", false);
    let shown = Row::new().show(ui, |ui, _| {
        let image = || sample_picture(9, [96, 96]);
        let picture = Picture::new("", 9, image).extent(PictureSize::Thumb(ThumbSize::Large));
        let pressed = Button::new("Enlarge preview").picture_face(picture).selected(*open).show(ui);
        if crate::contract::clicked(&pressed) {
            *open = !*open;
        }
        Stack::new().show(ui, |ui, _| {
            Text::new("Scale").show(ui);
            Text::new("Rotation").show(ui);
        });
    });
    shown.into()
}

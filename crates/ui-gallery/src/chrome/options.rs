//! The options bar: the theme and mode, the rarer appearance options in More, the workspace's own controls, and Reset
//! layout and the workspace switch at the end.

use crate::viewer::{
    AccentAxis, CONTRASTS, DENSITIES, DIRECTIONS, GalleryCommands, MODES, MOTIONS, Preview, SCALES, SCENE_MODES, SETS, TEXT_SIZES, VariantAxis,
    Viewer, Workspace,
};
use craft_behavior::{IconId, Value};
use craft_theme_editor::ThemeCommands;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{IconButton, PopupMark, ToggleButton};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::EditCommands;
use craft_ui::shell::ScreenMode;
use egui::Ui;
use std::num::NonZeroU8;

/// A select over `entries` in a field with its caption.
fn pick<T: Value>(ui: &mut Ui, caption: &'static str, value: &mut T, entries: &[Entry<T>]) {
    Field::new(caption).sizing(Sizing::Content).show(ui, |ui, _| {
        Select::new(caption, Bind::bound(&mut *value), entries).sizing(Sizing::Content).show(ui);
    });
}

/// A segmented row over `entries` in a field with its caption.
fn choose<T: Value>(ui: &mut Ui, caption: &'static str, value: &mut T, entries: &[Entry<T>]) {
    Field::new(caption).sizing(Sizing::Content).show(ui, |ui, _| {
        Segmented::new(caption, Bind::bound(&mut *value), entries).show(ui);
    });
}

/// One line of a form: what `add` shows, in a row.
fn line(ui: &mut Ui, mut add: impl FnMut(&mut Ui)) {
    Row::new().show(ui, |ui, _| add(ui));
}

/// The More popover's form: the root values the bar's own controls leave out.
fn more_form(ui: &mut Ui, viewer: &mut Viewer) {
    let env = &mut viewer.env;
    let (contrasts, densities, motions) = (CONTRASTS.entries(), DENSITIES.entries(), MOTIONS.entries());
    let (directions, text_sizes, scales, sets) = (DIRECTIONS.entries(), TEXT_SIZES.entries(), SCALES.entries(), SETS.entries());
    // The set is a root app value, not a field of the root.
    let mut set = env.component_set();
    Stack::new().show(ui, |ui, _| {
        line(ui, |ui| choose(ui, "Contrast", &mut env.contrast, &contrasts));
        line(ui, |ui| choose(ui, "Size", &mut env.density, &densities));
        line(ui, |ui| choose(ui, "Set", &mut set, &sets));
        line(ui, |ui| choose(ui, "Reduced motion", &mut env.motion, &motions));
        line(ui, |ui| choose(ui, "Direction", &mut env.direction, &directions));
        line(ui, |ui| choose(ui, "Text", &mut env.text_size, &text_sizes));
        line(ui, |ui| pick(ui, "Scale", &mut env.scale, &scales));
    });
    if set != env.component_set() {
        env.values.set(set);
    }
}

/// The Variants toggle and its menu of axes: the toggle shows whether a Variants view is open, and a press opens the
/// menu. Returns the axis chosen.
fn variants_menu(ui: &mut Ui, shown: bool, has_target: bool) -> Option<VariantAxis> {
    let mut on = shown;
    let button =
        ToggleButton::new("Variants", Bind::bound(&mut on)).trailing_icon(craft_ui::controls::disclosure::DisclosureGlyph::menu_button()).show(ui);
    let entries: Vec<Entry<VariantAxis>> = VariantAxis::ALL.into_iter().map(|axis| Entry::new(axis, axis.menu_label()).enabled(has_target)).collect();
    Menu::new("Variants").values().opened_by(&button.response, Trigger::Press).pick(ui, &entries).picked
}

/// The File button of the theme workspace and its menu of the theme document commands.
fn file_menu(ui: &mut Ui) {
    let button = IconButton::new(IconId::new("file")).label("File").popup(PopupKind::Menu).popup_mark(PopupMark::Menu).show(ui);
    Menu::new("File").opened_by(&button.response, Trigger::Press).show(ui, |ui, _| {
        for command in ThemeCommands::ALL {
            if matches!(command, ThemeCommands::Save | ThemeCommands::AddToLibrary) {
                Divider::horizontal().show(ui);
            }
            MenuItem::command(command).show(ui);
        }
    });
}

/// The theme and mode, the More popover, the workspace's own controls, then Reset layout and the workspace switch.
pub fn options_bar(ui: &mut Ui, viewer: &mut Viewer) {
    let (modes, themes) = (MODES.entries(), viewer.theme_list.select_entries(&viewer.themes.sessions));
    let document = viewer.shown().clone();
    let (previews, workspaces) = (
        [
            Entry::new(Preview::CanvasApp, "Canvas app"),
            Entry::new(Preview::Components, "Components"),
            Entry::new(Preview::Icons, "Icons"),
            Entry::new(Preview::AppIcons, "App icons"),
        ],
        [Entry::new(Workspace::Components, "Components"), Entry::new(Workspace::Theme, "Theme")],
    );
    let apps: Vec<Entry<Option<craft_theme::AppId>>> = std::iter::once(Entry::new(None, "All apps"))
        .chain(viewer.theme_apps().into_iter().map(|id| Entry::new(Some(id.clone()), id.to_string())))
        .collect();
    let accents = [Entry::new(AccentAxis::Own, "Theme's own"), Entry::new(AccentAxis::Sample, "Sample accent")];
    let scene_modes = SCENE_MODES.map(|mode| Entry::new(mode, scene_mode_label(mode)));
    let has_target = viewer.browser.target_story().is_some();
    let workspace = viewer.workspace;
    let mut more = None;
    let Viewer { env, more_open, variants, preview, scene_mode, workspace: shown, picked_theme, show_edits, themes: theme_workspace, accent, .. } =
        viewer;
    let bar = Bar::new("Appearance", BarKind::Options).trailing(|ui, _| {
        IconButton::command(IconId::new("undo"), GalleryCommands::ResetLayout).show(ui);
        choose(ui, "Workspace", shown, &workspaces);
    });
    // The theme workspace's controls are a second row: both rows fit the narrowest supported window whole.
    let bar = if workspace == Workspace::Theme { bar.rows(NonZeroU8::new(2).expect("two rows")) } else { bar };
    bar.show(ui, |ui, _| {
        let mut common = |ui: &mut Ui| {
            let mut theme = document.clone();
            pick(ui, "Theme", &mut theme, &themes);
            if theme != document {
                *picked_theme = Some(theme);
            }
            choose(ui, "Mode", &mut env.mode, &modes);
            let button = IconButton::new(IconId::new("more")).label("More appearance settings").selected(*more_open).show(ui);
            if button.clicks > 0 {
                *more_open = !*more_open;
            }
            more = Some(button);
            Divider::vertical().show(ui);
        };
        match workspace {
            Workspace::Components => {
                common(ui);
                if let Some(axis) = variants_menu(ui, variants.is_some(), has_target) {
                    *variants = Some(axis);
                }
            }
            Workspace::Theme => {
                Row::new().show(ui, |ui, _| {
                    common(ui);
                    IconButton::command(IconId::new("undo"), EditCommands::Undo).show(ui);
                    IconButton::command(IconId::new("redo"), EditCommands::Redo).show(ui);
                    file_menu(ui);
                });
                Row::new().show(ui, |ui, _| {
                    pick(ui, "Preview", preview, &previews);
                    let mut app = (*theme_workspace.app).clone();
                    pick(ui, "App", &mut app, &apps);
                    if app != *theme_workspace.app {
                        *theme_workspace.app = app;
                    }
                    pick(ui, "Accent", accent, &accents);
                    if *preview == Preview::CanvasApp {
                        Select::new("Shell mode", Bind::bound(&mut *scene_mode), &scene_modes).sizing(Sizing::Content).show(ui);
                    }
                    ToggleButton::new("Show edits in the editor too", Bind::bound(show_edits)).show(ui);
                });
            }
        }
    });
    // The popover is a layer of its own: shown inside the bar it would take the bar's height.
    if let Some(more) = more {
        let mut open = viewer.more_open;
        Popover::new("More appearance settings", Bind::bound(&mut open)).opened_by(&more.response).show(ui, |ui, _| more_form(ui, viewer));
        viewer.more_open = open;
    }
}

fn scene_mode_label(mode: ScreenMode) -> &'static str {
    match mode {
        ScreenMode::Focus => "Focus",
        ScreenMode::Immersive => "Immersive",
        _ => "Standard",
    }
}

//! The App icons sheet, the theme workspace's App icons preview: each app's icon at the sizes an OS shows it, then in
//! its places (a launcher tile, a Dock or taskbar mock, a title bar and the app's brand tile) on a light and a dark
//! wallpaper. It draws in the scope it is shown in, so under the draft's scope it shows what the draft draws.

use crate::app_icons::{REPLACED, SHIPPED};
use crate::subject::SuiteApp;
use craft_theme::app_icons::AppIconSetDef;
use craft_ui::contract::{Gap, Pad, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::{AppIcon, AppIconSize, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbSize;
use craft_ui::runtime::env::Env;
use craft_ui::sections::Section;
use craft_ui::style::{SurfaceKind, TypeRole};
use egui::{Color32, Ui};

/// The sizes an app's icon is listed at, in points: what an OS shows it at, which the sheet exists to show.
const REAL_SIZES: [u16; 6] = [16, 24, 32, 48, 64, 128];

/// The large sizes, listed under a disclosure.
const LARGE_SIZES: [u16; 3] = [256, 512, 1024];

/// The sizes of the icon in its places, in points: a launcher tile, a Dock or taskbar slot, a title bar.
const LAUNCHER_SIZE: u16 = 64;
const DOCK_SIZE: u16 = 48;
const TITLE_BAR_SIZE: u16 = 16;

/// The wallpapers the places stand on. They stand for the OS's, not for a theme, so they are not theme values.
const WALLPAPERS: [(&str, Color32); 2] =
    [("Light wallpaper", Color32::from_rgb(0xdd, 0xe6, 0xf2)), ("Dark wallpaper", Color32::from_rgb(0x1b, 0x20, 0x2b))];

/// The corner radius of a wallpaper card, in points.
const WALLPAPER_RADIUS: u8 = 6;

/// The sheet of the apps' icons: `rows` drawing from the set the scope it is shown in names, whose draft is `set`.
pub(crate) struct AppIconSheet<'a> {
    pub rows: &'a [SuiteApp],
    pub set: Option<&'a AppIconSetDef>,
}

impl AppIconSheet<'_> {
    pub(crate) fn show(self, ui: &mut Ui) {
        Stack::new().fill().scroll(Scroll::vertical()).pad(Pad::Regular).gap(Gap::Section).show(ui, |ui, _| {
            if self.rows.is_empty() {
                Text::new("The host lists no apps").shade(Shade::Faint).show(ui);
            }
            for row in self.rows {
                let mark = if self.set.is_some_and(|set| set.apps.contains_key(&row.id)) { REPLACED } else { SHIPPED };
                Section::fixed(format!("{} ({mark})", row.name)).show(ui, |ui, _| app(ui, row));
            }
        });
    }
}

/// An app's icon as `row` gives it, at `extent`.
fn icon(row: &SuiteApp, extent: AppIconSize) -> AppIcon {
    AppIcon::of(row.name.clone(), row.id.as_str(), row.shipped.clone()).extent(extent)
}

/// One app: its sizes, then its places on each wallpaper.
pub(crate) fn app(ui: &mut Ui, row: &SuiteApp) {
    Row::new().gap(Gap::Section).show(ui, |ui, _| {
        for side in REAL_SIZES {
            icon(row, AppIconSize::Real(side)).show(ui);
        }
    });
    let pad = Env::of(ui).tokens.space.pad.regular;
    for (name, fill) in WALLPAPERS {
        Text::new(name).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        egui::Frame::new().fill(fill).corner_radius(WALLPAPER_RADIUS).inner_margin(egui::Margin::same(pad as i8)).show(ui, |ui| {
            // The card is as wide as the sheet, as a window's title bar fills the window.
            ui.set_min_width(ui.available_width());
            places(ui, row);
        });
    }
    Section::new("Large sizes").initially_open(false).show(ui, |ui, _| {
        for side in LARGE_SIZES {
            icon(row, AppIconSize::Real(side)).show(ui);
        }
    });
}

/// A place's mock under its label.
fn place(ui: &mut Ui, label: &'static str, mut mock: impl FnMut(&mut Ui)) {
    Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
        Text::new(label).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        mock(ui);
    });
}

/// The places an app's icon appears in.
fn places(ui: &mut Ui, row: &SuiteApp) {
    Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
        Row::new().gap(Gap::Section).show(ui, |ui, _| {
            place(ui, "Launcher", |ui| {
                Stack::new().surface(SurfaceKind::Panel).pad(Pad::Tight).show(ui, |ui, _| {
                    icon(row, AppIconSize::Real(LAUNCHER_SIZE)).show(ui);
                    Text::new(row.name.clone()).role(TypeRole::Caption).show(ui);
                });
            });
            // The Dock or taskbar slot, with the dot of a running app.
            place(ui, "Dock", |ui| {
                Stack::new().surface(SurfaceKind::Panel).pad(Pad::Tight).show(ui, |ui, _| {
                    icon(row, AppIconSize::Real(DOCK_SIZE)).show(ui);
                    Text::new("•").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                });
            });
            place(ui, "Brand tile", |ui| {
                Stack::new().surface(SurfaceKind::Brand).pad(Pad::Tight).show(ui, |ui, _| {
                    icon(row, AppIconSize::Thumb(ThumbSize::Large)).show(ui);
                });
            });
        });
        // A window's title bar: a strip as wide as the card, the icon and the name at its start.
        place(ui, "Title bar", |ui| {
            Stack::new().fill_width().surface(SurfaceKind::Floating).pad(Pad::Tight).show(ui, |ui, _| {
                Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                    icon(row, AppIconSize::Real(TITLE_BAR_SIZE)).show(ui);
                    Text::new(row.name.clone()).show(ui);
                });
            });
        });
    });
}

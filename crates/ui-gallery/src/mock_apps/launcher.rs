//! Scene G, the launcher and start page: app tiles with the apps' icons, a recent list, a sign-in area and search, beside
//! the selected app's start page.

use craft_theme::{AppId, Variant};
use craft_theme_editor::SuiteApp;
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, Gap, MemoProps, MemoView, Pad, PlainData, Props as _, Remember as _, Scroll, Show as _, ShowContainer as _, Tracked, bind_tracked,
};
use craft_ui::display::{AppIcon, AppIconSize, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::sections::Section;
use craft_ui::shell::{RecentFile, RecentList, RecentSort, RecentView, StartLayout, StartScreen, Template};
use craft_ui::style::{SurfaceKind, TypeRole};
use craft_ui::text::TextField;
use egui::Ui;
use std::path::PathBuf;

/// The suite's apps a launcher lists beside the ones the host lists; their icons come from the scope's app-icon set.
const SUITE: [(&str, &str); 9] = [
    ("photocraft", "PhotoCraft"),
    ("vectorcraft", "VectorCraft"),
    ("designcraft", "DesignCraft"),
    ("filmcraft", "FilmCraft"),
    ("soundcraft", "SoundCraft"),
    ("wordcraft", "WordCraft"),
    ("gridcraft", "GridCraft"),
    ("pdfcraft", "PdfCraft"),
    ("lightcraft", "LightCraft"),
];

/// The tiles in a row of the launcher.
const TILES_PER_ROW: usize = 3;

/// The time the files' ages count from, in seconds since the Unix epoch.
const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// What the scene remembers between frames.
#[derive(Clone, Debug, Default, PartialEq, PlainData)]
struct Launcher {
    /// The search field's text.
    search: String,
    /// The selected tile's app id; empty selects the first.
    selected: String,
}

/// What the launcher view reads. The apps are keyed by id, name and shipped icon.
#[derive(MemoProps)]
struct LauncherProps<'a> {
    #[memo_props(covered_by = "keys", reason = "keys holds the id, name and icon key of every app")]
    apps: &'a [SuiteApp],
    keys: Vec<AppKey>,
    state: &'a mut Tracked<Launcher>,
}

/// What the start page view reads: the selected app, keyed by id, name and shipped icon.
#[derive(MemoProps)]
struct PageProps<'a> {
    #[memo_props(covered_by = "key", reason = "key holds the id, name and icon key of the app")]
    app: Option<&'a SuiteApp>,
    key: Option<AppKey>,
}

/// An app's id, name and shipped icon key.
type AppKey = (String, String, u64);

fn key_of(app: &SuiteApp) -> AppKey {
    (app.id.as_str().to_owned(), app.name.clone(), app.shipped.as_ref().map_or(0, |art| art.key()))
}

/// Shows the scene in the room `ui` gives it, listing `apps` (the host's) and then the suite's others.
pub fn show(ui: &mut Ui, apps: &[SuiteApp]) {
    let mut rows: Vec<SuiteApp> = apps.to_vec();
    for (id, name) in SUITE {
        if let Ok(id) = AppId::parse(id) {
            if !rows.iter().any(|row| row.id == id) {
                rows.push(SuiteApp::new(id, name, None));
            }
        }
    }
    Stack::new().fill().show(ui, |ui, cx| {
        let state = cx.keep::<Tracked<Launcher>>();
        let selected = selected_in(&rows, state);
        Row::new().fill().gap(Gap::Section).pad(Pad::Regular).show(ui, |ui, _| {
            let page = PageProps { app: selected, key: selected.map(key_of) };
            let props = LauncherProps { apps: &rows, keys: rows.iter().map(key_of).collect(), state };
            let _ = MemoView::new("gallery.scene.launcher.tiles", props, launcher_view).show(ui);
            let _ = MemoView::new("gallery.scene.launcher.page", page, page_view).show(ui);
        });
    });
}

/// The apps the search keeps.
fn shown_in<'a>(apps: &'a [SuiteApp], state: &Launcher) -> Vec<&'a SuiteApp> {
    let needle = state.search.to_lowercase();
    apps.iter().filter(|app| app.name.to_lowercase().contains(&needle)).collect()
}

/// The selected app: the chosen one when the search keeps it, else the first the search keeps.
fn selected_in<'a>(apps: &'a [SuiteApp], state: &Launcher) -> Option<&'a SuiteApp> {
    let shown = shown_in(apps, state);
    shown.iter().find(|app| app.id.as_str() == state.selected).or(shown.first()).copied()
}

fn launcher_view(props: &mut LauncherProps<'_>, ui: &mut Ui) {
    let LauncherProps { apps, state, .. } = props;
    let shown = shown_in(apps, state);
    let selected = selected_in(apps, state);
    launcher(ui, state, &shown, selected);
}

fn page_view(props: &mut PageProps<'_>, ui: &mut Ui) {
    start_page(ui, props.app);
}

/// The launcher window: search and sign-in, the app tiles, the recent files.
fn launcher(ui: &mut Ui, state: &mut Tracked<Launcher>, shown: &[&SuiteApp], selected: Option<&SuiteApp>) {
    Stack::new().surface(SurfaceKind::Panel).pad(Pad::Regular).gap(Gap::Section).show(ui, |ui, _| {
        Row::new().gap(Gap::Section).show(ui, |ui, _| {
            let search = bind_tracked!(state => search);
            TextField::search("Search apps", search).placeholder("Search apps").show(ui);
            Button::new("Sign in").variant(Variant::GHOST).id_salt("sign-in").show(ui);
        });
        Section::fixed("Apps").show(ui, |ui, _| {
            Stack::new().gap(Gap::Section).show(ui, |ui, _| {
                for line in shown.chunks(TILES_PER_ROW) {
                    Row::new().gap(Gap::Section).show(ui, |ui, _| {
                        for app in line {
                            tile(ui, state, app, selected.is_some_and(|picked| picked.id == app.id));
                        }
                    });
                }
            });
        });
        Section::fixed("Recent").show(ui, |ui, _| {
            let files = files();
            let _ = RecentList::new(&files).max_recent(5).now(Some(NOW)).show(ui);
        });
    });
}

/// One app's tile: its icon, its name as the button that selects it, and what the launcher offers for it.
fn tile(ui: &mut Ui, state: &mut Tracked<Launcher>, app: &SuiteApp, picked: bool) {
    let id = app.id.as_str();
    Stack::new().surface(if picked { SurfaceKind::Floating } else { SurfaceKind::Panel }).pad(Pad::Tight).gap(Gap::Tight).show(ui, |ui, _| {
        AppIcon::of(app.name.clone(), id, app.shipped.clone()).extent(AppIconSize::Real(64)).show(ui);
        let variant = if picked { Variant::SECONDARY } else { Variant::GHOST };
        if Button::new(app.name.clone()).variant(variant).id_salt(id).show(ui).clicks > 0 {
            state.edit(|state| state.selected = id.to_owned());
        }
        let offer = match SUITE.iter().position(|(suite, _)| *suite == id) {
            Some(2) => "Update",
            Some(5..) => "Install",
            _ => "Open",
        };
        Text::new(offer).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    });
}

/// The selected app's start page, after Adobe's home screens: greeting, templates, recent files.
fn start_page(ui: &mut Ui, selected: Option<&SuiteApp>) {
    Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
        let Some(app) = selected else {
            Text::new("No app matches the search").shade(Shade::Faint).show(ui);
            return;
        };
        Row::new().gap(Gap::Section).show(ui, |ui, _| {
            AppIcon::of(app.name.clone(), app.id.as_str(), app.shipped.clone()).extent(AppIconSize::Real(32)).show(ui);
            Text::new(app.name.clone()).role(TypeRole::Title).show(ui);
        });
        // The grid or list choice and the sort last one run of the view.
        let (mut view, mut sort) = (RecentView::default(), RecentSort::default());
        let (view, sort) = (Bind::bound(&mut view), Bind::bound(&mut sort));
        let (files, templates) = (files(), templates());
        let _ = StartScreen::new(view, sort, &files)
            .templates(&templates)
            .now(NOW)
            .layout(StartLayout::Greeting)
            .title("Good afternoon")
            .more_templates("More templates")
            .show(ui);
    });
}

fn files() -> Vec<RecentFile> {
    let file = |name: &str, folder: &str, days: i64| {
        RecentFile::new(PathBuf::from(folder).join(name), name).opened(NOW - days * DAY).created(NOW - (days + 30) * DAY)
    };
    vec![
        file("Poster 2.fig", "/home/ana/Work", 0),
        file("Brochure.fig", "/home/ana/Print", 2),
        file("Cover.fig", "/home/ana/Print", 5),
        file("Notes.fig", "/home/ana/Notes", 9),
        file("Logo.fig", "/home/ana/Work", 30),
    ]
}

fn templates() -> Vec<Template> {
    vec![Template::new("a4", "A4", "210 × 297 mm"), Template::new("hd", "Full HD", "1920 × 1080 px"), Template::new("sq", "Square", "1080 × 1080 px")]
}

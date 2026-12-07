//! The viewer's own logic: default and saved layouts, and the crates that register components.

use craft_ui::contract::Level;
use craft_ui::testing::trial;
use craft_ui_gallery::viewer::{
    Catalog, ComponentInfo, GallerySettings, PanelId, TabName, ViewCommands, Viewer, Workspace, default_for, load_layout, open_tabs, save_layout,
};

const COMPONENTS: [PanelId; 6] = [PanelId::Components, PanelId::Stories, PanelId::Properties, PanelId::Inspect, PanelId::Overview, PanelId::Roles];
const THEME: [PanelId; 8] =
    [PanelId::Preview, PanelId::Basics, PanelId::Roles, PanelId::Icons, PanelId::AppIcons, PanelId::Inspector, PanelId::Problems, PanelId::Changes];
const DEVELOPER: [PanelId; 4] = [PanelId::Preview, PanelId::Roles, PanelId::Inspector, PanelId::AppSizes];

/// Regression: a workspace's default layout that held another workspace's panel, or lost one of its own, opened the
/// gallery with a missing or foreign panel.
#[trial]
fn each_default_layout_is_valid_and_holds_exactly_its_workspaces_panels() {
    for (workspace, panels) in [(Workspace::Components, &COMPONENTS[..]), (Workspace::Theme, &THEME[..]), (Workspace::Developer, &DEVELOPER[..])] {
        let layout = default_for(workspace);
        assert_eq!(layout.validate(), Ok(()));
        for panel in COMPONENTS.iter().chain(&THEME).chain(&DEVELOPER) {
            assert_eq!(layout.layout().contains(panel), panels.contains(panel), "{workspace:?} {panel:?}");
        }
    }
}

/// A saved layout keeps its component tabs by name across a save and a load; a tab the catalog does not list, and a
/// default panel the save lacks, come back as the catalog and the default have them.
#[trial]
fn a_saved_layout_round_trips_its_component_tabs_by_name() {
    const LINK: &str = "craft_ui::buttons::link::Link";
    let catalog = Catalog::listing(vec![ComponentInfo::new(LINK, Level::Controls, "Link", &[])]);
    let open = |names: &[&str]| {
        let mut dock = default_for(Workspace::Components);
        for name in names {
            let _ = dock.set_visible(PanelId::component(name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
        }
        dock
    };
    let mut saved = open(&[LINK, "gone::Removed"]);
    let _ = saved.set_visible(PanelId::Stories, false, None, false, |_| craft_behavior::dock::Permissions::ALL);
    let loaded = load_layout(&save_layout(&saved), Workspace::Components, &catalog);
    assert_eq!(loaded, open(&[LINK]));
    assert_eq!(open_tabs(&loaded), [TabName::from(LINK)]);
    let unreadable = load_layout("{\"layout\":", Workspace::Theme, &catalog);
    assert_eq!(unreadable, default_for(Workspace::Theme));
}

/// A crate with no registrations here was linked out, which in a release web build loses its stories.
#[trial]
fn every_linked_crate_registers() {
    let (counts, stories) = craft_ui_gallery::linked_counts();
    assert!(stories > 0);
    let empty: Vec<_> = counts.iter().filter(|(_, count)| *count == 0).collect();
    assert!(empty.is_empty(), "no registrations from {empty:?}");
}

/// The Overview stays docked and open; a component tab beside it still floats and closes.
#[trial]
fn the_overview_is_pinned_and_a_component_tab_is_not() {
    use craft_behavior::dock::{Action, DockPlacement};
    let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(300.0, 200.0));
    let tab = PanelId::component("craft_ui::buttons::link::Link");
    let mut dock = default_for(Workspace::Components);
    let _ = dock.set_visible(tab.clone(), true, Some(PanelId::Overview), false, |panel| panel.permissions());
    assert!(dock.layout().contains(&tab), "the component tab opens beside the Overview");
    let refused = [
        Action::float(PanelId::Overview, rect),
        Action::close(PanelId::Overview),
        Action::move_beside(PanelId::Overview, PanelId::Properties, DockPlacement::tab(None)),
    ];
    for action in refused {
        let mut tried = dock.clone();
        assert!(tried.apply(action.clone(), false, |panel| panel.permissions()).is_err(), "refused: {action:?}");
    }
    let mut floated = dock.clone();
    assert!(floated.apply(Action::float(tab.clone(), rect), false, |panel| panel.permissions()).is_ok(), "the component tab floats");
    assert!(dock.apply(Action::close(tab.clone()), false, |panel| panel.permissions()).is_ok(), "the component tab closes");
}

/// The toggle that shows edits in the editor's own chrome is saved, and a file without it reads as off.
#[trial]
fn show_edits_is_saved_and_defaults_off() {
    let mut settings = GallerySettings::default();
    settings.show_edits = true;
    let viewer = Viewer::new(Catalog::linked(), &settings);
    assert!(viewer.show_edits);
    assert!(GallerySettings::of(&viewer).show_edits);
    assert!(!Viewer::new(Catalog::linked(), &GallerySettings::default()).show_edits);
}

/// The Preview's tabs come back from the settings in their order, theme files and themes alike, with the shown document
/// among them, and are saved as they came.
#[trial]
fn the_open_documents_survive_a_restore_from_settings() {
    use craft_theme::ThemeId;
    use craft_theme_editor::SessionKey;
    let file = std::env::temp_dir().join("ember.json");
    let mut settings = GallerySettings::default();
    settings.open = vec![file.to_string_lossy().into_owned(), "mine".to_owned()];
    let viewer = Viewer::new(Catalog::linked(), &settings);
    let default = SessionKey::Theme(ThemeId::suite_default());
    let expected = [SessionKey::File(std::sync::Arc::from(file.as_path())), SessionKey::Theme(ThemeId::parse("mine").unwrap()), default.clone()];
    assert_eq!(viewer.open_documents(), expected, "the saved tabs, then the shown document");
    let saved = GallerySettings::of(&viewer);
    assert_eq!(Viewer::new(Catalog::linked(), &saved).open_documents(), expected, "a second restore gives the same tabs");
    assert_eq!(Viewer::new(Catalog::linked(), &GallerySettings::default()).open_documents(), [default], "a fresh window has one tab");
}

/// Showing a document gives it a tab after the others and leaves the tabs as they are when it has one; closing the
/// shown tab names the tab after it, else the one before, else the default theme; closing another names none.
#[trial]
fn shown_documents_get_tabs_and_a_closed_shown_tab_names_its_neighbour() {
    use craft_theme::ThemeId;
    use craft_theme_editor::{RootTheme, SessionKey};
    let mut viewer = Viewer::new(Catalog::linked(), &GallerySettings::default());
    let default = ThemeId::suite_default();
    let ids: Vec<ThemeId> = craft_theme::builtins().iter().map(|theme| theme.id.clone()).filter(|id| *id != default).take(2).collect();
    let [a, b] = [&ids[0], &ids[1]].map(|id| SessionKey::Theme(id.clone()));
    let show = |viewer: &mut Viewer, key: &SessionKey| {
        let SessionKey::Theme(id) = key else { unreachable!() };
        viewer.show(key.clone(), RootTheme::Builtin(id.clone()));
    };
    let first = SessionKey::Theme(default);
    show(&mut viewer, &a);
    show(&mut viewer, &b);
    assert_eq!(viewer.open_documents(), [first.clone(), a.clone(), b.clone()], "each shown document gets a tab, in order");
    show(&mut viewer, &a);
    assert_eq!((viewer.shown(), viewer.env.theme_id()), (&a, &ids[0]), "a tab's document shows at the root");
    assert_eq!(viewer.open_documents().len(), 3, "showing a document with a tab adds none");
    assert_eq!(viewer.close_tab(&first), None, "closing a tab that is not shown changes nothing shown");
    assert_eq!(viewer.close_tab(&a), Some(b.clone()), "the shown tab's neighbour after it");
    show(&mut viewer, &b);
    show(&mut viewer, &a);
    assert_eq!(viewer.close_tab(&a), Some(b.clone()), "else the one before it");
    show(&mut viewer, &b);
    assert_eq!(viewer.close_tab(&b), Some(first), "the last tab gives way to the default theme");
    assert!(viewer.open_documents().is_empty());
}

/// A fresh settings file opens the theme workspace; a saved choice of the components workspace stays.
#[trial]
fn a_fresh_viewer_opens_in_the_theme_workspace_and_a_saved_choice_stays() {
    assert_eq!(Viewer::new(Catalog::linked(), &GallerySettings::default()).workspace, Workspace::Theme);
    let mut saved = GallerySettings::default();
    saved.workspace = "components".to_owned();
    assert_eq!(Viewer::new(Catalog::linked(), &saved).workspace, Workspace::Components);
}

/// Preview Current Theme in ThemeCraft toggles `show_edits`; a built-in theme is read-only, so the root keeps the saved
/// theme either way.
#[trial]
fn preview_in_editor_toggles_show_edits_and_leaves_a_builtin_theme_alone() {
    let mut viewer = Viewer::new(Catalog::linked(), &GallerySettings::default());
    let _ = viewer.open_session();
    assert!(viewer.run_menu(&ViewCommands::PreviewInEditor.into()));
    assert!(viewer.show_edits, "the command turns it on");
    assert!(!viewer.sync_root(), "a built-in theme puts no draft at the root");
    assert!(viewer.run_menu(&ViewCommands::PreviewInEditor.into()));
    assert!(!viewer.show_edits, "and off again");
}

/// The settings kept under the former app id are imported when ThemeCraft has none, and only then.
#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn settings_of_the_former_app_id_are_imported_once() {
    use craft_settings::Probe;
    use craft_ui_gallery::chrome::Persisted;
    let tmp = tempfile::tempdir().expect("temp dir");
    let (base, own) = (tmp.path().join("config"), tmp.path().join("own"));
    let former = base.join("craft-ui-gallery");
    std::fs::create_dir_all(&former).expect("former folder");
    std::fs::write(former.join("config.toml"), "schema_version = 2\nworkspace = \"components\"\nfilter = \"slider\"\n").expect("former file");
    let probe = || {
        let own = own.clone();
        Probe {
            env: Box::new(move |name| (name == "THEMECRAFT_CONFIG_DIR").then(|| own.clone().into_os_string())),
            exe_dir: None,
            platform_config_dir: Some(base.clone()),
        }
    };
    let mut first = Persisted::open_in(probe());
    assert_eq!(first.get().filter, "slider");
    first.save();
    assert!(own.join("config.toml").exists(), "the import is saved under the new id");
    std::fs::write(former.join("config.toml"), "schema_version = 2\nfilter = \"other\"\n").expect("former file changed");
    assert_eq!(Persisted::open_in(probe()).get().filter, "slider", "a second start reads its own file, not the former one");
}

/// The Window menu's items follow the front tab: a panel behind another shows when asked, closes while it is the front
/// tab, and comes back; the item is checked while the panel is in front.
#[trial]
fn window_menu_items_show_and_close_their_panels() {
    use craft_ui::runtime::commands::CommandStates;
    use craft_ui_gallery::viewer::PanelCommands;
    let mut viewer = Viewer::new(Catalog::linked(), &GallerySettings::default());
    let checked = |viewer: &Viewer| {
        let mut states = CommandStates::default();
        viewer.menu_states(&mut states);
        states.get(&PanelCommands::Changes.into()).and_then(|state| state.is_checked())
    };
    assert_eq!(checked(&viewer), Some(false), "Changes sits behind Issues");
    viewer.toggle_panel(PanelId::Changes);
    assert_eq!(checked(&viewer), Some(true), "the item brings it to the front");
    viewer.toggle_panel(PanelId::Changes);
    assert!(!viewer.theme_dock.layout().contains(&PanelId::Changes), "a second use closes it");
    viewer.toggle_panel(PanelId::Changes);
    assert_eq!(checked(&viewer), Some(true), "and Window brings it back");
}

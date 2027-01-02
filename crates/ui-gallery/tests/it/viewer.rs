//! The viewer's own logic: default and saved layouts, and the crates that register components.

use craft_ui::contract::Level;
use craft_ui::testing::trial;
use craft_ui_gallery::viewer::{Catalog, ComponentInfo, PanelId, TabName, default_layout, load_layout, open_tabs, save_layout};

const PANELS: [PanelId; 5] = [PanelId::Components, PanelId::Stories, PanelId::Properties, PanelId::Inspect, PanelId::Overview];

/// Regression: a default layout that lost one of its panels opened the gallery with a missing panel.
#[trial]
fn the_default_layout_is_valid_and_holds_every_panel() {
    let layout = default_layout();
    assert_eq!(layout.validate(), Ok(()));
    for panel in &PANELS {
        assert!(layout.layout().contains(panel), "{panel:?}");
    }
}

/// A saved layout keeps its component tabs by name across a save and a load; a tab the catalog does not list, and a
/// default panel the save lacks, come back as the catalog and the default have them.
#[trial]
fn a_saved_layout_round_trips_its_component_tabs_by_name() {
    const LINK: &str = "craft_ui::buttons::link::Link";
    let catalog = Catalog::listing(vec![ComponentInfo::new(LINK, Level::Controls, "Link", &[])]);
    let open = |names: &[&str]| {
        let mut dock = default_layout();
        for name in names {
            let _ = dock.set_visible(PanelId::component(name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
        }
        dock
    };
    let mut saved = open(&[LINK, "gone::Removed"]);
    let _ = saved.set_visible(PanelId::Stories, false, None, false, |_| craft_behavior::dock::Permissions::ALL);
    let loaded = load_layout(&save_layout(&saved), &catalog);
    assert_eq!(loaded, open(&[LINK]));
    assert_eq!(open_tabs(&loaded), [TabName::from(LINK)]);
    let unreadable = load_layout("{\"layout\":", &catalog);
    assert_eq!(unreadable, default_layout());
}

/// A setting that another program writes with the wrong type while the gallery is open is reset by the next save, and
/// the status bar says so.
#[trial]
fn a_setting_reset_by_a_save_is_noted() {
    use craft_settings::{Location, OpenOptions, SettingsStore, testing::MemoryFiles};
    use craft_ui_gallery::chrome::Persisted;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let files = Arc::new(MemoryFiles::new());
    let options = OpenOptions::new(Location::Dir("/m".into())).files(files.clone());
    let (store, report) = SettingsStore::open_with(options);
    let mut persisted = Persisted::new(store, &report);
    assert_eq!(persisted.notes(), Vec::<String>::new());

    files.put_bytes("/m/config.toml", "schema_version = 2\ntheme = 7\n");
    let mut settings = persisted.get().clone();
    settings.filter = "button".to_owned();
    assert!(persisted.set(settings));
    let (_, merged) = persisted.tick(Instant::now() + Duration::from_secs(1));
    assert_eq!(persisted.notes(), [RESET_NOTE]);
    assert_eq!(merged, None, "the default is what the gallery already showed");
    assert_eq!(persisted.get().filter, "button");
}

const RESET_NOTE: &str = "1 setting was reset to its default";

/// A command delivered before the close pass must be part of the save that merges outside edits.
#[trial]
fn reset_layout_survives_a_close_that_repairs_settings() {
    use craft_behavior::dock::Action;
    use craft_settings::{Location, OpenOptions, SettingsStore, document, testing::MemoryFiles};
    use craft_ui::runtime::{
        commands::{FirePhase, FireSource, Fired},
        frame::FrameOutput,
    };
    use craft_ui::shell::{app::ShellApp as _, embed::CloseDecision};
    use craft_ui_gallery::chrome::{Gallery, Persisted};
    use craft_ui_gallery::viewer::{GalleryCommands, GallerySettings, Viewer};
    use std::sync::Arc;

    let files = Arc::new(MemoryFiles::new());
    let path = std::path::Path::new("/m/config.toml");
    let open = || SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Dir("/m".into())).files(files.clone()));
    let catalog = || Catalog::listing(Vec::new());
    let (mut store, report) = open();
    let mut layout = default_layout();
    let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(300.0, 200.0));
    layout.apply(Action::float(PanelId::Stories, rect), false, |panel| panel.permissions()).unwrap();
    let mut saved = GallerySettings::of(&Viewer::new(catalog(), store.get()));
    saved.dock = save_layout(&layout);
    saved.filter = "button".to_owned();
    assert!(store.set(saved));
    store.flush().unwrap();
    assert!(store.update(|settings| settings.mode = "dark".to_owned()));
    let mut gallery = Gallery::new(catalog(), Persisted::new(store, &report));

    let mut outside = document::parse(&files.text(path).unwrap()).unwrap();
    let edit = document::parse("theme = 7\nfilter = \"slider\"\n").unwrap();
    for (key, item) in edit.iter() {
        outside[key] = item.clone();
    }
    files.put_bytes(path, outside.to_string());

    let mut output = FrameOutput::default();
    output.fired.push(Fired::new(GalleryCommands::ResetLayout.into(), FireSource::Pointer, FirePhase::Press, 0.0));
    gallery.output(output);
    assert_eq!(gallery.close_requested(), CloseDecision::Hold);

    let (reopened, report) = open();
    assert!(report.section_errors.is_empty(), "{report:?}");
    assert_eq!(reopened.get().filter, "slider");
    assert_eq!(load_layout(&reopened.get().dock, &catalog()), default_layout());
}

/// The gallery stays open once for a reset setting that it has not shown yet, whichever load or save reset it. A reset
/// that it has shown does not hold the close.
#[trial]
fn a_setting_reset_as_the_gallery_closes_is_shown_first() {
    use craft_settings::{Location, OpenOptions, SettingsStore, testing::MemoryFiles};
    use craft_ui::shell::{app::ShellApp as _, embed::CloseDecision};
    use craft_ui::testing::Fixture;
    use craft_ui_gallery::chrome::{Gallery, Persisted};
    use craft_ui_gallery::viewer::GallerySettings;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const GOOD: &str = "schema_version = 2\n";
    const WRONG: &str = "schema_version = 2\ntheme = 7\n";
    // The file at the start, whether a tick saves before the close, whether a pass shows the note, and the first answer.
    let cases = [
        ("the save on closing", GOOD, false, false, CloseDecision::Hold),
        ("a tick just before the close", GOOD, true, false, CloseDecision::Hold),
        ("opening the settings", WRONG, false, false, CloseDecision::Hold),
        ("a tick whose note was shown", GOOD, true, true, CloseDecision::Close),
    ];
    for (reset_by, start, ticked, shown, first) in cases {
        let files = Arc::new(MemoryFiles::new());
        let path = std::path::Path::new("/m/config.toml");
        files.put_bytes(path, start);
        let options = OpenOptions::new(Location::Dir("/m".into())).files(files.clone());
        let (mut store, report) = SettingsStore::<GallerySettings>::open_with(options);
        assert!(store.update(|settings| settings.filter = "button".to_owned()), "{reset_by}");
        let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::listing(Vec::new()), Persisted::new(store, &report))));
        files.put_bytes(path, WRONG);
        if ticked {
            gallery.borrow_mut().tick(Instant::now() + Duration::from_secs(1));
        }
        assert_eq!(files.text(path).unwrap().contains("theme = 7"), !ticked, "{reset_by}");
        if shown {
            let shown = Rc::clone(&gallery);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().ui(ui));
            fixture.room(egui::Vec2::new(1400.0, 900.0)).settle();
        }
        assert_eq!(gallery.borrow_mut().close_requested(), first, "{reset_by}");
        assert_eq!(gallery.borrow_mut().close_requested(), CloseDecision::Close, "{reset_by}");
    }
}

/// An input pass while the close is held must see the settings that the close just merged.
#[trial]
fn input_after_a_held_close_keeps_the_outside_filter() {
    use craft_settings::{Location, OpenOptions, SettingsStore, testing::MemoryFiles};
    use craft_ui::shell::{app::ShellApp as _, embed::CloseDecision};
    use craft_ui::testing::Fixture;
    use craft_ui_gallery::chrome::{Gallery, Persisted};
    use craft_ui_gallery::viewer::GallerySettings;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    let files = Arc::new(MemoryFiles::new());
    let open = || SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Dir("/m".into())).files(files.clone()));
    files.put_bytes("/m/config.toml", "schema_version = 2\nfilter = \"button\"\n");
    let (mut store, report) = open();
    assert!(store.update(|settings| settings.mode = "dark".to_owned()));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::listing(Vec::new()), Persisted::new(store, &report))));
    files.put_bytes("/m/config.toml", "schema_version = 2\ntheme = 7\nfilter = \"slider\"\n");
    assert_eq!(gallery.borrow_mut().close_requested(), CloseDecision::Hold);

    let shown = Rc::clone(&gallery);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().ui(ui));
    fixture.room(egui::Vec2::new(1400.0, 900.0)).key(egui::Key::F9, egui::Modifiers::NONE);
    assert_eq!(gallery.borrow_mut().close_requested(), CloseDecision::Close);

    let (reopened, _) = open();
    assert_eq!(reopened.get().filter, "slider");
    assert_eq!(reopened.get().mode, "dark");
}

/// A start and a later save that each reset a setting show a toast each, though the two read the same.
#[trial]
fn each_reset_of_a_setting_shows_its_own_toast() {
    use craft_settings::{Location, OpenOptions, SettingsStore, testing::MemoryFiles};
    use craft_ui::runtime::{env::WindowKey, toast};
    use craft_ui::shell::app::ShellApp as _;
    use craft_ui::testing::Fixture;
    use craft_ui_gallery::chrome::{Gallery, Persisted};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let files = Arc::new(MemoryFiles::new());
    files.put_bytes("/m/config.toml", "schema_version = 2\ntheme = 7\n");
    let (store, report) = SettingsStore::open_with(OpenOptions::new(Location::Dir("/m".into())).files(files.clone()));
    let mut gallery = Gallery::new(Catalog::listing(Vec::new()), Persisted::new(store, &report));
    // The repaired file is due at once, and that save finds another wrong value.
    files.put_bytes("/m/config.toml", "schema_version = 2\nmode = 7\n");
    gallery.tick(Instant::now() + Duration::from_secs(1));
    let mut fixture = Fixture::new(move |ui| gallery.ui(ui));
    fixture.room(egui::Vec2::new(1400.0, 900.0)).settle();
    let cards = toast::cards(fixture.ctx(), &WindowKey::main());
    let messages: Vec<_> = cards.iter().map(|card| card.toast.message.as_str()).collect();
    assert_eq!(messages, [RESET_NOTE, RESET_NOTE]);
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
    let mut dock = default_layout();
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

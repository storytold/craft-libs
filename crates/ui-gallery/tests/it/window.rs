//! The theme workspaces' window: no options bar in the Theme workspace (the Gallery and Developer workspaces keep
//! theirs), and a status item opens the panel it counts.

use craft_behavior::dock::PanelState;
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme_store::SuiteClient;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, app_fixture, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted, document_items, workspace_switch};
use craft_ui_gallery::viewer::{Catalog, GallerySettings, PanelId, Viewer, Workspace};
use std::cell::RefCell;
use std::rc::Rc;

/// The gallery in `workspace` over the built-in theme, at 1400x900.
fn shown(workspace: &str) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = workspace.to_owned();
    store.set(settings);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), SuiteClient::memory())));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    (gallery, fixture)
}

/// The Theme workspace has no options bar, the Developer workspace has the one with the preview's controls, and the
/// Gallery workspace keeps its own.
#[trial]
fn only_the_theme_workspace_has_no_options_bar() {
    for (workspace, bar) in [("theme", false), ("developer", true), ("components", true)] {
        let (_gallery, fixture) = shown(workspace);
        assert_eq!(fixture.by_label("More appearance settings").is_some(), bar, "{workspace}");
    }
}

/// A click on the status bar's changes item brings the Changes panel to the front, and the issues item brings Issues
/// back.
#[trial]
fn a_status_item_opens_its_panel() {
    let (gallery, mut fixture) = shown("theme");
    let state = |gallery: &Rc<RefCell<Gallery>>, panel: PanelId| gallery.borrow().viewer().theme_dock.layout().panel_state(&panel);
    assert_eq!(state(&gallery, PanelId::Problems), PanelState::Front);
    // The status bar's first two buttons are the counts: changes, then issues.
    let counts = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| tree.name_of(button.node).is_some_and(|name| name.parse::<u32>().is_ok()))
            .collect::<Vec<_>>()
    };
    let items = counts(&fixture);
    fixture.click(&items[0]).settle();
    assert_eq!(state(&gallery, PanelId::Changes), PanelState::Front);
    let issues = counts(&fixture).remove(1);
    fixture.click(&issues).settle();
    assert_eq!(state(&gallery, PanelId::Problems), PanelState::Front);
}

/// The status bar leads with the document's name and kind, then the theme it is based on; the base item opens the Library.
#[trial]
fn the_status_bar_leads_with_the_document_and_its_base() {
    let mut fixture = Fixture::new(|ui| {
        document_items(ui, "Studio Ember", "copy", Some("ArtCraft"));
    });
    fixture.room(egui::vec2(600.0, 60.0)).settle();
    let tree = fixture.tree();
    let names: Vec<String> = fixture.by_role(Role::BUTTON).into_iter().filter_map(|button| tree.name_of(button.node).map(str::to_owned)).collect();
    assert_eq!(names, ["Studio Ember \u{b7} copy", "based on ArtCraft"]);
}

/// The Theme | Gallery switch at the end of the title bar sets the workspace View › Workspace sets, and shows the
/// workspace the viewer is in.
#[trial]
fn the_title_bar_switch_changes_the_workspace() {
    let viewer = Rc::new(RefCell::new(Viewer::new(Catalog::linked(), &GallerySettings::default())));
    let shown = Rc::clone(&viewer);
    let mut fixture = Fixture::new(move |ui| workspace_switch(ui, &mut shown.borrow_mut()));
    fixture.room(egui::vec2(400.0, 60.0)).settle();
    let segment = |fixture: &mut Fixture, name: &str| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::RADIO_BUTTON)
            .into_iter()
            .find(|segment| tree.name_of(segment.node) == Some(name))
            .unwrap_or_else(|| panic!("the {name} segment"))
    };
    let gallery = segment(&mut fixture, "Gallery");
    fixture.click(&gallery).settle();
    assert_eq!(viewer.borrow().workspace, Workspace::Components);
    let theme = segment(&mut fixture, "Theme");
    fixture.click(&theme).settle();
    assert_eq!(viewer.borrow().workspace, Workspace::Theme);
}

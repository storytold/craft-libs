//! Scene D (module and browse): its main parts show, a click selects a photo, and an idle frame runs no memoized view.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings, Preview};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The gallery in the theme workspace showing the Browse scene.
fn shown() -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    saved.workspace = "theme".to_owned();
    saved.preview = "browse".to_owned();
    store.set(saved);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory())));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(Vec2::new(1600.0, 1000.0)).settle().idle(3);
    (gallery, fixture)
}

/// The memoized views the last frame ran.
fn ran(fixture: &Fixture) -> Vec<String> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name.to_owned()).collect()
}

/// The module picker, the folders, the grid, the filmstrip, the sliders and the histogram show.
#[trial]
fn the_browse_scene_shows_its_parts() {
    let (gallery, fixture) = shown();
    assert_eq!(gallery.borrow().viewer().preview, Preview::Browse);
    let names: Vec<String> =
        fixture.by_role(Role::BUTTON).into_iter().filter_map(|node| fixture.tree().name_of(node.node).map(str::to_owned)).collect();
    for module in ["Library", "Develop", "Slideshow"] {
        assert!(fixture.by_label(module).is_some(), "the {module} module");
    }
    assert!(names.iter().any(|name| name.starts_with("Import")), "the Import button: {names:?}");
    assert!(fixture.by_label("Library").is_some() && fixture.by_label("Filmstrip").is_some(), "the grid and the filmstrip");
    assert!(fixture.by_label("Exposure").is_some(), "the Exposure slider");
    assert!(fixture.by_label("Histogram").is_some(), "the Histogram section");
}

/// Clicking a photo selects it.
#[trial]
fn a_click_selects_a_photo() {
    let (_gallery, mut fixture) = shown();
    let selected = |fixture: &Fixture| {
        fixture
            .by_role(Role::LIST_ITEM)
            .into_iter()
            .filter(|item| fixture.tree().selected_of(item.node) == Some(true))
            .filter_map(|item| fixture.tree().name_of(item.node).map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let before = selected(&fixture);
    let target = fixture
        .by_role(Role::LIST_ITEM)
        .into_iter()
        .find(|item| {
            fixture.tree().selected_of(item.node) == Some(false) && fixture.tree().name_of(item.node).is_some_and(|name| name.starts_with("IMG_"))
        })
        .expect("an unselected photo");
    let name = fixture.tree().name_of(target.node).map(str::to_owned).expect("its name");
    fixture.click(&target).settle();
    let after = selected(&fixture);
    assert!(after.iter().any(|picked| picked.starts_with(&name)), "{name} is selected: {after:?} (before {before:?})");
}

/// An idle frame runs no memoized view.
#[trial]
fn an_idle_frame_of_the_browse_scene_runs_no_memo_view() {
    let (_gallery, mut fixture) = shown();
    for _ in 0..64 {
        fixture.idle(1);
        if ran(&fixture).is_empty() && !fixture.repaint_requested() {
            break;
        }
    }
    fixture.idle(3);
    let runs = ran(&fixture);
    assert!(runs.is_empty(), "an idle frame of the Browse scene ran {runs:?}");
}

/// The develop column's sections scroll above the footer: scrolled to its end, the last field stands over the Sync button.
#[trial]
fn the_develop_sections_scroll_above_the_footer() {
    let (_, mut fixture) = shown();
    let sync = fixture.by_label("Sync").expect("the footer's Sync button");
    let over = fixture.by_label("Exposure").expect("a slider of the column").center();
    fixture.frame(vec![egui::Event::PointerMoved(over)]).frame(vec![craft_ui::testing::pointer::wheel(-5000.0)]).settle();
    let camera = fixture.by_label("Camera").expect("the last field");
    assert!(camera.rect.bottom() <= sync.rect.top(), "Camera {:?} is under Sync {:?}", camera.rect, sync.rect);
}

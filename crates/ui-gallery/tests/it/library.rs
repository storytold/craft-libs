//! The Theme select's library: themes of the suite folder listed, opened and followed.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::ThemeId;
use craft_theme_editor::SessionKey;
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::{MemoRun, app_fixture, last_frame_derived_builds, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

fn theme_json(id: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}","x_note":"kept","variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

fn store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

/// A gallery over `dir` whose saved theme is `theme`. The watch reads the folder once, when it opens.
fn gallery(dir: &Path, theme: &str) -> Gallery {
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.theme = theme.to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store(dir), || {}));
    Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)
}

/// Runs the passes that take the suite's answers: opening a library theme asks for its file, and the answer is the
/// next snapshot.
fn settle(gallery: &mut Gallery) {
    let ctx = egui::Context::default();
    for _ in 0..4 {
        gallery.logic(&ctx);
    }
}

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// A library theme saved as the gallery's theme is chosen again, and opened for editing, once the library is listed.
#[trial]
fn a_saved_library_theme_is_chosen_again_once_the_library_is_listed() {
    let tmp = tempfile::tempdir().unwrap();
    store(tmp.path()).import(theme_json("mine").as_bytes(), false).unwrap();
    let mut gallery = gallery(tmp.path(), "mine");
    settle(&mut gallery);
    let viewer = gallery.viewer();
    assert_eq!(viewer.env.theme_id(), &id("mine"));
    assert!(viewer.wanted_theme.is_none());
    let session = viewer.themes.sessions.get(&id("mine")).expect("the theme is open");
    assert!(!session.is_read_only() && session.stamp().is_some());
    assert!(session.draft_file().unwrap().contains("x_note"), "the file's unknown key is kept");
}

/// A saved library theme the folder does not have falls back to the default.
#[trial]
fn a_saved_library_theme_that_is_missing_falls_back_to_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let mut gallery = gallery(tmp.path(), "gone");
    settle(&mut gallery);
    assert_eq!(gallery.viewer().env.theme_id(), &ThemeId::suite_default());
    assert!(gallery.viewer().wanted_theme.is_none());
}

/// Passes with no new snapshot leave the theme list as it was.
#[trial]
fn the_list_changes_only_with_the_library() {
    let tmp = tempfile::tempdir().unwrap();
    store(tmp.path()).import(theme_json("first").as_bytes(), false).unwrap();
    let mut gallery = gallery(tmp.path(), "");
    settle(&mut gallery);
    assert!(gallery.viewer().theme_list.get(&id("first")).is_some());
    let before = gallery.viewer().theme_list.revision();
    settle(&mut gallery);
    assert_eq!(gallery.viewer().theme_list.revision(), before, "no snapshot, no rebuild");
}

/// A gallery over `dir` whose settings name the theme file at `path` as the shown document.
fn gallery_with_file(dir: &Path, path: &Path) -> Gallery {
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.theme = String::new();
    settings.theme_file = path.to_string_lossy().into_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store(dir), || {}));
    Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)
}

/// A theme file the settings name opens again as the shown document, and the settings name it again in place of a
/// theme; a file that is gone leaves the default theme shown.
#[trial]
fn a_saved_theme_file_opens_again_as_the_shown_document() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("mine.json");
    std::fs::write(&path, theme_json("mine")).unwrap();
    let mut gallery = gallery_with_file(tmp.path(), &path);
    settle(&mut gallery);
    let viewer = gallery.viewer();
    assert_eq!(viewer.shown(), &SessionKey::File(Arc::from(path.as_path())));
    assert_eq!(viewer.env.theme_id(), &id("mine"), "the root shows the file's theme");
    let saved = GallerySettings::of(viewer);
    assert_eq!((saved.theme.as_str(), saved.theme_file.as_str()), ("", path.to_str().unwrap()), "only the file is saved");

    let mut gone = gallery_with_file(tmp.path(), &elsewhere.path().join("gone.json"));
    settle(&mut gone);
    assert_eq!(gone.viewer().shown(), &SessionKey::Theme(ThemeId::suite_default()));
    assert_eq!(gone.viewer().env.theme_id(), &ThemeId::suite_default());
    assert!(GallerySettings::of(gone.viewer()).theme_file.is_empty(), "the missing file is no longer saved");
}

/// A library theme naming the library icon pack `user.square`, which draws `close` as a square.
fn theme_naming_pack_json(id: &str) -> String {
    theme_json(id).replacen(r#""variants":"dark","#, r#""variants":"dark","icon_pack":"user.square","#, 1)
}

const SQUARE_PACK: &str = r#"{"schema":"craft-icon-pack","schema_version":1,"id":"user.square","icons":{"close":"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"4\" y=\"4\" width=\"16\" height=\"16\" fill=\"black\"/></svg>"}}"#;

/// The library pack the shown theme names reaches the root, though the suite's selection names no theme with it; then
/// idle frames run no view and derive nothing, so nothing asks the suite for packs again.
#[trial]
fn the_shown_library_themes_pack_reaches_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let mut library = store(tmp.path());
    library.import_icon_pack(SQUARE_PACK.as_bytes(), false).unwrap();
    library.import(theme_naming_pack_json("mine").as_bytes(), false).unwrap();
    let gallery = Rc::new(RefCell::new(gallery(tmp.path(), "mine")));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.settle();
    let pack = craft_theme::IconPackId::parse_user("user.square").unwrap();
    let held = Arc::clone(gallery.borrow().viewer().env.loaded_icon_packs());
    assert_eq!(gallery.borrow().viewer().env.theme_id(), &id("mine"));
    assert!(held.get(&pack).is_some(), "the shown theme's pack is loaded at the root");

    let derived = egui::Id::NULL.with("craft-ui-gallery.shown-packs");
    for _ in 0..3 {
        fixture.idle(1);
        let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(ty, ..)| ty).collect();
        assert!(ran.is_empty(), "an idle frame ran {ran:?}");
        assert!(!last_frame_derived_builds(fixture.ctx()).iter().any(|(id, _)| *id == derived), "the shown packs are not derived again");
        assert!(Arc::ptr_eq(gallery.borrow().viewer().env.loaded_icon_packs(), &held), "the root keeps its packs");
    }
}

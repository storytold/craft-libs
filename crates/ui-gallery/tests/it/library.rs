//! The Theme select's library: themes of the suite folder listed, opened and followed.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::ThemeId;
use craft_theme_editor::SessionKey;
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::trial;
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::path::Path;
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

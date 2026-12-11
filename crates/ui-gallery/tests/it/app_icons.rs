//! The App icons panel and the App icons preview in the theme workspace: the preview draws the draft's app-icon set
//! while the root keeps the library's, follows a replace made in the panel, and idle frames run nothing.

use craft_host::{AppInfo, Host, Picked, ScriptedFiles};
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::AppIconSetId;
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_derived_builds, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect x="4" y="4" width="24" height="24"/></svg>"#;

const THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"mine","name":"Mine","variants":"dark","app_icons":"aurora",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

/// The library set "Aurora", with an icon for PdfCraft only.
fn set() -> String {
    let drawing = SQUARE.replace('"', "\\\"");
    format!(
        r#"{{"schema":"craft-app-icons","schema_version":1,"id":"aurora","name":"Aurora","version":1,"apps":{{"pdfcraft":{{"master":{{"svg":"{drawing}"}}}}}}}}"#
    )
}

/// Whether some painted text reads `words`.
fn says(fixture: &Fixture, words: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text.contains(words))
}

/// The theme workspace over a library theme naming the set, with the App icons preview and panel in front; the running
/// app has no entry in the set, and a Replace… pick answers with the square.
#[trial]
fn a_replaced_app_icon_shows_in_the_preview_while_the_root_keeps_the_library_set_and_frames_idle() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store.import_app_icons(set().as_bytes(), false).unwrap();
    store.import(THEME.as_bytes(), false).unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings.preview = "app-icons".to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store, || {}));
    let files = Arc::new(ScriptedFiles::answering([Picked::Contents(vec![("square.svg".to_owned(), SQUARE.as_bytes().to_vec())])]));
    let host = Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "0" }).files(files.clone()).build();
    let gallery = Rc::new(RefCell::new(Gallery::with_host(Catalog::linked(), Persisted::new(settings_store, &report), suite, Arc::new(host))));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    // The fourth tab of the start column does not fit its width: Window opens the panel.
    for name in ["Window", "App Icons"] {
        let item = crate::menus::menu_item(&fixture, name);
        fixture.click(&item).settle();
    }
    assert!(says(&fixture, "FilmCraft"), "the App icons panel lists the suite apps, not only the running one");
    assert!(says(&fixture, "PhotoCraft (shipped)"), "the running app shows the icon it ships");

    // The app's source cell picks its icon; the Inspector then shows it with Replace….
    let cell = fixture.by_label("PhotoCraft").expect("the running app's source cell");
    fixture.access(AccessActionKind::ScrollIntoView, &cell).settle();
    let cell = fixture.by_label("PhotoCraft").expect("the running app's source cell");
    fixture.click(&cell).settle();
    let replace = fixture.by_label("Replace…").expect("Replace… in the Inspector on the picked app");
    fixture.access(AccessActionKind::ScrollIntoView, &replace).settle();
    let replace = fixture.by_label("Replace…").expect("Replace… in the Inspector on the picked app");
    fixture.click(&replace).settle();
    assert_eq!(files.requests().len(), 1, "Replace… asked for a file");
    assert!(says(&fixture, "PhotoCraft (replaced)"), "the preview follows the replace");
    let library = Arc::clone(gallery.borrow().viewer().env.loaded_app_icon_sets());
    let aurora = library.get(&AppIconSetId::parse_user("aurora").unwrap()).expect("the library's set");
    assert!(aurora.get("photocraft").is_none(), "the root keeps the library's set without the draft's icon");

    // Animations of the clicks end before the frames are idle.
    for _ in 0..30 {
        if !fixture.repaint_requested() {
            break;
        }
        fixture.idle(1);
    }
    for _ in 0..2 {
        fixture.idle(1);
        let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect();
        assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
        assert!(last_frame_derived_builds(fixture.ctx()).is_empty(), "an idle frame derives nothing");
        assert!(Arc::ptr_eq(gallery.borrow().viewer().env.loaded_app_icon_sets(), &library), "the root keeps its sets");
    }
}

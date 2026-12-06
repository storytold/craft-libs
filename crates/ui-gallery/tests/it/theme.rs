//! The theme workspace's input: a dropped `sizes.json` becomes the app layer the window resolves with and the one the
//! theme panels explain, in one step; an edit in the Basics panel reaches the open session and undoes from the shell.

use craft_behavior::Mixed;
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{AppSizes, ContrastChoice, ContrastIntent, Size, ThemeId};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::{Fixture, Frames, last_frame_derived_builds, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::rc::Rc;

const SIZES: &str = r#"{ "all": { "size.control.md": 40 } }"#;

#[trial]
fn a_dropped_sizes_file_reaches_the_window_and_the_explanation_together() {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = "theme".to_owned();
    store.set(settings);
    let gallery = RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory()));
    let show = |ui: &mut egui::Ui| gallery.borrow_mut().ui(ui);
    let mut frames = Frames::new();
    frames.screen(egui::vec2(1400.0, 900.0));
    frames.idle(4, show);
    frames.frame(Vec::new(), show);
    assert!(last_frame_derived_builds(&frames.ctx).is_empty(), "an idle theme workspace builds nothing");

    // A drop reaches the veil's body in the frame after it arrives.
    let over = egui::pos2(700.0, 450.0);
    frames.hover_files(&["sizes.json"]);
    frames.frame(vec![pointer::moved(over)], show);
    frames.idle(1, show);
    frames.drop_with_bytes("sizes.json", SIZES.as_bytes());
    frames.frame(vec![pointer::moved(over)], show);
    frames.idle(1, show);
    let layer = AppSizes::parse(SIZES.as_bytes()).expect("the layer parses");
    assert_eq!(*gallery.borrow_mut().frame_input().root.sizes, layer, "the window resolves with the dropped layer");
    frames.frame(Vec::new(), show);
    assert!(!last_frame_derived_builds(&frames.ctx).is_empty(), "the panels explain the theme with it in the next frame");
}

const LIBRARY_THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"mine","name":"Mine","variants":"dark",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

#[trial]
fn an_edit_in_basics_reaches_the_open_session_and_undoes_from_the_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let store = || Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store().import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store(), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)));
    let shown = Rc::clone(&gallery);
    let mut fixture = Fixture::new(move |ui| {
        let mut gallery = shown.borrow_mut();
        gallery.logic(ui.ctx());
        gallery.ui(ui);
    });
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let id = ThemeId::parse_user("mine").unwrap();
    let intent = |gallery: &Gallery| {
        let session = gallery.viewer().themes.sessions.get(&id).expect("the library theme is open");
        assert!(!session.is_read_only(), "its file arrived");
        session.draft().contrast_intent
    };
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Standard);

    let low = fixture.by_label("Low").expect("the Basics panel is in front");
    fixture.click(&low).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Low, "the edit reached the session");
    let low = fixture.by_label("Low").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(low.node), Some(Mixed::Same(true)), "the field shows the new value");

    fixture.key(egui::Key::Z, egui::Modifiers::COMMAND).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Standard, "Cmd+Z restores it");
    let low = fixture.by_label("Low").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(low.node), Some(Mixed::Same(false)), "and the field shows it");
}

#[trial]
fn a_click_on_an_appearance_row_of_problems_sets_the_windows_contrast_and_density() {
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings_store.set(settings);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), SuiteClient::memory())));
    let shown = Rc::clone(&gallery);
    let mut fixture = Fixture::new(move |ui| {
        let mut gallery = shown.borrow_mut();
        gallery.logic(ui.ctx());
        gallery.ui(ui);
    });
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let tab = fixture.by_label("Problems").expect("the Problems tab is in the dock");
    fixture.click(&tab).settle();
    let row = fixture
        .texts()
        .iter()
        .find(|painted| painted.text.ends_with(", High contrast, Comfortable"))
        .expect("Problems lists a High, Comfortable row")
        .rect
        .center();
    fixture.click_at(row).settle();
    let input = gallery.borrow_mut().frame_input();
    assert_eq!(input.root.contrast, ContrastChoice::High, "the window takes the row's contrast");
    assert_eq!(input.root.density, Size::Comfortable, "and its density");
}

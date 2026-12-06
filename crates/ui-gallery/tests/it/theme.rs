//! The theme workspace's input: a dropped `sizes.json` becomes the app layer the window resolves with and the one the
//! theme panels explain, in one step.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{AppSizes, ContrastChoice, Size};
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::{Frames, last_frame_derived_builds, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;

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

#[trial]
fn a_click_on_an_appearance_row_of_problems_sets_the_windows_contrast_and_density() {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = "theme".to_owned();
    store.set(settings);
    let gallery = RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory()));
    let show = |ui: &mut egui::Ui| gallery.borrow_mut().ui(ui);
    let mut frames = Frames::new();
    frames.screen(egui::vec2(1400.0, 900.0));
    frames.idle(4, show);
    let row = frames
        .texts()
        .iter()
        .find(|painted| painted.text.ends_with(", High contrast, Comfortable"))
        .expect("Problems lists a High, Comfortable row")
        .rect
        .center();
    pointer::click(&mut frames, row, &mut { show });
    frames.idle(2, show);
    let input = gallery.borrow_mut().frame_input();
    let root = input.root;
    assert_eq!(root.contrast, ContrastChoice::High, "the window takes the row's contrast");
    assert_eq!(root.density, Size::Comfortable, "and its density");
}

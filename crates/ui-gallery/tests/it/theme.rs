//! The theme workspace's input: a dropped `sizes.json` becomes the app layer the window resolves with and the one the
//! theme panels explain, in one step.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::AppSizes;
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::{Frames, last_frame_derived_builds, trial};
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
    let gallery = RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report)));
    let show = |ui: &mut egui::Ui| gallery.borrow_mut().ui(ui);
    let mut frames = Frames::new();
    frames.idle(4, show);
    frames.frame(Vec::new(), show);
    assert!(last_frame_derived_builds(&frames.ctx).is_empty(), "an idle theme workspace builds nothing");

    frames.hover_files(&["sizes.json"]);
    frames.frame(Vec::new(), show);
    frames.drop_with_bytes("sizes.json", SIZES.as_bytes());
    frames.frame(Vec::new(), show);
    let layer = AppSizes::parse(SIZES.as_bytes()).expect("the layer parses");
    assert_eq!(*gallery.borrow_mut().frame_input().root.sizes, layer, "the window resolves with the dropped layer");
    frames.frame(Vec::new(), show);
    assert!(!last_frame_derived_builds(&frames.ctx).is_empty(), "the panels explain the theme with it in the next frame");
}

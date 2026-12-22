//! The lists of RAW Develop's Save Options window show their names, not only their values.

use craft_imaging::save_images::{NameInput, SaveFormat};
use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::testing::trial;
use egui::Vec2;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

#[trial]
fn every_list_of_save_options_has_a_visible_label() {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    let open = open_with(settings(0.0, 0.0), items).save_images(vec![SaveFormat::Jpeg], NAMES.map(NameInput::new).to_vec());
    let mut harness = Harness::new(open);
    // Tall enough that the window shows every section without scrolling.
    harness.fixture.room(Vec2::new(1400.0, 3000.0));
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.fixture.idle(4);

    let painted = |name: &str| harness.fixture.texts().iter().filter(|run| run.text.trim_end_matches(':') == name).count();
    for name in ["Preset", "File Extension", "Metadata", "Space", "Depth", "Intent", "Amount"] {
        assert!(painted(name) >= 1, "{name} has no visible label");
    }
    // These two are also the headings of their sections, so the label is the second one.
    for name in ["Destination", "Format"] {
        assert!(painted(name) >= 2, "{name} has no visible label under its heading");
    }
}

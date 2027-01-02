//! The lists of RAW Develop's Save Options window show their names, not only their values.

use craft_imaging::save_images::{NameInput, SaveFormat};
use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::trial;
use egui::Vec2;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// Each name and how often it is painted: Destination and Format are also the headings of their sections.
const LABELS: [(&str, usize); 9] = [
    ("Preset", 1),
    ("Destination", 2),
    ("File Extension", 1),
    ("Format", 2),
    ("Metadata", 1),
    ("Space", 1),
    ("Depth", 1),
    ("Intent", 1),
    ("Amount", 1),
];

/// How many runs of `name` are painted whole: neither elided nor cut by their clip.
fn painted(harness: &Harness, name: &str) -> usize {
    let texts = harness.fixture.texts();
    texts.iter().filter(|run| run.text.trim_end_matches(':') == name && !run.elided && run.clip.contains_rect(run.rect)).count()
}

#[trial]
fn every_list_of_save_options_has_a_visible_label() {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    let open = open_with(settings(0.0, 0.0), items).save_images(vec![SaveFormat::Jpeg], NAMES.map(NameInput::new).to_vec());
    let mut harness = Harness::new(open);
    harness.set("saveImages", json!(true)).expect("the window opens");
    harness.fixture.idle(4);

    // At the harness's usual size, scroll to each list in turn and keep the most that was painted of each name.
    let mut most = [0; LABELS.len()];
    for list in harness.fixture.by_role(Role::COMBO_BOX) {
        harness.fixture.access(AccessActionKind::ScrollIntoView, &list).idle(8);
        for ((name, _), most) in LABELS.iter().zip(&mut most) {
            *most = (*most).max(painted(&harness, name));
        }
    }
    for ((name, wanted), most) in LABELS.iter().zip(most) {
        assert!(most >= *wanted, "{name} has no visible label at the usual size");
    }

    // Tall enough that the window shows every section without scrolling.
    harness.fixture.room(Vec2::new(1400.0, 3000.0));
    harness.fixture.idle(4);
    for (name, wanted) in LABELS {
        assert!(painted(&harness, name) >= wanted, "{name} has no visible label");
    }
}

//! RAW Develop's Save Options: the JPEG Quality field and its band list while Limit File Size is on.
//!
//! Each trial takes seconds in a debug build: it runs the whole RAW Develop workspace with the Save Options window
//! over it, and every pass lays both out.

use craft_imaging::save_images::{NameInput, SaveFormat};
use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::Vec2;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// The Save Options window over four raws, holding quality 5, in a room tall enough to show all of it. With `finds`
/// the app has said that its writer finds the quality itself under a size limit.
fn window(finds: bool) -> Harness {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    let open = open_with(settings(0.0, 0.0), items).save_images(vec![SaveFormat::Jpeg], NAMES.map(NameInput::new).to_vec());
    let mut harness = Harness::new(if finds { open.save_limit_finds_quality() } else { open });
    harness.fixture.room(Vec2::new(1400.0, 3000.0));
    harness.set("saveImages", json!(true)).expect("Save Images opens its window");
    harness.set("saveOptions", json!({"quality": 5})).expect("the window takes the quality");
    harness
}

/// Whether the Quality field and its band list are disabled, in that order.
fn quality_disabled(harness: &Harness) -> [bool; 2] {
    let tree = harness.fixture.tree();
    [(Role::SPIN_BUTTON, "Quality"), (Role::COMBO_BOX, "Quality band")].map(|(role, name)| {
        let control = harness.named(role, name).expect("the window shows the control");
        tree.is_disabled_key(control.node)
    })
}

#[trial]
fn a_size_limit_disables_quality_and_its_band_list_and_keeps_the_quality_where_the_writer_finds_it() {
    let mut harness = window(true);
    harness.click(Role::CHECK_BOX, "Limit File Size To");
    let options = harness.fields()["saveImages"]["options"].clone();
    assert_eq!((&options["limitSize"], &options["quality"]), (&json!(true), &json!(5)), "the limit is on, and the quality is kept");
    assert_eq!(quality_disabled(&harness), [true, true]);

    harness.click(Role::CHECK_BOX, "Limit File Size To");
    assert_eq!(quality_disabled(&harness), [false, false], "with the limit off both take input again");
}

#[trial]
fn a_size_limit_leaves_quality_to_the_user_where_the_app_does_not_say_its_writer_finds_it() {
    let mut harness = window(false);
    harness.click(Role::CHECK_BOX, "Limit File Size To");
    assert_eq!(harness.fields()["saveImages"]["options"]["limitSize"], true);
    assert_eq!(quality_disabled(&harness), [false, false], "a writer that starts its search at the quality still reads it");
}

//! RAW Develop's Save Options: the two sharpening lists follow the Sharpen For check box, and the order of the outputs.

use craft_imaging::save_images::{NameInput, SaveFormat};
use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::Vec2;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// The Save Options window over four raws, in a room tall enough to show all of it.
fn window() -> Harness {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    let formats = vec![SaveFormat::Jpeg];
    let mut harness = Harness::new(open_with(settings(0.0, 0.0), items).save_images(formats, NAMES.map(NameInput::new).to_vec()));
    harness.fixture.room(Vec2::new(1400.0, 3000.0));
    harness.set("saveImages", json!(true)).expect("Save Images opens its window");
    harness.fixture.idle(10);
    harness
}

/// Whether the list named `name` is disabled.
fn disabled(harness: &Harness, name: &str) -> bool {
    let list = harness.named(Role::COMBO_BOX, name).expect("the window shows the list");
    harness.fixture.tree().is_disabled_key(list.node)
}

#[trial]
fn the_sharpening_lists_are_disabled_and_keep_their_values_while_sharpen_for_is_off() {
    let mut harness = window();
    harness.set("saveOptions", json!({"sharpen": false, "sharpenFor": "mattePaper", "amount": "high"})).expect("the window takes the options");
    assert!(disabled(&harness, "Sharpen For"));
    assert!(disabled(&harness, "Amount"));
    let options = harness.fields()["saveImages"]["options"].clone();
    assert_eq!((&options["sharpenFor"], &options["amount"]), (&json!("mattePaper"), &json!("high")), "the values are kept");

    harness.click(Role::CHECK_BOX, "Sharpen For");
    assert_eq!(harness.fields()["saveImages"]["options"]["sharpen"], true);
    assert!(!disabled(&harness, "Sharpen For"));
    assert!(!disabled(&harness, "Amount"));
}

#[trial]
fn sharpen_for_lists_screen_then_glossy_then_matte_paper() {
    let mut harness = window();
    harness.set("saveOptions", json!({"sharpen": true})).expect("the window takes the option");
    harness.click(Role::COMBO_BOX, "Sharpen For");
    let top = |name: &str| harness.named(Role::LIST_BOX_OPTION, name).expect("the open list shows the output").rect.top();
    assert!(top("Screen") < top("Glossy Paper"));
    assert!(top("Glossy Paper") < top("Matte Paper"));
}

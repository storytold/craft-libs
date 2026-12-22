//! The Subset list of RAW Develop's Synchronize and Copy Edit Settings windows.

use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

fn open() -> Harness {
    let items = [
        RawFilmItem::new(NAMES[0]).settings(settings(1.0, 20.0)),
        RawFilmItem::new(NAMES[1]).settings(settings(0.0, -10.0)),
        RawFilmItem::new(NAMES[2]),
        RawFilmItem::new(NAMES[3]),
    ];
    let mut harness = Harness::new(open_with(settings(1.0, 20.0), items));
    harness.select(&[1]);
    harness
}

fn assert_reads(harness: &Harness, entry: &str) {
    let list = harness.named(Role::COMBO_BOX, "Subset").expect("the Subset list");
    assert_eq!(harness.fixture.tree().value_of(list.node), Some(entry));
}

fn choose(harness: &mut Harness, entry: &str) {
    let list = harness.named(Role::COMBO_BOX, "Subset").expect("the Subset list");
    harness.fixture.click(&list).idle(4);
    let tree = harness.fixture.tree();
    let found = harness
        .fixture
        .by_label(entry)
        .or_else(|| tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(entry)).and_then(|key| harness.fixture.target(key)));
    harness.fixture.click(&found.unwrap_or_else(|| panic!("no {entry} entry"))).idle(4);
}

#[trial]
fn the_labelled_subset_list_opens_as_default_and_keeps_the_chosen_entry() {
    let mut harness = open();
    harness.key(Key::S, Modifiers::ALT);
    let tree = harness.fixture.tree();
    let labelled = tree.keys().into_iter().any(|key| name(tree, key) == Some("Subset:") && tree.role_of(key) == Some(Role::LABEL));
    assert!(labelled, "a visible label stands before the list");
    assert_reads(&harness, "Default");

    for entry in ["All", "Default"] {
        choose(&mut harness, entry);
        assert_reads(&harness, entry);
    }

    harness.click(Role::CHECK_BOX, "Light");
    assert_reads(&harness, "Custom Subset");
}

#[trial]
fn white_balance_ticks_temperature_and_tint_only() {
    let mut harness = open();
    harness.key(Key::C, Modifiers::COMMAND | Modifiers::ALT);
    assert_reads(&harness, "Default");
    choose(&mut harness, "White Balance");
    assert_reads(&harness, "White Balance");
    harness.click(Role::BUTTON, "Copy");
    assert_eq!(harness.fields()["copiedGroups"], serde_json::json!(["whiteBalance"]));
}

//! The zooms the list under RAW Develop's preview offers (photocraft#28711).

use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

fn pick(harness: &mut Harness, level: &str) {
    let list = harness.named(Role::COMBO_BOX, "Zoom").expect("the zoom list");
    harness.fixture.click(&list).idle(4);
    let entry = harness.fixture.by_label(level).unwrap_or_else(|| panic!("the list has {level}"));
    harness.fixture.click(&entry).idle(4);
}

#[trial]
fn the_zoom_list_goes_from_a_sixteenth_to_sixteen_times_and_a_third_is_a_third() {
    let mut harness = Harness::new(open_with(settings(0.0, 0.0), NAMES.map(RawFilmItem::new)));
    let levels = [("6.25%", 6.25), ("33.33%", 100.0 / 3.0), ("66.67%", 200.0 / 3.0), ("300%", 300.0), ("800%", 800.0), ("1600%", 1600.0)];
    for (level, percent) in levels {
        pick(&mut harness, level);
        let shown = harness.fields()["view"].as_f64().expect("a zoom chosen from the list is a number");
        assert!((shown - percent).abs() < 1e-6, "{level} shows the picture at {percent}: {shown}");
    }
    pick(&mut harness, "Fit in View");
    assert_eq!(harness.fields()["view"], "fit");
}

#[trial]
fn a_level_picked_from_a_zoom_that_only_reads_like_it_is_the_level_itself() {
    let mut harness = Harness::new(open_with(settings(0.0, 0.0), NAMES.map(RawFilmItem::new)));
    for (near, level, percent) in [(33.33, "33.33%", 100.0 / 3.0), (66.67, "66.67%", 200.0 / 3.0)] {
        harness.set("view", json!(near)).expect("a zoom");
        let list = harness.named(Role::COMBO_BOX, "Zoom").expect("the zoom list");
        harness.fixture.click(&list).idle(4);
        // The list's row, not the text of the closed list, which reads the same.
        let tree = harness.fixture.tree();
        let row = harness.fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|row| tree.name_of(row.node) == Some(level));
        let row = row.unwrap_or_else(|| panic!("the list has {level}"));
        harness.fixture.click(&row).idle(4);
        let shown = harness.fields()["view"].as_f64().expect("a zoom chosen from the list is a number");
        assert!((shown - percent).abs() < 1e-6, "{level} from {near} shows the picture at {percent}: {shown}");
    }
}

//! The Copy Edit Settings window's Check All and Check None buttons.

use craft_behavior::Mixed;
use craft_imaging::ui::raw_develop::RawFilmItem;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

#[trial]
fn copy_edit_settings_has_check_all_and_check_none_which_keep_it_open() {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(1.0, 20.0)));
    let mut harness = Harness::new(open_with(settings(1.0, 20.0), items));
    harness.key(Key::C, Modifiers::COMMAND | Modifiers::ALT);

    harness.click(Role::BUTTON, "Check None");
    assert!(harness.shows("Copy Edit Settings"), "Check None leaves the window open");
    let light = harness.named(Role::CHECK_BOX, "Light").expect("Light");
    assert_eq!(harness.fixture.tree().toggled_of(light.node), Some(Mixed::Same(false)), "Check None unticks the groups");
    let copy = harness.named(Role::BUTTON, "Copy").expect("Copy");
    assert!(harness.fixture.tree().is_disabled_key(copy.node), "with nothing ticked Copy has nothing to do");

    harness.click(Role::BUTTON, "Check All");
    assert!(harness.shows("Copy Edit Settings"), "Check All leaves the window open");
    let light = harness.named(Role::CHECK_BOX, "Light").expect("Light");
    assert_eq!(harness.fixture.tree().toggled_of(light.node), Some(Mixed::Same(true)), "Check All ticks the groups");
    let copy = harness.named(Role::BUTTON, "Copy").expect("Copy");
    assert!(!harness.fixture.tree().is_disabled_key(copy.node));
}

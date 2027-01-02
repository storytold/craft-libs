//! RAW Develop's settings menu (photocraft#27706): Load Settings, Save Settings and Save Image are rows of the "…" menu,
//! not footer buttons.

use craft_behavior::PixelSize;
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::save_images::{NameInput, SaveFormat};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawFilmItem, RawTarget};
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// The settings menu's button.
const MENU: &str = "More image settings";

/// Four raws being opened, offering Save Images.
fn opening() -> RawDevelopOpen {
    let items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    open_with(settings(0.0, 0.0), items).save_images(vec![SaveFormat::Jpeg], NAMES.map(NameInput::new).to_vec())
}

/// The filter on a layer, which has no Save Images.
fn filter() -> RawDevelopOpen {
    RawDevelopOpen::new("Layer 1", PixelSize::new(400, 200), RawTarget::Filter, RawDevelopSettings::default())
}

#[trial]
fn load_and_save_settings_are_rows_of_the_settings_menu_and_keep_the_window_open() {
    for (name, open) in [("opening raws", opening()), ("the filter", filter())] {
        let mut harness = Harness::new(open);
        for (row, asks) in [("Load Settings…", RawDevelopEvent::LoadSettings), ("Save Settings…", RawDevelopEvent::SaveSettings)] {
            assert!(harness.named(Role::BUTTON, row).is_none(), "{name}: the footer has no {row} button");
            harness.events();
            harness.click(Role::BUTTON, MENU);
            harness.click(Role::MENU_ITEM, row);
            let asked = harness.events().into_iter().filter(|event| *event == asks).count();
            assert_eq!(asked, 1, "{name}: {row} asks the app for a file once");
            assert!(harness.named(Role::BUTTON, "Cancel").is_some(), "{name}: the window stays open");
        }
    }
}

#[trial]
fn the_settings_menu_has_save_image_only_while_raws_are_opened() {
    let mut harness = Harness::new(opening());
    harness.click(Role::BUTTON, MENU);
    harness.click(Role::MENU_ITEM, "Save Image");
    harness.click(Role::MENU_ITEM, "Save as JPEG");
    let saves = harness.events().into_iter().filter(|event| matches!(event, RawDevelopEvent::SaveImages { .. })).count();
    assert_eq!(saves, 1, "Save as JPEG of the submenu saves");

    let mut harness = Harness::new(filter());
    harness.click(Role::BUTTON, MENU);
    assert!(harness.named(Role::MENU_ITEM, "Save Settings…").is_some(), "the menu is open");
    assert!(harness.named(Role::MENU_ITEM, "Save Image").is_none(), "a filter saves no images");
}

#[trial]
fn the_settings_pane_is_no_wider_than_a_third_of_the_window() {
    let harness = Harness::new(opening());
    let open = harness.named(Role::BUTTON, "Open").expect("Open").rect;
    let window = harness.fixture.ctx().content_rect();
    assert!(window.max.x - open.min.x < window.width() / 3.0, "two buttons fewer leave the picture more room: the footer starts at {open:?}");
}

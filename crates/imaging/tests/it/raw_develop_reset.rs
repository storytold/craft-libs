//! RAW Develop's Reset to Open, Reset to Default and Apply Previous Settings: each acts on the selected raws as one
//! history step and is disabled while it would change nothing.

use craft_behavior::PixelSize;
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::FullWindowWorkspace as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// Four raws, each opening with its own Exposure; each has its own defaults (Temperature 5 more for each place).
fn open() -> RawDevelopOpen {
    let tile = |index: usize, exposure: f32| {
        RawFilmItem::new(NAMES[index]).settings(settings(exposure, 0.0)).defaults(settings(0.0, 5.0 * (index as f32 + 1.0)))
    };
    open_with(settings(0.5, 0.0), [tile(0, 0.5), tile(1, -0.5), tile(2, 1.5), tile(3, 2.0)])
}

#[trial]
fn reset_to_open_gives_each_selected_raw_the_settings_it_opened_with() {
    let mut harness = Harness::new(open());
    assert!(!harness.enabled("resetToOpen"), "nothing to reset before an edit");
    harness.select(&[1, 2]);
    harness.set("contrast", json!(40.0)).expect("an edit of the three selected raws");
    assert!(harness.enabled("resetToOpen"));

    harness.click(Role::BUTTON, "More image settings");
    harness.click(Role::MENU_ITEM, "Reset to Open");
    let shown = harness.with(|hosted| hosted.workspace().session().clone());
    assert_eq!((shown.contrast, shown.exposure), (0.0, 0.5), "the shown raw is back to its opening settings");
    for (index, exposure) in [(1, -0.5), (2, 1.5)] {
        assert_eq!((harness.item(index).contrast, harness.item(index).exposure), (0.0, exposure), "raw {index} is back to its own");
    }
    assert!(!harness.enabled("resetToOpen"), "and the row is disabled again");

    harness.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(harness.with(|hosted| hosted.workspace().session().contrast), 40.0, "one undo brings the edit back");
    assert_eq!(harness.item(2).contrast, 40.0);
}

#[trial]
fn reset_to_default_gives_each_selected_raw_its_own_defaults() {
    let mut harness = Harness::new(open());
    harness.select(&[3]);
    assert!(harness.enabled("resetToDefault"), "the raws are away from their defaults");
    harness.set("resetToDefault", json!(true)).expect("reset to default");
    let shown = harness.with(|hosted| hosted.workspace().session().clone());
    assert_eq!((shown.exposure, shown.temperature), (0.0, 5.0), "the shown raw takes its defaults");
    assert_eq!((harness.item(3).exposure, harness.item(3).temperature), (0.0, 20.0), "and the other selected raw its own");
    assert_eq!(harness.item(1).exposure, -0.5, "a raw not selected is left alone");
    assert!(!harness.enabled("resetToDefault"));
}

#[trial]
fn apply_previous_applies_the_remembered_settings_to_the_selection() {
    let mut harness = Harness::new(open());
    harness.set("resetToOpen", json!(true)).expect("a row with nothing to do changes nothing");
    assert!(!harness.enabled("applyPrevious"), "nothing to apply before a raw was opened");
    assert!(harness.set("applyPrevious", json!(true)).is_err(), "and the field says so");

    let previous = RawDevelopSettings { exposure: -1.0, vibrance: 30.0, ..Default::default() };
    let ctx = harness.fixture.ctx().clone();
    RawDevelopWorkspace::remember_previous(&ctx, &previous);
    harness.fixture.idle(2);
    assert!(harness.enabled("applyPrevious"));

    harness.select(&[2]);
    harness.click(Role::BUTTON, "More image settings");
    harness.click(Role::MENU_ITEM, "Apply Previous Settings");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().clone()), previous, "the shown raw takes the previous settings");
    assert_eq!(harness.item(2), previous, "so does the other selected raw");
    assert_eq!(harness.item(1).exposure, -0.5);
    assert!(!harness.enabled("applyPrevious"), "applied, it would change nothing more");

    harness.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(harness.item(2).exposure, 1.5, "one undo takes it back on each raw");
}

#[trial]
fn a_filter_resets_its_one_picture() {
    let open = RawDevelopOpen::new("Layer 1", PixelSize::new(400, 200), RawTarget::Filter, settings(0.8, 0.0)).defaults(settings(0.0, 10.0));
    let mut harness = Harness::new(open);
    harness.set("exposure", json!(2.0)).expect("an edit");
    harness.set("resetToOpen", json!(true)).expect("reset to open");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 0.8, "back to the settings it opened with");
    harness.set("resetToDefault", json!(true)).expect("reset to default");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().clone()), settings(0.0, 10.0), "the defaults it was given");
    assert!(harness.set("syncSettings", json!(true)).is_err(), "a filter has no other raws to synchronize");
}

#[trial]
fn reset_to_open_reads_the_shown_raws_opening_settings_when_its_tile_has_none() {
    let items = [RawFilmItem::new(NAMES[0]), RawFilmItem::new(NAMES[1]), RawFilmItem::new(NAMES[2]), RawFilmItem::new(NAMES[3])];
    let mut harness = Harness::new(open_with(settings(1.0, 0.0), items));
    assert!(!harness.enabled("resetToOpen"), "before an edit the shown raw is at the settings it opened with");
    harness.set("exposure", json!(-2.0)).expect("an edit");
    harness.set("resetToOpen", json!(true)).expect("reset to open");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 1.0, "back to the opening Exposure, not the defaults");
}

#[trial]
fn reset_to_open_gives_back_a_legacy_curve_the_raw_opened_with() {
    let legacy = RawDevelopSettings { point_curve: vec![[128.0, 140.0]], ..Default::default() };
    let open = RawDevelopOpen::new("Layer 1", PixelSize::new(400, 200), RawTarget::SmartFilter, legacy.clone());
    let mut harness = Harness::new(open);
    harness.set("pointCurve", json!([])).expect("the curve made linear");
    assert!(harness.enabled("resetToOpen"), "the raw's own opening curve can come back");
    harness.set("resetToOpen", json!(true)).expect("reset to open");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().point_curve.clone()), legacy.point_curve);
}

#[trial]
fn a_legacy_curve_reset_to_open_after_a_sync_and_a_switch_stays_confirmable() {
    let ctx_of = |harness: &Harness| harness.fixture.ctx().clone();
    let legacy = RawDevelopSettings { point_curve: vec![[128.0, 140.0]], ..Default::default() };
    let items = [
        RawFilmItem::new(NAMES[0]).settings(settings(0.0, 0.0)),
        RawFilmItem::new(NAMES[1]).settings(legacy.clone()),
        RawFilmItem::new(NAMES[2]),
        RawFilmItem::new(NAMES[3]),
    ];
    let mut harness = Harness::new(open_with(settings(0.0, 0.0), items));
    harness.select(&[1]);
    harness.set("syncSettings", json!(["toneCurve"])).expect("a linear curve synced onto the legacy one");
    let synced = harness.item(1);
    assert!(synced.point_curve.is_empty());
    harness.with(|hosted| hosted.workspace_mut().show_item(1, synced.clone(), synced, None));
    harness.fixture.idle(4);
    harness.set("resetToOpen", json!(true)).expect("reset to open");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().point_curve.clone()), legacy.point_curve);
    let ctx = ctx_of(&harness);
    let confirmed = harness.with(|hosted| {
        let source = hosted.source().clone();
        hosted.workspace_mut().confirm(&ctx, &*source)
    });
    assert!(confirmed.is_some(), "the raw's own opening curve passes OK");
}

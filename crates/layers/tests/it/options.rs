//! Layers Panel Options with a custom thumbnail size: the saved section keeps it, a saved size outside the range reads
//! back clamped, and the panel's rows take it as their height.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::{LayersOptions, LayersOptionsDialog, LayersSettings};
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart};
use craft_ui::contract::Tracked;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::list::{ThumbPoints, ThumbSize};
use craft_ui::testing::{Fixture, Registry, trial};
use egui::{Modifiers, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// The settings with a custom thumbnail size of `points`.
fn custom(points: u16) -> LayersSettings {
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Custom(ThumbPoints::new(points));
    settings
}

/// A saved section keeps a custom thumbnail size, and one saved outside the range reads back clamped into it.
#[trial]
fn a_custom_thumbnail_size_round_trips_through_the_saved_section() {
    let settings = custom(48);
    let saved = serde_json::to_string(&settings).expect("the section saves");
    let read: LayersSettings = serde_json::from_str(&saved).expect("the section reads back");
    assert_eq!(read, settings, "the custom size reads back as saved: {saved}");
    let mut too_large = serde_json::to_value(&settings).expect("the section saves");
    too_large["options"]["thumbnail_size"]["Custom"] = serde_json::Value::from(u16::MAX);
    let clamped: LayersSettings = serde_json::from_value(too_large).expect("a size outside the range still reads");
    assert_eq!(clamped.options.thumbnail_size, ThumbSize::Custom(ThumbPoints::new(ThumbPoints::MAX)), "the size is clamped");
}

/// A Reset of the host restores the options that Layers Panel Options opened with, and OK answers them.
#[trial]
fn a_reset_of_the_host_restores_the_panel_options() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(LayersOptionsDialog::new(LayersOptions::default()));
    fixture.idle(10);
    assert!(!host.borrow().can_reset_by_id(id), "the dialog opens with nothing to reset");
    let expand = fixture.by_label("Expand New Effects").expect("the check box");
    fixture.click(&expand).idle(4);
    assert!(host.borrow().can_reset_by_id(id), "the host can reset the click");
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "Reset restores the check box");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let answer = host.borrow_mut().take::<LayersOptionsDialog>().and_then(DialogResult::ok);
    assert_eq!(answer, Some(LayersOptions::default()), "OK answers the opening options");
}

/// The story of Layers Panel Options keeps the options it opened with, so its footer's Reset takes an edit back.
#[trial]
fn the_footer_reset_takes_back_an_edit_in_the_story_of_the_panel_options() {
    let registry = Registry::of(&[testing::register]);
    let story = registry.stories().iter().find(|entry| (entry.type_name)().ends_with("LayersOptionsDialog")).expect("the dialog's story");
    let mut fixture = Fixture::story(&story.story);
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(10);
    let expand = fixture.by_label("Expand New Effects").expect("the check box");
    let opening = fixture.tree().toggled_of(expand.node);
    fixture.click(&expand).idle(4);
    assert_ne!(fixture.tree().toggled_of(expand.node), opening, "the click changes the check box");

    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(!fixture.tree().is_disabled_key(reset.node), "the edit enables Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).idle(4);
    assert_eq!(fixture.tree().toggled_of(expand.node), opening, "Reset restores the check box");
}

/// The rect of the Background row and of its thumbnail in a panel whose settings are `settings`.
fn background(settings: LayersSettings) -> (Rect, Rect) {
    let info = LayerInfo::new("Background", LayerKind::Pixel);
    let mut tree = FakeLayers::default();
    tree.add(None, info.clone(), false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let row = fixture.by_label("Background").expect("the layer's row");
    let thumb = testing::thumb_rect(fixture.ctx(), row.node.into(), &info, LayerPart::Pixels).expect("the layer's thumbnail");
    (row.rect, thumb)
}

/// The panel's rows take a custom thumbnail size as their height, and their thumbnails grow with it.
#[trial]
fn the_panel_rows_take_a_custom_thumbnail_size() {
    let (short, tall) = (ThumbPoints::new(30), ThumbPoints::new(72));
    let (row, thumb) = background(custom(short.get()));
    let (taller, larger) = background(custom(tall.get()));
    assert_eq!(row.height(), f32::from(short.get()), "the row is as high as the size: {row:?}");
    assert_eq!(taller.height(), f32::from(tall.get()), "the row is as high as the size: {taller:?}");
    assert_eq!(larger.height() - thumb.height(), taller.height() - row.height(), "the thumbnail grows with the row: {thumb:?} {larger:?}");
}

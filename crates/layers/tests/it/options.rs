//! Layers Panel Options with a custom thumbnail size: the saved section keeps it, a saved size outside the range reads
//! back clamped, and the panel's rows take it as their height.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart};
use craft_ui::contract::Tracked;
use craft_ui::list::{ThumbPoints, ThumbSize};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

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

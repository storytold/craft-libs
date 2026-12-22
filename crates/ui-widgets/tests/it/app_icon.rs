//! `AppIcon`: the placeholder of an app with no icon.

use craft_host::AppIconSource;
use craft_ui::contract::Show as _;
use craft_ui::display::{AppIcon, AppIconSize};
use craft_ui::style::AppIconArt;
use craft_ui::testing::{Fixture, text, trial};
use egui::Shape;
use std::sync::Arc;

/// A shipped master: a filled tile.
const MASTER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#2f6fde"/></svg>"##;

/// An app with neither theme art nor shipped art shows a filled tile of the icon's size with its name's first letter;
/// an app with art shows no letter.
#[trial]
fn an_app_with_no_icon_shows_its_initial_on_a_tile() {
    let mut fixture = Fixture::new(|ui| {
        AppIcon::of("PhotoCraft", "photocraft", None).extent(AppIconSize::Real(32)).show(ui);
    });
    fixture.settle();
    let icon = fixture.by_label("PhotoCraft").expect("the icon's node").rect;
    let shapes = fixture.frame_shapes();
    assert_eq!(text::painted(&shapes), ["P"], "the placeholder shows the name's first letter");
    let tile = shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.rect.expand(0.5).contains_rect(icon) && rect.fill.a() > 0));
    assert!(tile, "the placeholder fills a tile the icon's size {icon:?}: {shapes:?}");

    let art = AppIconArt::of_source(&AppIconSource::new(MASTER)).map(Arc::new);
    assert!(art.is_some(), "the master parses");
    let mut fixture = Fixture::new(move |ui| {
        AppIcon::of("PhotoCraft", "photocraft", art.clone()).extent(AppIconSize::Real(32)).show(ui);
    });
    fixture.settle();
    assert!(text::painted(&fixture.frame_shapes()).is_empty(), "an app with art shows no placeholder letter");
}

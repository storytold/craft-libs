//! The Color Space the Save Options of RAW Develop start with.

use craft_imaging::save_images::{SaveImagesOptions, SavePreset, SaveSpace};
use craft_ui::testing::trial;

#[trial]
fn options_without_a_space_start_with_the_wide_rgb_space() {
    assert_eq!(SaveImagesOptions::default().space, SaveSpace::AdobeRgb);
    assert_eq!(SaveImagesOptions::default().with_preset(SavePreset::SaveAsJpeg).space, SaveSpace::AdobeRgb);
    let partial: SaveImagesOptions = serde_json::from_str(r#"{"quality":10}"#).expect("options that name no space");
    assert_eq!(partial.space, SaveSpace::AdobeRgb);
}

#[trial]
fn a_remembered_space_is_kept() {
    let kept: SaveImagesOptions = serde_json::from_str(r#"{"space":"srgb"}"#).expect("options that name a space");
    assert_eq!(kept.space, SaveSpace::Srgb);
}

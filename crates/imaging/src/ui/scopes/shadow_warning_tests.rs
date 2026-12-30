use super::*;
use craft_ui::testing::trial;

#[trial]
fn only_black_gets_the_shadow_warning_but_clipping_stays_per_channel() {
    let pixels = [[0.0, 0.0, 0.0, 1.0], [0.0, 227.0 / 255.0, 0.0, 1.0], [0.0, 38.0 / 255.0, 1.0 / 255.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
    let mut mask = ClippingMask::from_rgba([pixels.len(), 1], &pixels).unwrap();
    let inks = ChannelInks([[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]]);
    let warnings = ClippingMode::Warnings(ClippingWarnings { shadows: true, highlights: true });
    let image = ClippingOverlay::image(&mask, warnings, &inks);
    assert_eq!(image.pixels, [Color32::BLUE, Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::RED]);
    assert_eq!(mask.shadows[2], ChannelMask::R);
    let preview = ClippingOverlay::image(&mask, ClippingMode::ShadowChannels, &inks);
    assert_eq!(preview.pixels[1], Color32::GREEN);
    assert_eq!(preview.pixels[2], Color32::from_rgb(0, 255, 255));
    mask.highlights[0] = ChannelMask::G;
    assert_eq!(ClippingOverlay::image(&mask, warnings, &inks).pixels[0], Color32::RED);
}

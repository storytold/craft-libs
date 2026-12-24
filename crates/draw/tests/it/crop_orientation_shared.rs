//! The Crop overlay's orientation counter (photocraft#17673): Triangle and Golden Spiral share one counter that
//! Shift+O counts on, wrapping after the spiral's eight, and an overlay change (O or the overlay menu) keeps it, as the
//! reference application does. The O and Shift+O keys and the overlay menu all go through these `CropSettings` calls.

use craft_behavior::geometry::CropGuide;
use craft_draw::ui::crop::CropSettings;
use craft_ui::testing::trial;

fn on(guide: CropGuide, orientation: u8) -> CropSettings {
    CropSettings { guide, guide_orientation: orientation, ..CropSettings::default() }
}

/// The overlay's lines on a 600 x 400 frame.
fn picture(guide: CropGuide, orientation: u8) -> Vec<Vec<craft_behavior::kurbo::Point>> {
    guide.guides(orientation, 600.0, 400.0, 50.0, 96)
}

#[trial]
fn shift_o_on_the_triangle_counts_on_and_the_picture_alternates() {
    let mut settings = on(CropGuide::Triangle, 0);
    let mut seen = vec![settings.guide_orientation];
    for _ in 0..CropGuide::ORIENTATIONS {
        let before = picture(CropGuide::Triangle, settings.guide_orientation);
        settings.cycle_orientation();
        seen.push(settings.guide_orientation);
        assert_ne!(picture(CropGuide::Triangle, settings.guide_orientation), before, "each press flips the Triangle");
    }
    // One counter running past the Triangle's two forms and wrapping after the spiral's eight.
    assert!(seen.windows(2).take(seen.len() - 2).all(|w| w[1] == w[0] + 1), "Shift+O counts on: {seen:?}");
    assert_eq!(seen.last(), seen.first(), "the counter wraps back to where it started: {seen:?}");
    assert!(seen.iter().any(|&o| o >= CropGuide::Triangle.orientations()), "the Triangle does not wrap the counter at 2: {seen:?}");
}

#[trial]
fn an_overlay_change_keeps_the_counter() {
    // O from Triangle to Golden Ratio and on to Golden Spiral, and the menu back to Triangle.
    let mut settings = on(CropGuide::Triangle, 0);
    for _ in 0..4 {
        settings.cycle_orientation();
    }
    let counter = settings.guide_orientation;
    assert!(counter > 1, "four presses on the Triangle count past its two forms");
    while settings.guide != CropGuide::GoldenSpiral {
        settings.cycle_guide();
        assert_eq!(settings.guide_orientation, counter, "O to {:?} keeps the counter", settings.guide);
    }
    // The Spiral draws the counter's own orientation, not its first.
    assert_eq!(picture(CropGuide::GoldenSpiral, settings.guide_orientation), picture(CropGuide::GoldenSpiral, counter));
    assert_ne!(picture(CropGuide::GoldenSpiral, settings.guide_orientation), picture(CropGuide::GoldenSpiral, 0));
    settings.cycle_guide();
    assert_eq!((settings.guide, settings.guide_orientation), (CropGuide::Thirds, counter), "O wrapping round keeps it");
    for guide in CropGuide::ALL {
        settings.set_guide(guide);
        assert_eq!(settings.guide_orientation, counter, "picking {guide:?} in the menu keeps the counter");
    }
}

#[trial]
fn shift_o_on_a_symmetric_overlay_leaves_the_counter() {
    for guide in CropGuide::ALL.into_iter().filter(|g| g.orientations() == 1) {
        let mut settings = on(guide, 3);
        settings.cycle_orientation();
        assert_eq!(settings.guide_orientation, 3, "Shift+O on {guide:?} does nothing");
    }
}

//! Compare the grading wheels on the same neutral patch, without pinning the tint strength.

use super::{CameraRaw, DevelopInputs, develop};

fn colour_spread(highlights: bool, balance: f32) -> f32 {
    let mut settings = CameraRaw { grade_balance: balance, ..Default::default() };
    let wheel = if highlights { &mut settings.grade_highlights } else { &mut settings.grade_shadows };
    wheel.hue = 30.0;
    wheel.sat = 80.0;
    let mut patch = [[0.5, 0.5, 0.5, 1.0]];
    develop(&mut patch, 1, 1, &settings, &DevelopInputs::default(), false);
    patch[0][0] - patch[0][2]
}

#[test]
fn positive_balance_favours_highlights_over_shadows() {
    let [low, neutral, high] = [-50.0, 0.0, 50.0].map(|balance| colour_spread(false, balance));
    assert!(low > neutral && neutral > high, "shadows: {low}, {neutral}, {high}");
    let [low, neutral, high] = [-50.0, 0.0, 50.0].map(|balance| colour_spread(true, balance));
    assert!(low < neutral && neutral < high, "highlights: {low}, {neutral}, {high}");
}

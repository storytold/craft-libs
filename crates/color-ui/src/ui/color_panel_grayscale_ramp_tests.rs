//! The Grayscale Ramp runs from black at the left to white at the right (storytold/photocraft#27625).

use craft_theme::Srgba;
use craft_ui::testing::trial;

use super::{ColorRamp, RampKind};

#[trial]
fn grayscale_ramp_runs_from_black_to_white() {
    let ends = [Srgba::rgb(0.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 1.0)];
    for web_safe in [false, true] {
        let at = |x: f32| ColorRamp::color_at(RampKind::Grayscale, web_safe, None, ends, x, 0.5);
        assert_eq!(at(0.0), Srgba::rgb(0.0, 0.0, 0.0), "black at the left end, web safe: {web_safe}");
        assert_eq!(at(1.0), Srgba::rgb(1.0, 1.0, 1.0), "white at the right end, web safe: {web_safe}");
        assert!(at(0.25).r < at(0.75).r, "lighter toward the right, web safe: {web_safe}");
    }
}

//! Disabled text at high contrast: readable, and still a step below the text of an enabled control.

use craft_theme::contrast::contrast_ratio;
use craft_theme::{Appearance, Contrast, Mode, Rgba, SUITE_DEFAULT, Size, TextSize, Tokens, builtins, resolve};

/// The least contrast of body text (WCAG 1.4.3), which disabled text is held to at high contrast.
const READS: f64 = 4.5;

/// A theme whose own disabled gray is below [`READS`] on its panel in dark mode. The suite's default theme starts above
/// it there, so it cannot show whether the gray was moved.
const DIM_DISABLED: &str = "craft.pro-medium-gray";

/// The tokens of the built-in theme `id`.
fn tokens(id: &str, mode: Mode, contrast: Contrast) -> Tokens {
    let theme = builtins().iter().find(|each| each.id.as_str() == id).expect("the theme is built in");
    let appearance = Appearance { mode, contrast, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false };
    resolve(theme, appearance, None).tokens
}

/// The contrast of disabled and of normal text on `ground`.
fn ratios(tokens: &Tokens, ground: Rgba) -> (f64, f64) {
    (contrast_ratio(tokens.color.text.disabled, ground), contrast_ratio(tokens.color.text.normal, ground))
}

#[test]
fn disabled_text_reads_at_high_contrast_and_stands_below_enabled_text() {
    for mode in [Mode::Dark, Mode::Light] {
        let tokens = tokens(SUITE_DEFAULT, mode, Contrast::High);
        for (place, ground) in [("the panel", tokens.color.surface.panel), ("the disabled fill", tokens.color.state.disabled_fill)] {
            let (disabled, normal) = ratios(&tokens, ground);
            assert!(disabled >= READS, "{mode:?}: disabled text on {place} is {disabled:.2}:1");
            assert!(disabled < normal, "{mode:?}: disabled text on {place} is {disabled:.2}:1, enabled text {normal:.2}:1");
        }
    }
}

#[test]
fn standard_contrast_keeps_the_themes_own_disabled_text() {
    let tokens = tokens(DIM_DISABLED, Mode::Dark, Contrast::Standard);
    let (disabled, _) = ratios(&tokens, tokens.color.surface.panel);
    assert!(disabled < READS, "the theme's gray is not moved to a text minimum: {disabled:.2}:1");
}

//! Contrast the house themes hold at standard contrast where the suite has no rule: a control's edge, and normal text on
//! the accent's soft fill. The contrast pass checks neither pair, so a new value in a theme file could drop below the
//! minimum without a warning in the dumps.

use craft_theme::{
    Appearance, Contrast, Mode, Size, TextSize, Variants, builtins, contrast_ratio, non_text_contrast_min, resolve, text_contrast_min,
};

/// The themes held to these minimums. The other built-ins follow palettes of their own, most with quieter edges.
const HOUSE: [&str; 3] = ["craft.artcraft", "craft.legacy", "craft.pro-classic"];

/// In every house theme, alone and with each app palette it carries, `line.control_edge` reaches the non-text minimum on
/// each surface a control sits on, and `text.normal` reaches the text minimum on `accent.soft`, the pair a column bar
/// draws its labels with.
#[test]
fn house_themes_keep_control_edges_and_labels_on_the_soft_accent_readable() {
    let contrast = Contrast::Standard;
    let mut misses = Vec::new();
    for id in HOUSE {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap_or_else(|| panic!("{id} is not built in"));
        let modes = match theme.variants {
            Variants::Both => vec![Mode::Light, Mode::Dark],
            Variants::LightOnly => vec![Mode::Light],
            Variants::DarkOnly => vec![Mode::Dark],
        };
        for app in std::iter::once(None).chain(theme.apps.keys().map(Some)) {
            for &mode in &modes {
                let appearance = Appearance { mode, contrast, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
                let c = resolve(theme, appearance, app).tokens.color;
                let s = &c.surface;
                let grounds = [
                    ("surface.background", s.background),
                    ("surface.panel", s.panel),
                    ("surface.chrome", s.chrome),
                    ("surface.raised", s.raised),
                    ("surface.sunken", s.sunken),
                    ("surface.control", s.control),
                ];
                let edges = grounds.map(|(on, ground)| ("line.control_edge", c.line.control_edge, on, ground, non_text_contrast_min(contrast)));
                let label = ("text.normal", c.text.normal, "accent.soft", c.accent.soft, text_contrast_min(contrast));
                for (name, color, on, ground, min) in edges.into_iter().chain([label]) {
                    let ratio = contrast_ratio(color, ground);
                    if ratio < min {
                        misses.push(format!("{id} {app:?} {mode:?}: {name} on {on} is {ratio:.2}, needs {min}"));
                    }
                }
            }
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

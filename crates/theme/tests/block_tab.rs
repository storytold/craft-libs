//! A dock that shows its panel tabs as blocks (`PanelTabLook::Block`) lays its tab strip on `surface.canvas` and
//! fills the shown tab with `surface.control`. In the themes a block-tab dock is shown under, the two must differ
//! enough for the shown tab to stand out from its strip (vectorcraft#11838: the light Modern variant set them 0.012
//! OKLCH lightness apart).

use craft_theme::{AppId, Appearance, Contrast, Mode, Size, TextSize, builtins, resolve};

/// Least OKLCH lightness difference between the shown block tab's fill and its strip. The light Pro theme, the
/// closest pair in these themes that passes, sets them about 0.037 apart.
const BLOCK_TAB_MIN: f64 = 0.035;

/// The built-in themes VectorCraft's Color Scheme and Brightness settings select, each with the modes it is shown
/// in there. Each is checked at standard and high contrast.
const BLOCK_TAB_THEMES: [(&str, &[Mode]); 6] = [
    ("craft.pro", &[Mode::Light, Mode::Dark]),
    ("craft.pro-light-gray", &[Mode::Light]),
    ("craft.artcraft", &[Mode::Dark]),
    ("craft.pro-medium-gray", &[Mode::Dark]),
    ("craft.vectorcraft-modern", &[Mode::Light, Mode::Dark]),
    ("craft.vectorcraft-modern-medium", &[Mode::Light, Mode::Dark]),
];

#[test]
fn the_shown_block_tab_stands_apart_from_its_strip() {
    let app = AppId::parse("vectorcraft").unwrap();
    let mut close = Vec::new();
    for (id, modes) in BLOCK_TAB_THEMES {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap_or_else(|| panic!("{id} is a built-in theme"));
        for &mode in modes {
            for contrast in [Contrast::Standard, Contrast::High] {
                let appearance = Appearance { mode, contrast, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false };
                let c = resolve(theme, appearance, Some(&app)).tokens.color;
                let apart = (c.surface.control.to_oklch().l - c.surface.canvas.to_oklch().l).abs();
                if apart < BLOCK_TAB_MIN {
                    close.push(format!("{id} {mode:?} {contrast:?}: {apart:.4}"));
                }
            }
        }
    }
    assert!(close.is_empty(), "surface.control within {BLOCK_TAB_MIN} OKLCH lightness of surface.canvas: {close:?}");
}

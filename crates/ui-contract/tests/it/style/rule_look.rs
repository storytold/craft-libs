//! The strong divider: the rule a menu draws between groups that must be seen (storytold/photocraft#18699).

use craft_theme::{Contrast, ControlSize, Rgba, Variant, contrast_ratio};
use craft_ui::primitives::RuleKind;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::style::{themes_at, with_cx};
use craft_ui::testing::trial;

/// The non-text contrast minimum at each contrast setting (WCAG 1.4.11, and the stricter high-contrast floor).
const MINIMUM: [(Contrast, f64); 2] = [(Contrast::Standard, 3.0), (Contrast::High, 4.5)];

/// On the popup surface of every built-in theme in each of its modes, at both contrasts, the strong divider reaches the
/// non-text minimum, never reads fainter than the plain divider, and is exactly as wide, so a menu's rows keep their
/// places.
#[trial]
fn a_strong_divider_reaches_the_non_text_minimum_on_the_popup_surface_of_every_theme() {
    let ctx = egui::Context::default();
    let mut short = Vec::new();
    for (contrast, minimum) in MINIMUM {
        for (theme, tokens) in themes_at(contrast) {
            with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
                let fill = Rgba::from(cx.surface(SurfaceKind::Popup).fill);
                let (plain, strong) = (cx.rule(RuleKind::Divider), cx.rule(RuleKind::StrongDivider));
                let plain_ratio = contrast_ratio(craft_theme::over(Rgba::from(plain.color), fill), fill);
                let strong_ratio = contrast_ratio(craft_theme::over(Rgba::from(strong.color), fill), fill);
                if strong_ratio < minimum {
                    short.push(format!("{theme} {contrast:?}: {strong_ratio:.2}:1 (the plain divider {plain_ratio:.2}:1)"));
                }
                // A divider that already reaches the minimum is left as it is; 0.01 of slack for 8-bit rounding.
                assert!(strong_ratio + 0.01 >= plain_ratio.min(minimum), "{theme} {contrast:?}: the strong divider reads fainter than the plain one");
                assert_eq!(strong.width, plain.width, "{theme} {contrast:?}: the strong divider changes the rule's width");
            });
        }
    }
    assert!(short.is_empty(), "strong dividers below the non-text minimum on the popup surface:\n{}", short.join("\n"));
}

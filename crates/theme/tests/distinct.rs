//! An app section with `"controls": "distinct"` (`ControlDerivation::Distinct`), over a theme that does not have one, so
//! the option stays covered whichever built-in uses it.

use craft_theme::{
    AppId, AppOverrides, Appearance, Contrast, ControlDerivation, Mode, Rgba, Size, TextSize, ThemeDef, builtins, contrast_ratio,
    non_text_contrast_min, resolve,
};

/// Pro with a section for a made-up app that derives its controls by `controls` and pins an edge as dark as the panel.
fn pro_with(controls: ControlDerivation) -> (ThemeDef, AppId) {
    let mut theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.pro").expect("Pro is built in").clone();
    let app = AppId::parse("distinct-test").expect("an app id");
    let mut section = AppOverrides { controls, ..AppOverrides::default() };
    section.pins.dark.colors.insert(craft_theme::ColorToken::LineControlEdge, Rgba::rgb(0x34, 0x34, 0x34));
    theme.apps.insert(app.clone(), section);
    (theme, app)
}

/// Distinct controls rest on the panel with an edge that identifies them, a pin that misses the minimum included. The
/// default keeps the hover fill at rest and the pin as it is.
#[test]
fn distinct_controls_rest_on_the_panel_inside_an_edge_that_reads() {
    let min = non_text_contrast_min(Contrast::Standard);
    let shown = |controls: ControlDerivation, mode: Mode| {
        let (theme, app) = pro_with(controls);
        let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        resolve(&theme, appearance, Some(&app)).tokens.color
    };
    for mode in [Mode::Light, Mode::Dark] {
        let c = shown(ControlDerivation::Distinct, mode);
        assert_eq!(c.surface.control, c.surface.panel, "{mode:?}: a control rests on the panel");
        assert_ne!(c.surface.control, c.state.hover, "{mode:?}: the pointer shows on it");
        assert_ne!(c.state.hover, c.state.pressed, "{mode:?}: a press shows");
        for (on, ground) in [("panel", c.surface.panel), ("raised", c.surface.raised), ("sunken", c.surface.sunken)] {
            let ratio = contrast_ratio(c.line.control_edge, ground);
            assert!(ratio >= min, "{mode:?}: the edge on {on} is {ratio:.2}, needs {min}");
        }
        let handle = contrast_ratio(c.overlay.handle_stroke, c.overlay.handle_fill);
        assert!(handle >= min, "{mode:?}: a handle's outline is {handle:.2}, needs {min}");
    }
    let kept = shown(ControlDerivation::Preserve, Mode::Dark);
    assert_eq!(kept.surface.control, kept.state.hover, "by default a control rests on the hover fill");
    assert_eq!(kept.line.control_edge, Rgba::rgb(0x34, 0x34, 0x34), "by default a pin stays as it is");
}

/// The section the README names: DeckCraft's in Pro Medium Gray, the only built-in that asks for distinct controls.
#[test]
fn deckcraft_in_pro_medium_gray_is_the_built_in_with_distinct_controls() {
    let users: Vec<(&str, &str)> = builtins()
        .iter()
        .flat_map(|theme| theme.apps.iter().map(move |(app, section)| (theme.id.as_str(), app.as_str(), section.controls)))
        .filter(|(_, _, controls)| *controls == ControlDerivation::Distinct)
        .map(|(theme, app, _)| (theme, app))
        .collect();
    assert_eq!(users, [("craft.pro-medium-gray", "deckcraft")]);
}

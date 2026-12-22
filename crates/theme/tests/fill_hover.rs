//! Solid accent fills (`accent.fill`: badges, the lead row of a command menu) and primary buttons (`surface.primary`)
//! must show hover and press in every built-in theme, in both modes and in every app section, without the text on them
//! dropping below the text minimum (wordcraft#7317 C7-14). A state a theme sets is its own choice: Classic shows a press
//! with its bevel.

use craft_theme::contrast::contrast_ratio;
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Size, TextSize, Variants, builtins, resolve};

/// Least OKLCH lightness change of hover and of press from rest. Below about 0.05 a fill change is
/// hard to see next to a neighbouring control.
const HOVER_MIN: f64 = 0.05;
const PRESSED_MIN: f64 = 0.08;

#[test]
fn accent_fill_and_primary_hover_and_pressed_are_visible_and_keep_text_contrast() {
    use ColorToken as T;
    let triples = [
        (T::AccentFill, T::AccentFillHover, T::AccentFillPressed, T::TextOnAccentFill),
        (T::SurfacePrimary, T::SurfacePrimaryHover, T::SurfacePrimaryPressed, T::TextOnPrimary),
    ];
    for theme in builtins() {
        let modes = match theme.variants {
            Variants::Both => vec![Mode::Light, Mode::Dark],
            Variants::LightOnly => vec![Mode::Light],
            Variants::DarkOnly => vec![Mode::Dark],
        };
        for mode in modes {
            let appearance =
                Appearance { mode, contrast: Contrast::Standard, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false };
            for app in std::iter::once(None).chain(theme.apps.keys().map(Some)) {
                let c = resolve(theme, appearance, app).tokens.color;
                let layers = std::iter::once(theme.pins.get(mode)).chain(app.map(|app| theme.apps[app].pins.get(mode)));
                let set: Vec<ColorToken> = layers.flat_map(|pins| pins.colors.keys().chain(pins.refs.keys()).copied()).collect();
                let pinned = |t: ColorToken| set.contains(&t);
                let l = |x: craft_theme::color::Rgba| x.to_oklch().l;
                for (rest, hover, pressed, text) in triples {
                    let who = format!("{} {mode:?} {app:?} {}", theme.name, rest.path());
                    let (rest, hover, pressed, text) = (c.get(rest), (hover, c.get(hover)), (pressed, c.get(pressed)), c.get(text));
                    assert!(pinned(hover.0) || (l(hover.1) - l(rest)).abs() >= HOVER_MIN, "{who}: hover barely differs from rest");
                    assert!(pinned(pressed.0) || (l(pressed.1) - l(rest)).abs() >= PRESSED_MIN, "{who}: pressed barely differs from rest");
                    for (state, fill) in [("rest", rest), ("hover", hover.1), ("pressed", pressed.1)] {
                        let ratio = contrast_ratio(text, fill);
                        assert!(ratio >= 4.5, "{who}: the text on {state} is {ratio:.2}");
                    }
                }
            }
        }
    }
}

/// A user asking why the hover fill differs from rest is told which token it starts from and how much
/// lightness it moves at least; the floor shown is the one the colour is held to.
#[test]
fn explaining_fill_hover_names_its_base_and_the_lightness_floor() {
    use craft_theme::{ColorSource, ColorToken, explain};
    let theme = builtins().iter().find(|t| t.variants != Variants::LightOnly).unwrap();
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false };
    let e = explain(theme, appearance, None);
    let origin = e.color(ColorToken::AccentFillHover).unwrap();
    let ColorSource::ShiftedFrom { min, .. } = origin.source else { panic!("hover is a shifted colour: {:?}", origin.source) };
    let words = origin.source_words();
    assert!(words.contains(ColorToken::AccentFill.path()), "names the base token: {words}");
    assert!(words.contains(&min.to_string()), "names the floor {min}: {words}");
}

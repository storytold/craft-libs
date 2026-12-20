//! Clearing a pin after a green Neutral seed leaves the surfaces derived from the seed, never black.

use craft_theme::edit::{Edit, PinSlot, Seed, apply};
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, builtins, explain};

#[test]
fn clearing_a_surface_pin_after_a_green_neutral_seed_is_not_black() {
    let green = Rgba::rgb(0x2e, 0x8b, 0x57);
    let surfaces = [ColorToken::SurfacePanel, ColorToken::SurfaceRaised, ColorToken::SurfaceSunken, ColorToken::SurfaceBackground];
    for name in ["Pro", "Graphite", "Studio"] {
        let theme = builtins().iter().find(|t| t.name == name).expect("built-in");
        for mode in [Mode::Light, Mode::Dark] {
            let seeded = apply(theme, &Edit::SetSeed { seed: Seed::Neutral, color: green }).expect("a valid seed");
            let appearance =
                Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
            for token in surfaces {
                let cleared = apply(&seeded, &Edit::ClearPin { slot: PinSlot::theme(), mode, token }).expect("a valid reset");
                let value = explain(&cleared, appearance, None).color(token).expect("explained").value;
                assert!(value.to_oklch().l > 0.04, "{name} {mode:?} {token:?} is {value:?}");
            }
        }
    }
}

#[test]
fn every_classic_surface_pin_can_be_reset() {
    let classic = builtins().iter().find(|t| t.name == "Classic").expect("built-in");
    for token in [ColorToken::SurfacePanel, ColorToken::SurfaceBackground, ColorToken::SurfaceKnob, ColorToken::SurfaceRaised] {
        for mode in [Mode::Light, Mode::Dark] {
            let reset = apply(classic, &Edit::ClearPin { slot: PinSlot::theme(), mode, token });
            assert!(reset.is_ok(), "resetting {token:?} in {mode:?}: {reset:?}");
        }
    }
}

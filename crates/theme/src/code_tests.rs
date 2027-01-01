#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::code::{moved_code, rule_step, source_code, step_code};
use crate::edit::{Edit, PinSlot, apply};
use crate::{Appearance, ColorToken, Contrast, Explained, Mode, Rgba, Size, TextSize, ThemeDef, explain, format};

/// A library theme with both modes and no pins.
const TWO_MODES: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"trial-theme","name":"Trial","comment":"kept by every write","variants":"both",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

fn two_modes() -> ThemeDef {
    format::parse(TWO_MODES.as_bytes()).expect("the trial theme parses").theme
}

fn explained(theme: &ThemeDef, mode: Mode) -> Explained {
    explain(theme, Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }, None)
}

#[test]
fn source_codes_read_as_steps_roles_and_hex() {
    let theme = two_modes();
    let code = |theme: &ThemeDef, token: ColorToken| {
        source_code(explained(theme, Mode::Dark).colors.iter().find(|origin| origin.token == token).expect("the role is explained")).code
    };
    let step = code(&theme, ColorToken::StateSelected);
    assert!(step.starts_with("neutral-") || step.starts_with("accent-"), "a role on a scale reads as its step, not {step}");
    let color = Rgba::rgb(0x3A, 0x3A, 0x3A);
    let by_hand = apply(&theme, &Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color }).expect("valid");
    assert!(code(&by_hand, ColorToken::SurfacePanel).eq_ignore_ascii_case("#3A3A3A"));
    let followed = apply(
        &theme,
        &Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfaceRaised, target: ColorToken::StateSelected },
    )
    .expect("valid");
    assert_eq!(code(&followed, ColorToken::SurfaceRaised), "state.selected");
}

#[test]
fn a_role_the_contrast_pass_moved_reads_from_its_step_to_the_step_it_landed_on() {
    let mut moved = 0;
    for theme in crate::builtins() {
        for mode in [Mode::Light, Mode::Dark] {
            let explained = explained(theme, mode);
            for origin in explained.colors.iter().filter(|origin| origin.contrast_move.is_some()) {
                let Some((seed, from)) = rule_step(origin.source) else { continue };
                let code = moved_code(origin, &explained.ramps).expect("a moved role with a step has a code");
                assert!(code.starts_with(&step_code(seed, from)), "{} reads {code}", origin.token.path());
                moved += 1;
            }
        }
    }
    assert!(moved > 0, "some built-in role is moved by the pass");
}

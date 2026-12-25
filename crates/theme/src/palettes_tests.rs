use super::palettes::{Brightness, Scheme, apply_corners, definition};
use super::*;
use std::collections::BTreeSet;

/// The palette/corner assertions from VectorCraft's Preferences regression now exercise the
/// shared resolver directly, at both densities. Preferences selection stays an application test.
#[test]
fn quiet_resolves_the_moved_palette_and_corner_scale_at_every_brightness() {
    for (brightness, panel, field) in [
        (Brightness::Dark, 0x151618, 0x0f1012),
        (Brightness::MediumDark, 0x1d1e21, 0x16171a),
        (Brightness::MediumLight, 0xe5e7ea, 0xdadde1),
        (Brightness::Light, 0xf3f4f6, 0xe9ebee),
    ] {
        for size in [Size::Compact, Size::Comfortable] {
            let mode = if matches!(brightness, Brightness::Dark | Brightness::MediumDark) { Mode::Dark } else { Mode::Light };
            let appearance = Appearance { mode, contrast: Contrast::Standard, size, text_size: TextSize::default(), reduced_motion: false };
            let mut sizes = AppSizes::default();
            apply_corners(Scheme::Quiet, &mut sizes);
            let actual = resolve_sized(&definition(Scheme::Quiet, brightness), appearance, None, &sizes).tokens;
            let rgb = |v: u32| Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
            assert_eq!(actual.color.surface.panel, rgb(panel), "{brightness:?} {size:?}");
            assert_eq!(actual.color.surface.chrome, rgb(panel), "{brightness:?} {size:?}: one chrome surface");
            assert_eq!(actual.color.surface.sunken, rgb(field), "{brightness:?} {size:?}: inset fields");
            let r = actual.shape.radius;
            assert_eq!((r.sm, r.control, r.surface, r.window), (4.0, 8.0, 14.0, 14.0), "{brightness:?} {size:?}");
        }
    }
}

/// Applying only the corner scale must not replace a host's production sizes, spacing or type.
#[test]
fn palette_corners_preserve_the_hosts_other_size_overrides() {
    let mut original = AppSizes::default();
    original.all.insert("size.control.md".into(), SizeValue::Number(37.0));
    original.compact.insert("size.button".into(), SizeValue::Number(41.0));
    original.comfortable.insert("size.button".into(), SizeValue::Number(55.0));
    for scheme in [Scheme::Flat, Scheme::Quiet] {
        let theme = definition(scheme, Brightness::MediumDark);
        let mut sizes = original.clone();
        apply_corners(scheme, &mut sizes);
        for size in [Size::Compact, Size::Comfortable] {
            let appearance =
                Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size, text_size: TextSize::default(), reduced_motion: false };
            let before = resolve_sized(&theme, appearance, None, &original).tokens;
            let after = resolve_sized(&theme, appearance, None, &sizes).tokens;
            assert_eq!(after.size, before.size, "{scheme:?} {size:?}");
            assert_eq!(after.space, before.space, "{scheme:?} {size:?}");
            assert_eq!(after.typography, before.typography, "{scheme:?} {size:?}");
            assert_eq!(after.stroke, before.stroke, "{scheme:?} {size:?}");
            assert_eq!(after.shape.radius.panel, 0.0, "{scheme:?} {size:?}: docked panels stay square");
            assert!(after.shape.radius.control > 0.0);
            assert!(after.shape.radius.surface > after.shape.radius.control);
            assert_eq!(after.shape.radius.surface, after.shape.radius.window);
            assert_eq!(after.shape.radius.control, after.shape.radius.button);
        }
    }
}

const SCHEMES: [Scheme; 2] = [Scheme::Flat, Scheme::Quiet];
const BRIGHTNESSES: [Brightness; 4] = [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light];

/// The appearance a definition is made for: its own mode, at the given contrast.
fn appearance(brightness: Brightness, contrast: Contrast) -> Appearance {
    let mode = if matches!(brightness, Brightness::Dark | Brightness::MediumDark) { Mode::Dark } else { Mode::Light };
    Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false }
}

/// The palettes are deliberately soft: `ContrastIntent::Low` on all eight, and a Standard-contrast
/// resolve fails only the known pinned pairs. A pair outside the set below (a new typo in a tone,
/// or a pin that was not soft before) fails this test instead of passing unnoticed.
#[test]
fn the_palettes_are_marked_soft_and_fail_only_the_known_pinned_pairs() {
    use ColorToken as C;
    // The control edge and the accent text are pinned to the button edge and the accent, which are
    // under 3:1 and 4.5:1 on several surfaces; the muted text (also the faint text) is a hair under
    // 4.5:1 on the pressed fill of Flat's medium dark and light tones.
    let known = |check: &ContrastCheck| match check.fg {
        C::LineMark | C::AccentText => true,
        C::TextMuted | C::TextFaint => check.bg == C::StatePressed,
        _ => false,
    };
    for scheme in SCHEMES {
        for brightness in BRIGHTNESSES {
            let theme = definition(scheme, brightness);
            let name = theme.id.as_str().to_owned();
            assert_eq!(theme.contrast_intent, ContrastIntent::Low, "{name}");
            let resolved = resolve(&theme, appearance(brightness, Contrast::Standard), None);
            assert_eq!(resolved.contrast_intent, ContrastIntent::Low, "{name}: the picker's label");
            let unknown: Vec<_> = resolved.warnings.iter().filter(|check| !known(check)).collect();
            assert!(unknown.is_empty(), "{name}: {unknown:?}");
            // Soft is the author's colours kept, not fixed: the control edge is still reported.
            let failing: BTreeSet<_> = resolved.warnings.iter().map(|check| check.fg).collect();
            assert!(failing.contains(&C::LineMark), "{name}: {failing:?}");
            let high = resolve(&theme, appearance(brightness, Contrast::High), None);
            assert!(high.warnings.is_empty(), "{name}: high contrast fixes every colour: {:?}", high.warnings);
        }
    }
}

/// Each of the eight ids parses: `theme_id` falls back to the suite default on a malformed id,
/// which would give two definitions one id and no error.
#[test]
fn the_eight_theme_ids_are_their_own_and_distinct() {
    let mut seen = BTreeSet::new();
    for scheme in SCHEMES {
        for brightness in BRIGHTNESSES {
            let id = definition(scheme, brightness).id.as_str().to_owned();
            assert!(ThemeId::parse(&id).is_ok(), "{id} does not parse");
            assert_ne!(id, ThemeId::suite_default().as_str(), "{scheme:?} {brightness:?} fell back to the suite default");
            assert!(id.starts_with("vectorcraft."), "{id}: saved preferences name the id");
            assert!(seen.insert(id.clone()), "{id} is used twice");
        }
    }
    assert_eq!(seen.len(), 8);
}

/// Flat resolves at every brightness, not only the medium dark tone: a hex typo in one tone's
/// pins shows here, as the Quiet test above does for Quiet. Flat keeps the chrome and the panel
/// apart, which Quiet does not.
#[test]
fn flat_resolves_the_moved_palette_at_every_brightness() {
    for (brightness, chrome, panel, field) in [
        (Brightness::Dark, 0x131416, 0x18191b, 0x212226),
        (Brightness::MediumDark, 0x1a1b1e, 0x1f2023, 0x28292d),
        (Brightness::MediumLight, 0xdddfe2, 0xe6e7ea, 0xdadcdf),
        (Brightness::Light, 0xedeef0, 0xf5f5f6, 0xeaebed),
    ] {
        let rgb = |v: u32| Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let color = resolve(&definition(Scheme::Flat, brightness), appearance(brightness, Contrast::Standard), None).tokens.color;
        assert_eq!(color.surface.chrome, rgb(chrome), "{brightness:?}");
        assert_eq!(color.surface.panel, rgb(panel), "{brightness:?}");
        assert_eq!(color.surface.sunken, rgb(field), "{brightness:?}: inset fields");
        assert_ne!(color.surface.chrome, color.surface.panel, "{brightness:?}: separate chrome and panel surfaces");
    }
}

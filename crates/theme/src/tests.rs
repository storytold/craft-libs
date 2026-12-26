#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

/// A lightness search stops where the contrast test flips, which for a colour with any residual
/// tint lies between the points where its channels round to their next 8-bit value.
#[test]
fn contrast_moves_keep_greys_neutral() {
    let is_grey = |c: Rgba| c.0[0] == c.0[1] && c.0[1] == c.0[2];
    for fg in (0..=255u8).step_by(3) {
        for bg in [0x00, 0x28, 0x42, 0x53, 0x80, 0xd6, 0xe2, 0xf0, 0xff] {
            let (fg, bg) = (Rgba::rgb(fg, fg, fg), Rgba::rgb(bg, bg, bg));
            for min in [3.0, 4.5, 7.0] {
                let out = ensure_contrast(fg, bg, min);
                assert!(is_grey(out), "{fg:?} on {bg:?} at {min}: {out:?}");
            }
        }
    }
}

/// A translucent colour is measured as it shows over its background: one that reads there stays, one that is too faint
/// moves as the opaque colour it shows as, and a clear one, which draws nothing, stays clear.
#[test]
fn a_translucent_colour_is_measured_and_moved_as_it_shows() {
    for (ink, bg) in [(Rgba::WHITE, Rgba::BLACK), (Rgba::BLACK, Rgba::WHITE)] {
        let (reads, faint, clear) = (ink.with_alpha(0xe0), ink.with_alpha(0x40), ink.with_alpha(0));
        assert_eq!(ensure_contrast(reads, bg, 4.5), reads, "{reads:?} reads on {bg:?} as it is");
        assert_eq!(ensure_contrast(clear, bg, 4.5), clear, "a clear colour stays clear on {bg:?}");
        let moved = ensure_contrast(faint, bg, 4.5);
        assert_eq!(moved, ensure_contrast(over(faint, bg), bg, 4.5), "{faint:?} on {bg:?} moves as the colour it shows as");
        assert_eq!(moved.a(), u8::MAX, "{moved:?} is opaque");
        assert!(contrast_ratio(moved, bg) >= 4.5, "{moved:?} reads on {bg:?}");
        assert_ne!(moved, ink, "a quiet ink moves no further than it has to");
    }
}

#[test]
fn non_text_contrast_min_matches_theme_values() {
    assert_eq!(non_text_contrast_min(Contrast::Standard), 3.0);
    assert_eq!(non_text_contrast_min(Contrast::High), 4.5);
}

/// A user's accent over each built-in theme, in each mode and contrast and for each app the theme overrides, gives
/// the accent fill its own colour even where the theme fixes the fill, and fails no contrast pair the theme alone
/// passes.
#[test]
fn an_accent_over_a_theme_takes_its_fill_and_fails_no_pair_the_theme_passes() {
    use std::collections::BTreeSet;
    let failing = |resolved: &Resolved| resolved.warnings.iter().map(|check| (check.fg, check.bg)).collect::<BTreeSet<_>>();
    let seeds = [Rgba::rgb(0xff, 0xd8, 0x00), Rgba::rgb(0x12, 0x18, 0x60), Rgba::rgb(0xd0, 0x20, 0x30)];
    for theme in builtins() {
        for app in std::iter::once(None).chain(theme.apps.keys().map(Some)) {
            for (mode, contrast) in
                [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High), (Mode::Dark, Contrast::High)]
            {
                let appearance = Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
                let own = failing(&resolve(theme, appearance, app));
                let fills: Vec<Rgba> = seeds
                    .iter()
                    .map(|&seed| {
                        let accented = resolve(&theme.with_accent(seed), appearance, app);
                        let new: Vec<_> = failing(&accented).difference(&own).copied().collect();
                        assert!(new.is_empty(), "{} {app:?} {mode:?} {contrast:?} with accent {seed:?} fails {new:?}", theme.id.as_str());
                        accented.tokens.color(ColorToken::AccentIndicator)
                    })
                    .collect();
                assert!(fills[0] != fills[1], "{} {app:?} {mode:?} {contrast:?}: the fill follows the accent: {fills:?}", theme.id.as_str());
            }
        }
    }
}

/// A user's accent leaves a theme's pinned pointer colour as it is, and an unpinned one follows `overlay.stroke` to the
/// new accent.
#[test]
fn an_accent_over_a_theme_keeps_its_pinned_cursor_colour() {
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let seed = Rgba::rgb(0x12, 0x80, 0x30);
    let vectorcraft = builtins().iter().find(|t| t.id.as_str() == "craft.vectorcraft-modern").unwrap();
    let pinned = resolve(&vectorcraft.with_accent(seed), appearance, None).tokens;
    assert_eq!(pinned.color(ColorToken::OverlayCursor), Rgba::WHITE, "the theme's pin stays");
    let pro = builtins().iter().find(|t| t.id.as_str() == "craft.pro").unwrap();
    let (before, after) = (resolve(pro, appearance, None).tokens, resolve(&pro.with_accent(seed), appearance, None).tokens);
    assert_eq!(after.color(ColorToken::OverlayCursor), after.color(ColorToken::OverlayStroke), "an unpinned cursor follows the stroke");
    assert_ne!(after.color(ColorToken::OverlayCursor), before.color(ColorToken::OverlayCursor), "and with it the new accent");
}

/// A user's accent leaves an app's pinned draft ink as it is (FilmCraft's drags draw their drafts in a fixed ink, not an
/// accent shade), and an unpinned one follows `overlay.line` to the new accent.
#[test]
fn an_accent_over_a_theme_keeps_an_app_s_pinned_ghost_ink() {
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let seed = Rgba::rgb(0x12, 0x80, 0x30);
    let pro = builtins().iter().find(|t| t.id.as_str() == "craft.pro").unwrap();
    let app = pro.apps.keys().find(|app| app.as_str() == "filmcraft").unwrap();
    let (before, after) = (resolve(pro, appearance, Some(app)).tokens, resolve(&pro.with_accent(seed), appearance, Some(app)).tokens);
    assert_ne!(after.color(ColorToken::OverlayLine), before.color(ColorToken::OverlayLine), "the accent moved the line");
    assert_eq!(after.color(ColorToken::OverlayGhost), before.color(ColorToken::OverlayGhost), "the app's pin stays");
    let plain = resolve(&pro.with_accent(seed), appearance, None).tokens;
    assert_eq!(plain.color(ColorToken::OverlayGhost), plain.color(ColorToken::OverlayLine), "an unpinned ghost follows the line");
}

/// A user's accent leaves an app's pinned caret ink as it is (FilmCraft's text caret on the picture is white, not an
/// accent shade), and an unpinned one follows `overlay.stroke`.
#[test]
fn an_accent_over_a_theme_keeps_an_app_s_pinned_caret_ink() {
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let seed = Rgba::rgb(0x12, 0x80, 0x30);
    let pro = builtins().iter().find(|t| t.id.as_str() == "craft.pro").unwrap();
    let app = pro.apps.keys().find(|app| app.as_str() == "filmcraft").unwrap();
    let (before, after) = (resolve(pro, appearance, Some(app)).tokens, resolve(&pro.with_accent(seed), appearance, Some(app)).tokens);
    assert_ne!(after.color(ColorToken::OverlayStroke), before.color(ColorToken::OverlayStroke), "the accent moved the overlay stroke");
    assert_eq!(after.color(ColorToken::OverlayCaret), before.color(ColorToken::OverlayCaret), "the app's pin stays");
    let plain = resolve(&pro.with_accent(seed), appearance, None).tokens;
    assert_eq!(plain.color(ColorToken::OverlayCaret), plain.color(ColorToken::OverlayStroke), "an unpinned caret follows the stroke");
}

/// Accent edits of single-mode themes remain valid files.
#[test]
fn an_accent_over_a_dark_only_theme_stays_writable() {
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.solarized-dark").unwrap();
    let accented = theme.with_accent(Rgba::rgb(0x12, 0x80, 0x30));
    let file = format::to_file(&accented).expect("the single-mode theme stays valid");
    assert!(format::write(&file).is_ok());
}

/// MaterialCraft's authored light accent remains readable on its pinned panel.
#[test]
fn materialcraft_modern_medium_light_accent_meets_panel_contrast() {
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.vectorcraft-modern-medium").unwrap();
    let app = theme.apps.keys().find(|app| app.as_str() == "materialcraft").unwrap();
    let appearance =
        Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let tokens = resolve(theme, appearance, Some(app)).tokens;
    assert!(contrast_ratio(tokens.color(ColorToken::AccentText), tokens.color(ColorToken::SurfacePanel)) >= 4.5);
}

/// MaterialCraft's hover and pressed accents follow its teal accent, not the theme's orange seed they would derive
/// from, and text on them stays readable.
#[test]
fn materialcraft_hover_and_pressed_accents_follow_its_teal() {
    for id in ["craft.vectorcraft-modern", "craft.vectorcraft-modern-medium"] {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap();
        let app = theme.apps.keys().find(|app| app.as_str() == "materialcraft").unwrap();
        for mode in [Mode::Light, Mode::Dark] {
            let appearance =
                Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            let tokens = resolve(theme, appearance, Some(app)).tokens;
            for token in [ColorToken::AccentIndicatorHover, ColorToken::AccentIndicatorPressed] {
                let [r, g, b, _] = tokens.color(token).0;
                assert!(b > r && g > r, "{id} {mode:?} {token:?} is teal, not the orange seed: {r},{g},{b}");
                let ratio = contrast_ratio(tokens.color(ColorToken::TextOnAccentIndicator), tokens.color(token));
                assert!(ratio >= 4.5, "{id} {mode:?} text on {token:?}: {ratio:.2}");
            }
        }
    }
}

/// VectorCraft's Classic themes select text in a field with a fill that stands out from the field (at least 1.5:1
/// against it, where the shared derivation gives about 1.3:1; in high-contrast dark, where the derivation already gives
/// about 1.8:1, at least 1.8:1 for ArtCraft and 1.7:1 for Pro) and keeps the selected text readable on it. Other apps
/// keep the theme's own selection.
#[test]
fn vectorcraft_classic_text_selection_stands_out_from_the_field() {
    for id in ["craft.artcraft", "craft.pro", "craft.pro-light-gray"] {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap();
        let app = theme.apps.keys().find(|app| app.as_str() == "vectorcraft").unwrap();
        let other = theme.apps.keys().find(|app| app.as_str() == "photocraft").unwrap();
        let modes = match theme.variants {
            Variants::Both => vec![Mode::Light, Mode::Dark],
            Variants::LightOnly => vec![Mode::Light],
            Variants::DarkOnly => vec![Mode::Dark],
        };
        for mode in modes {
            for contrast in [Contrast::Standard, Contrast::High] {
                let appearance = Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
                let tokens = resolve(theme, appearance, Some(app)).tokens;
                let field = tokens.color(ColorToken::SurfaceSunken);
                let shown = over(tokens.color(ColorToken::StateTextSelection), field);
                let apart = contrast_ratio(shown, field);
                let least = match (id, mode, contrast) {
                    ("craft.artcraft", Mode::Dark, Contrast::High) => 1.8,
                    (_, Mode::Dark, Contrast::High) => 1.7,
                    _ => 1.5,
                };
                assert!(apart >= least, "{id} {mode:?} {contrast:?}: the selection against the field: {apart:.2}, field={field:?}, shown={shown:?}");
                let ink = contrast_ratio(tokens.color(ColorToken::StateTextSelectionInk), shown);
                assert!(ink >= text_contrast_min(contrast), "{id} {mode:?} {contrast:?}: selected text: {ink:.2}");
                let (plain, others) = (resolve(theme, appearance, None).tokens, resolve(theme, appearance, Some(other)).tokens);
                assert_eq!(others.color(ColorToken::StateTextSelection), plain.color(ColorToken::StateTextSelection), "{id} {mode:?}");
            }
        }
    }
}

/// FilmCraft's dark Studio draws its info tone in its own blue accent family, as its production event glyphs were, not
/// in the theme's lavender info seed; its info ink stays readable on the panel and its solid carries text.
#[test]
fn filmcraft_studio_dark_info_tone_follows_its_blue_accent() {
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.studio").unwrap();
    let app = theme.apps.keys().find(|app| app.as_str() == "filmcraft").unwrap();
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let (own, plain) = (resolve(theme, appearance, Some(app)).tokens, resolve(theme, appearance, None).tokens);
    for token in [ColorToken::StatusInfoText, ColorToken::StatusInfoOnNeutral, ColorToken::StatusInfoSolid, ColorToken::StatusInfoSolidPressed] {
        let [r, g, b, _] = own.color(token).0;
        assert!(b > g && g > r, "{token:?} is blue, not the lavender seed: {r},{g},{b}");
        assert_ne!(own.color(token), plain.color(token), "{token:?} differs from the theme's own info");
    }
    assert!(contrast_ratio(own.color(ColorToken::StatusInfoText), own.color(ColorToken::SurfacePanel)) >= 4.5);
    for solid in [ColorToken::StatusInfoSolid, ColorToken::StatusInfoSolidHover, ColorToken::StatusInfoSolidPressed] {
        assert!(contrast_ratio(own.color(ColorToken::TextOnStatus), own.color(solid)) >= 4.5, "text on {solid:?}");
    }
}

/// FilmCraft's dark Studio lifts every second row of a striped list on a solid band, as its production lists were
/// (row 1780): the band shows on a sunken well and on a panel alike, and a hovered or selected band row still stands
/// out from it.
#[test]
fn filmcraft_studio_dark_stripe_is_a_solid_band_between_its_surfaces_and_its_hover() {
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.studio").unwrap();
    let app = theme.apps.keys().find(|app| app.as_str() == "filmcraft").unwrap();
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let own = resolve(theme, appearance, Some(app)).tokens;
    let level = |token: ColorToken| {
        let [r, g, b, a] = own.color(token).0;
        (u32::from(r) + u32::from(g) + u32::from(b), a)
    };
    let (stripe, alpha) = level(ColorToken::StateStripe);
    assert_eq!(alpha, level(ColorToken::SurfaceSunken).1, "the band is as solid as the well it lies on");
    for surface in [ColorToken::SurfaceSunken, ColorToken::SurfacePanel] {
        assert!(stripe > level(surface).0, "the band is lighter than {surface:?}");
    }
    for state in [ColorToken::StateHover, ColorToken::StateSelected] {
        assert!(level(state).0 > stripe, "{state:?} is lighter than the band");
    }
}

/// FilmCraft's own blocks keep its plain sliders' knob round, as its production sliders were; its faders take the tab
/// cap by asking for it (`SliderThumb::Cap`), so an app shape that made every knob a tab would cap every slider.
#[test]
fn filmcraft_blocks_leave_its_plain_sliders_a_round_knob() {
    for id in ["craft.pro", "craft.studio"] {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap();
        let app = theme.apps.keys().find(|app| app.as_str() == "filmcraft").unwrap();
        for mode in [Mode::Light, Mode::Dark] {
            let appearance =
                Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            assert_eq!(resolve(theme, appearance, Some(app)).tokens.shape.knob, KnobShape::Round, "{id} {mode:?}");
        }
    }
}

/// PhotoCraft's themes draw a painted pointer's marks and a tool's icon in the handles' fill, as tool pointers were
/// drawn before `overlay.cursor` followed the overlay stroke, in each mode, contrast and under a user's accent, and the
/// colour passes its contrast pair on the halo.
#[test]
fn photocraft_paints_its_pointers_in_the_handle_fill() {
    let app = AppId::parse("photocraft").unwrap();
    let ids = [
        "craft.pro",
        "craft.artcraft",
        "craft.pro-light-gray",
        "craft.studio",
        "craft.classic",
        "craft.solarized-dark",
        "craft.adwaita",
        "craft.breeze",
        "craft.soft",
    ];
    for id in ids {
        let theme = builtins().iter().find(|theme| theme.id.as_str() == id).unwrap();
        let modes = match theme.variants {
            Variants::Both => vec![Mode::Light, Mode::Dark],
            Variants::LightOnly => vec![Mode::Light],
            Variants::DarkOnly => vec![Mode::Dark],
        };
        for mode in modes {
            for contrast in [Contrast::Standard, Contrast::High] {
                let appearance = Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
                for def in [theme.clone(), theme.with_accent(Rgba::rgb(0x12, 0x80, 0x30))] {
                    let r = resolve(&def, appearance, Some(&app));
                    let overlay = r.tokens.color.overlay;
                    assert_eq!(overlay.cursor, overlay.handle_fill, "{id} {mode:?} {contrast:?}: the pointer is drawn in the handle fill");
                    let missed: Vec<_> = r.warnings.iter().filter(|w| w.fg == ColorToken::OverlayCursor).collect();
                    assert!(missed.is_empty(), "{id} {mode:?} {contrast:?}: {missed:?}");
                }
            }
        }
    }
}

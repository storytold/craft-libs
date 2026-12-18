//! The primary role (`surface.primary`, `text.on_primary`, `line.primary_edge`): it is the accent fill pair in
//! every theme that does not set it, and a theme that sets it changes primary buttons only.

use craft_theme::contrast::contrast_ratio;
use craft_theme::palettes::{Brightness, Scheme, definition};
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeDef, Variant, Variants, builtins, resolve};

const PRIMARY_ROLE: [ColorToken; 6] = [
    ColorToken::SurfacePrimary,
    ColorToken::SurfacePrimaryHover,
    ColorToken::SurfacePrimaryPressed,
    ColorToken::SurfacePrimaryDisabled,
    ColorToken::TextOnPrimary,
    ColorToken::LinePrimaryEdge,
];

fn appearance(mode: Mode, contrast: Contrast) -> Appearance {
    Appearance { mode, contrast, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false }
}

fn modes(theme: &ThemeDef) -> Vec<Mode> {
    match theme.variants {
        Variants::Both => vec![Mode::Light, Mode::Dark],
        Variants::LightOnly => vec![Mode::Light],
        Variants::DarkOnly => vec![Mode::Dark],
    }
}

/// Whether any layer of `theme` sets a token of the primary role.
fn sets_primary(theme: &ThemeDef) -> bool {
    let layers = [&theme.pins, &theme.high_contrast].into_iter().chain(theme.apps.values().flat_map(|app| [&app.pins, &app.high_contrast]));
    layers
        .flat_map(|layer| [&layer.light, &layer.dark])
        .any(|pins| PRIMARY_ROLE.iter().any(|t| pins.colors.contains_key(t) || pins.refs.contains_key(t)))
}

/// A theme that sets no primary role draws its primary button as the solid accent, in every mode, contrast and app
/// section, the pinned accent fills of Pro, Breeze, Soft and the palettes included.
#[test]
fn primary_is_the_solid_accent_where_the_theme_sets_no_primary_role() {
    let palettes = [Scheme::Flat, Scheme::Quiet]
        .into_iter()
        .flat_map(|scheme| [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light].map(|b| definition(scheme, b)));
    let themes: Vec<ThemeDef> = builtins().iter().cloned().chain(palettes.map(|t| (*t).clone())).filter(|t| !sets_primary(t)).collect();
    assert!(themes.len() > 20, "the built-ins and palettes: {}", themes.len());
    for theme in &themes {
        let apps: Vec<Option<&craft_theme::AppId>> = std::iter::once(None).chain(theme.apps.keys().map(Some)).collect();
        for mode in modes(theme) {
            for contrast in [Contrast::Standard, Contrast::High] {
                for &app in &apps {
                    let tokens = resolve(theme, appearance(mode, contrast), app).tokens;
                    let who = format!("{} {mode:?} {contrast:?} {app:?}", theme.name);
                    assert_eq!(
                        Variant::PRIMARY.resolve(&tokens),
                        Variant::look(Emphasis::Solid, Tone::Accent).resolve(&tokens),
                        "{who}: the primary look is the solid accent"
                    );
                    let c = &tokens.color;
                    assert_eq!(
                        [c.surface.primary, c.surface.primary_hover, c.surface.primary_pressed, c.text.on_primary],
                        [c.accent.fill, c.accent.fill_hover, c.accent.fill_pressed, c.text.on_accent_fill],
                        "{who}: the primary tokens are the fill pair"
                    );
                    assert_eq!(c.line.primary_edge.a(), 0, "{who}: no ring");
                }
            }
        }
    }
}

/// A theme that sets only the primary fill recolours primary buttons, keeps solid accents (badges, progress, on
/// states) as they were, and derives the rest of the role from the fill: text that reads on it, hover and press
/// that show, and a disabled fill unlike the enabled one.
#[test]
fn a_theme_that_sets_the_primary_fill_changes_primary_buttons_only() {
    let base = builtins().iter().find(|t| t.id.to_string() == "craft.graphite").expect("Graphite is a built-in").clone();
    for (mode, fill) in [(Mode::Light, Rgba::rgb(0xe0, 0xd2, 0x4a)), (Mode::Dark, Rgba::rgb(0x1e, 0x7a, 0x3c))] {
        let mut theme = base.clone();
        let pins = match mode {
            Mode::Light => &mut theme.pins.light,
            Mode::Dark => &mut theme.pins.dark,
        };
        pins.colors.insert(ColorToken::SurfacePrimary, fill);
        let before = resolve(&base, appearance(mode, Contrast::Standard), None).tokens;
        let after = resolve(&theme, appearance(mode, Contrast::Standard), None).tokens;
        let solid = Variant::look(Emphasis::Solid, Tone::Accent);
        assert_eq!(solid.resolve(&after), solid.resolve(&before), "{mode:?}: the solid accent stays");
        let primary = Variant::PRIMARY.resolve(&after);
        assert_eq!(primary.fill.rest, fill, "{mode:?}: the primary button takes the fill");
        let l = |x: Rgba| x.to_oklch().l;
        assert!((l(primary.fill.hover) - l(fill)).abs() >= 0.05, "{mode:?}: hover shows");
        assert!((l(primary.fill.pressed) - l(fill)).abs() >= 0.08, "{mode:?}: press shows");
        for (state, bg) in [("rest", primary.fill.rest), ("hover", primary.fill.hover), ("pressed", primary.fill.pressed)] {
            let ratio = contrast_ratio(primary.text.rest, bg);
            assert!(ratio >= 4.5, "{mode:?}: text on {state} is {ratio:.2}:1");
        }
        assert!(contrast_ratio(primary.fill.disabled, fill) >= 1.5, "{mode:?}: disabled is unlike enabled");
        assert_eq!(primary.edge, None, "{mode:?}: no ring");
    }
}

/// A theme that sets a ring gives the primary look an edge in the ring's colour, the disabled ink while disabled.
#[test]
fn a_primary_ring_is_the_primary_looks_edge() {
    let classic = builtins().iter().find(|t| t.id.to_string() == "craft.classic").expect("Classic is a built-in");
    let tokens = resolve(classic, appearance(Mode::Light, Contrast::Standard), None).tokens;
    let edge = Variant::PRIMARY.resolve(&tokens).edge.expect("Classic frames its primary button");
    assert_eq!([edge.rest, edge.hover, edge.pressed], [tokens.color.text.normal; 3]);
    assert_eq!(edge.disabled, tokens.color.text.disabled);
    assert_eq!(Variant::look(Emphasis::Solid, Tone::Accent).resolve(&tokens).edge, None, "solid accents have none");
}

/// A user's accent recolours Classic's accent roles (selection, badges) and leaves its primary buttons as the theme set
/// them: grey with black text.
#[test]
fn a_users_accent_leaves_classics_primary_buttons_grey() {
    let classic = builtins().iter().find(|t| t.id.as_str() == "craft.classic").unwrap();
    let plum = Rgba::rgb(0x8e, 0x24, 0xaa);
    let own = classic.with_accents(craft_theme::AccentSeeds { light: plum, dark: plum });
    let shown = |theme: &ThemeDef| resolve(theme, appearance(Mode::Light, Contrast::Standard), None).tokens;
    let (before, after) = (shown(classic), shown(&own));
    for token in [
        ColorToken::SurfacePrimary,
        ColorToken::SurfacePrimaryHover,
        ColorToken::SurfacePrimaryPressed,
        ColorToken::SurfacePrimaryDisabled,
        ColorToken::TextOnPrimary,
        ColorToken::LinePrimaryEdge,
    ] {
        assert_eq!(after.color(token), before.color(token), "{} keeps Classic's value under a user's accent", token.path());
    }
    for token in [ColorToken::AccentIndicator, ColorToken::AccentFill, ColorToken::StateSelected] {
        assert_ne!(after.color(token), before.color(token), "{} takes the user's accent", token.path());
    }
}

/// Studio's primary buttons are monochrome (near black in light mode, near white in dark), and stay so under a user's
/// accent, text included, while its accent fills (badges, avatars, the menu lead row) are the purple accent under white
/// text. Its FilmCraft section draws primary buttons in FilmCraft's accent fill, and under a user's accent in the user's.
#[test]
fn studio_has_monochrome_primary_buttons_and_a_coloured_accent_fill() {
    let studio = builtins().iter().find(|t| t.id.as_str() == "craft.studio").expect("Studio is a built-in");
    let plum = Rgba::rgb(0x8e, 0x24, 0xaa);
    let own = studio.with_accents(craft_theme::AccentSeeds { light: plum, dark: plum });
    let shown =
        |theme: &ThemeDef, mode: Mode, app: Option<&craft_theme::AppId>| resolve(theme, appearance(mode, Contrast::Standard), app).tokens.color;
    for mode in [Mode::Light, Mode::Dark] {
        let (c, mine) = (shown(studio, mode, None), shown(&own, mode, None));
        assert!(c.surface.primary.to_oklch().c < 0.02, "{mode:?}: the primary fill is grey");
        assert!(c.accent.fill.to_oklch().c > 0.1, "{mode:?}: the accent fill is coloured");
        assert_eq!(c.text.on_accent_fill, Rgba::WHITE, "{mode:?}: white text on the accent fill");
        let primary = [c.surface.primary, c.surface.primary_hover, c.surface.primary_pressed, c.text.on_primary];
        let kept = [mine.surface.primary, mine.surface.primary_hover, mine.surface.primary_pressed, mine.text.on_primary];
        assert_eq!(kept, primary, "{mode:?}: a user's accent keeps them");
    }
    let filmcraft = studio.apps.keys().find(|app| app.as_str() == "filmcraft").expect("Studio has a FilmCraft section");
    for theme in [studio, &own] {
        let c = shown(theme, Mode::Dark, Some(filmcraft));
        assert_eq!(
            [c.surface.primary, c.surface.primary_hover, c.surface.primary_pressed, c.text.on_primary],
            [c.accent.fill, c.accent.fill_hover, c.accent.fill_pressed, c.text.on_accent_fill],
            "FilmCraft's primary buttons are its accent fill pair"
        );
    }
    let (theirs, mine) = (shown(studio, Mode::Dark, Some(filmcraft)), shown(&own, Mode::Dark, Some(filmcraft)));
    assert_ne!(mine.accent.fill, theirs.accent.fill, "FilmCraft's fill follows a user's accent");
    assert!(contrast_ratio(mine.text.on_primary, mine.surface.primary) >= 4.5, "and its text reads on it");
}

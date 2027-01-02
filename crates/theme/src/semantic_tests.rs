#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use super::*;
use crate::ThemeId;
use ColorToken as T;

pub(super) fn hex(s: &str) -> Rgba {
    Rgba::from_hex(s).unwrap()
}

fn theme(id: &str, neutral: &str, accent: &str, status: [&str; 4]) -> ThemeDef {
    ThemeDef {
        id: ThemeId::parse(id).unwrap(),
        name: id.to_owned(),
        version: 1,
        based_on: None,
        author: None,
        description: None,
        seeds: Seeds {
            neutral: hex(neutral),
            accent: hex(accent),
            status: Status { good: hex(status[0]), warn: hex(status[1]), bad: hex(status[2]), info: hex(status[3]) },
        },
        mode_seeds: ModeSeeds::default(),
        shape: None,
        variants: Variants::Both,
        pins: ModePins::default(),
        high_contrast: ModePins::default(),
        contrast_intent: ContrastIntent::Standard,
        icon_pack: None,
        app_icons: None,
        apps: BTreeMap::new(),
    }
}

pub(super) fn grey_blue() -> ThemeDef {
    theme("test.grey-blue", "#8b8d98", "#3e63dd", ["#30a46c", "#ffc53d", "#e5484d", "#0090ff"])
}

pub(super) fn violet() -> ThemeDef {
    theme("test.violet", "#7a6b9e", "#9b30ff", ["#00c853", "#ffab00", "#ff1744", "#2979ff"])
}

/// Text pinned far too faint in both modes.
pub(super) fn pinned_faint() -> ThemeDef {
    let mut t = grey_blue();
    t.id = ThemeId::parse("test.pinned-faint").unwrap();
    t.pins.light = Pins::from_iter([(T::TextFaint, hex("#c8c8c8"))]);
    t.pins.dark = Pins::from_iter([(T::TextFaint, hex("#404040"))]);
    t
}

pub(super) fn appearances() -> Vec<Appearance> {
    let mut out = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for contrast in [Contrast::Standard, Contrast::High] {
            for size in [Size::Compact, Size::Comfortable] {
                for text_size in TextSize::ALL {
                    out.push(Appearance { mode, contrast, size, text_size, reduced_motion: false });
                }
            }
        }
    }
    out
}

type Resolution = (Resolved, resolve::Steps);

/// Every built-in in every appearance of [`appearances`], indexed theme-major. The first test to
/// ask resolves all of them on every core; the others wait for it instead of repeating the work.
static BUILTIN_RESOLVED: std::sync::LazyLock<(Vec<Appearance>, Vec<Resolution>)> = std::sync::LazyLock::new(|| {
    let all = appearances();
    let jobs: Vec<_> = crate::builtins().iter().flat_map(|theme| all.iter().map(move |&a| (theme, a))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<Vec<(usize, Resolution)>> = std::sync::Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(theme, a)) = jobs.get(i) else { break };
                    let r = resolve::resolve_with_steps(theme, a, None, &AppSizes::default());
                    done.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|d| d.0);
    (all, done.into_iter().map(|d| d.1).collect())
});

/// [`resolve::resolve_with_steps`], answered from [`BUILTIN_RESOLVED`] for a built-in theme (the
/// very reference `builtins()` hands out, not a modified copy) and an appearance of
/// [`appearances`].
pub(super) fn resolve_with_steps(theme: &ThemeDef, appearance: Appearance, app: Option<&AppId>) -> (Resolved, resolve::Steps) {
    let index = crate::builtins().iter().position(|b| std::ptr::eq(b, theme));
    let (all, slots) = &*BUILTIN_RESOLVED;
    match (index, app, all.iter().position(|&a| a == appearance)) {
        (Some(t), None, Some(a)) => slots[t * all.len() + a].clone(),
        _ => resolve::resolve_with_steps(theme, appearance, app, &AppSizes::default()),
    }
}

/// [`super::resolve`], shared like [`resolve_with_steps`].
pub(super) fn resolve(theme: &ThemeDef, appearance: Appearance, app: Option<&AppId>) -> Resolved {
    resolve_with_steps(theme, appearance, app).0
}

pub(super) fn app(mode: Mode, contrast: Contrast) -> Appearance {
    Appearance { mode, contrast, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

#[test]
fn an_unlit_screen_stays_dark_in_both_modes_unless_pinned() {
    use crate::contrast::relative_luminance as lum;
    let screen = T::from_path("surface.screen").expect("an unlit display has its own surface");
    assert!(screen.is_opaque_surface());
    for theme in crate::builtins() {
        for a in appearances() {
            let color = resolve(theme, a, None).tokens.color(screen);
            assert!(lum(color) < 0.2, "{} {a:?}: {color:?}", theme.name);
        }
    }
    let mut def = grey_blue();
    let dark = app(Mode::Dark, Contrast::Standard);
    let original = resolve(&def, dark, None).tokens.color(screen);
    let tint = hex("#101820");
    def.pins.light = Pins::from_iter([(screen, tint)]);
    assert_eq!(resolve(&def, app(Mode::Light, Contrast::Standard), None).tokens.color(screen), tint);
    assert_eq!(resolve(&def, dark, None).tokens.color(screen), original);
}

pub(super) fn over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = f64::from(fg.a()) / 255.0;
    let ch = |i: usize| (f64::from(fg.0[i]) * a + f64::from(bg.0[i]) * (1.0 - a)).round() as u8;
    Rgba::rgb(ch(0), ch(1), ch(2))
}

const TEXT_BGS: [T; 8] =
    [T::SurfaceBackground, T::SurfacePanel, T::SurfaceChrome, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceTitle, T::StateHover, T::StatePressed];
const CONTROL_BGS: [T; 3] = [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken];

/// The §3 pairs, written out independently of the pass's own table: (fg, bg, standard, high).
fn spec_pairs() -> Vec<(T, T, f64, f64)> {
    let mut p = Vec::new();
    for fg in [T::TextNormal, T::TextMuted, T::TextFaint] {
        p.extend(TEXT_BGS.map(|bg| (fg, bg, 4.5, 7.0)));
    }
    p.extend([T::StateSelected, T::StateSelectedHover].map(|bg| (T::TextOnSelected, bg, 4.5, 7.0)));
    p.push((T::TextOnInverse, T::SurfaceInverse, 4.5, 7.0));
    p.extend(CONTROL_BGS.map(|bg| (T::AccentText, bg, 4.5, 7.0)));
    p.push((T::AccentOnSoft, T::AccentSoft, 4.5, 7.0));
    // The check, dash and dot marks are graphics: the non-text minimum.
    p.extend([T::AccentIndicator, T::AccentIndicatorHover, T::AccentIndicatorPressed].map(|bg| (T::TextOnAccentIndicator, bg, 3.0, 4.5)));
    p.extend([T::AccentFill, T::AccentFillHover, T::AccentFillPressed].map(|bg| (T::TextOnAccentFill, bg, 4.5, 7.0)));
    for (fg, bg, solids) in [
        (T::StatusGoodText, T::StatusGoodSoft, [T::StatusGoodSolid, T::StatusGoodSolidHover, T::StatusGoodSolidPressed]),
        (T::StatusWarnText, T::StatusWarnSoft, [T::StatusWarnSolid, T::StatusWarnSolidHover, T::StatusWarnSolidPressed]),
        (T::StatusBadText, T::StatusBadSoft, [T::StatusBadSolid, T::StatusBadSolidHover, T::StatusBadSolidPressed]),
        (T::StatusInfoText, T::StatusInfoSoft, [T::StatusInfoSolid, T::StatusInfoSolidHover, T::StatusInfoSolidPressed]),
    ] {
        p.extend([T::SurfacePanel, T::SurfaceRaised, bg].map(|b| (fg, b, 4.5, 7.0)));
        p.extend(solids.map(|solid| (T::TextOnStatus, solid, 4.5, 7.0)));
    }
    p.extend([T::SurfaceBackground, T::SurfacePanel, T::SurfaceChrome, T::SurfaceRaised, T::SurfaceSunken].map(|bg| (T::LineFocus, bg, 3.0, 4.5)));
    p.extend([T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken].map(|bg| (T::AccentIndicator, bg, 3.0, 4.5)));
    p.extend([T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome].map(|bg| (T::LineControlEdge, bg, 0.0, 3.0)));
    p
}

/// The colour `bg` presents: a translucent fill over `surface.panel`, as the contrast pass measures it.
fn presented(t: &crate::Tokens, bg: T) -> Rgba {
    over(t.color(bg), t.color(T::SurfacePanel))
}

fn assert_meets_spec(name: &str, r: &Resolved, contrast: Contrast) {
    let t = &r.tokens;
    let high = contrast == Contrast::High;
    for (fg, bg, std, hi) in spec_pairs() {
        let min = if high { hi } else { std };
        let ratio = contrast_ratio(t.color(fg), presented(t, bg));
        assert!(ratio >= min, "{name} {contrast:?}: {} on {} is {ratio:.2}, needs {min}", fg.path(), bg.path());
    }
    let min = if high { 4.5 } else { 3.0 };
    for backdrop in [Rgba::BLACK, Rgba::WHITE] {
        let halo = over(t.color(T::OverlayHalo), backdrop);
        let ratio = contrast_ratio(t.color(T::OverlayStroke), halo);
        assert!(ratio >= min, "{name} {contrast:?}: overlay.stroke on halo over {backdrop:?} is {ratio:.2}");
    }
    let ratio = contrast_ratio(t.color(T::OverlayHandleStroke), t.color(T::OverlayHandleFill));
    assert!(ratio >= min, "{name} {contrast:?}: overlay.handle_stroke on overlay.handle_fill is {ratio:.2}");
}

/// Every ink the variant table draws on a fill is a pair of the contrast pass at the text minimum, so the pass corrects
/// it like any other text. A pair counts in either order: the neutral solid's panel-coloured text on the muted fill is
/// the muted text on the panel.
#[test]
fn every_variant_pair_is_a_contrast_pair() {
    use crate::values::{Bg, RULES, TEXT_MIN};
    let measured =
        |fg: T, bg: T| RULES.iter().any(|rule| (rule.standard, rule.high) == TEXT_MIN && rule.fgs.contains(&fg) && rule.bgs.contains(&Bg::Token(bg)));
    for (ink, fill) in crate::variant::variant_pairs() {
        assert!(measured(ink, fill) || measured(fill, ink), "{} on {} has no contrast rule", ink.path(), fill.path());
    }
}

#[test]
fn samples_resolve_and_derived_tokens_meet_every_minimum() {
    for def in [grey_blue(), violet(), pinned_faint()] {
        let pinned = def.id == pinned_faint().id;
        for a in appearances() {
            let r = resolve(&def, a, None);
            assert_eq!(r.variant_used, a.mode);
            if pinned && a.contrast == Contrast::Standard {
                continue;
            }
            if a.contrast == Contrast::High {
                assert!(r.warnings.is_empty(), "{} {a:?}: {:?}", def.name, r.warnings);
            }
            assert_meets_spec(&def.name, &r, a.contrast);
        }
    }
}

#[test]
fn builtin_app_sections_meet_every_minimum() {
    use crate::values::ControlDerivation;

    for def in crate::builtins() {
        for app_id in def.apps.keys() {
            let controls = ControlDerivation::for_app(def, Some(app_id));
            for a in appearances() {
                let (r, steps) = resolve::resolve_with_steps(def, a, Some(app_id), &AppSizes::default());
                let name = format!("{} / {} / {a:?}", def.name, app_id.as_str());
                let t = &r.tokens;
                if controls == ControlDerivation::Distinct || a.contrast == Contrast::High {
                    assert_meets_spec(&name, &r, a.contrast);
                    assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
                } else {
                    // Only a reported failure of this pinned foreground on this background is preserved.
                    let preserved = |fg, bg| {
                        controls == ControlDerivation::Preserve
                            && a.contrast == Contrast::Standard
                            && steps.color.pins.contains_key(&fg)
                            && r.warnings.iter().any(|warning| warning.fg == fg && warning.bg == bg)
                    };
                    let check = |fg, bg, minimum| {
                        let ratio = contrast_ratio(t.color(fg), presented(t, bg));
                        assert!(ratio >= minimum || preserved(fg, bg), "{name}: {fg:?} on {bg:?} is {ratio}, needs {minimum}");
                    };
                    for (fg, bg, standard, _) in spec_pairs() {
                        check(fg, bg, standard);
                    }
                    // PLAN: Preserve has no standard handle minimum; Distinct supplies the 3:1 requirement.
                    let handle = steps
                        .color
                        .pairs
                        .iter()
                        .find(|pair| pair.fg == T::OverlayHandleStroke && pair.bg == T::OverlayHandleFill)
                        .expect("the handle boundary has a contrast rule");
                    check(handle.fg, handle.bg, handle.minimum);
                    for backdrop in [Rgba::BLACK, Rgba::WHITE] {
                        assert!(contrast_ratio(t.color(T::OverlayStroke), over(t.color(T::OverlayHalo), backdrop)) >= 3.0, "{name}: overlay halo");
                    }
                    for pair in &steps.color.pairs {
                        assert!(pair.passes() || preserved(pair.fg, pair.bg), "{name}: {pair:?}");
                    }
                }

                if controls == ControlDerivation::Distinct {
                    for bg in [T::SurfacePanel, T::SurfaceRaised] {
                        assert!(
                            contrast_ratio(t.color(T::LineControlEdge), t.color(bg)) >= 3.0,
                            "{name}: the control edge identifies its boundary on {bg:?}"
                        );
                    }
                    let pins = &def.apps[app_id].pins.get(r.variant_used).colors;
                    if pins.contains_key(&T::StateHover) || pins.contains_key(&T::StatePressed) {
                        let rest = t.color(T::SurfaceControl);
                        let hover = contrast_ratio(rest, t.color(T::StateHover));
                        let pressed = contrast_ratio(rest, t.color(T::StatePressed));
                        assert!(hover > 1.0, "{name}: hover differs from rest");
                        assert!(pressed > hover, "{name}: pressed lies farther from rest than hover");
                    }
                }
            }
        }
    }
}

/// A pull for one pair never breaks another on the same background: a dark focus line and light
/// text pinned on a mid-tone panel both pass on the pulled raised surface; when no lightness
/// serves both, the earlier rule (focus) keeps its pair and the text is reported.
#[test]
fn a_later_pull_never_breaks_an_earlier_pair() {
    let focus = hex("#0a246a");
    let fails = |r: &Resolved, fg: T, bg: T| r.warnings.iter().any(|w| w.fg == fg && w.bg == bg);
    let mut def = grey_blue();
    def.id = ThemeId::parse("test.dark-focus").unwrap();
    def.pins.dark = Pins::from_iter([(T::SurfacePanel, hex("#747474")), (T::LineFocus, focus), (T::TextNormal, Rgba::WHITE)]);
    let e = explain(&def, app(Mode::Dark, Contrast::Standard), None);
    assert_eq!(e.color(T::SurfaceRaised).unwrap().pass_move, Some(PassMove::Pulled(T::TextNormal)));
    for bg in [T::SurfaceRaised, T::SurfaceSunken] {
        assert!(!fails(&e.resolved, T::LineFocus, bg) && !fails(&e.resolved, T::TextNormal, bg), "{bg:?}: {:?}", e.resolved.warnings);
    }

    def.pins.dark = Pins::from_iter([(T::SurfacePanel, hex("#6a6a6a")), (T::LineFocus, focus), (T::TextNormal, hex("#f4f4f4"))]);
    let r = resolve(&def, app(Mode::Dark, Contrast::Standard), None);
    assert!(!fails(&r, T::LineFocus, T::SurfaceRaised), "the earlier pair keeps passing: {:?}", r.warnings);
    assert!(fails(&r, T::TextNormal, T::SurfaceRaised), "{:?}", r.warnings);
}

/// photocraft#16406: a grip's marks stand a little apart from the panel in every built-in theme, lighter in dark mode
/// and darker in light mode, and quieter than muted text; a theme that pins `line.grip` gets its own colour.
#[test]
fn the_grip_ink_lies_a_little_apart_from_the_panel_and_a_theme_can_pin_it() {
    use crate::contrast::relative_luminance as lum;
    let standard =
        |mode| Appearance { mode, contrast: Contrast::Standard, size: Size::Comfortable, text_size: TextSize::ALL[0], reduced_motion: false };
    for def in crate::builtins().iter().cloned().chain([grey_blue(), violet()]) {
        for mode in [Mode::Dark, Mode::Light] {
            let r = resolve(&def, standard(mode), None);
            let c = &r.tokens.color;
            let (grip, panel, muted) = (lum(c.line.grip), lum(c.surface.panel), lum(c.text.muted));
            let what = format!("{} {:?}", def.name, r.variant_used);
            match r.variant_used {
                Mode::Dark => assert!(grip > panel, "{what}: the grip {:?} is lighter than the panel {:?}", c.line.grip, c.surface.panel),
                Mode::Light => assert!(grip < panel, "{what}: the grip {:?} is darker than the panel {:?}", c.line.grip, c.surface.panel),
            }
            assert!((grip - panel).abs() < (muted - panel).abs(), "{what}: the grip {:?} is quieter than muted text {:?}", c.line.grip, c.text.muted);
        }
    }
    let mut pinned = grey_blue();
    pinned.pins.dark = Pins::from_iter([(T::LineGrip, hex("#5a6b7c"))]);
    let r = resolve(&pinned, standard(Mode::Dark), None);
    assert_eq!(r.tokens.color.line.grip, hex("#5a6b7c"), "a theme's pinned line.grip is used");
}

/// LoopCraft's K18: a piano's white keys are light and its black keys dark in every built-in theme and mode, and in a
/// theme that pins dark knob faces, so a keyboard never reads inverted.
#[test]
fn piano_keys_are_light_and_dark_in_every_mode_whatever_the_knobs() {
    use crate::contrast::relative_luminance as lum;
    let mut dark_knobs = grey_blue();
    dark_knobs.pins.dark = Pins::from_iter([(T::SurfaceKnob, hex("#3c4351"))]);
    for def in crate::builtins().iter().cloned().chain([grey_blue(), violet(), dark_knobs]) {
        for a in appearances() {
            let r = resolve(&def, a, None);
            let c = &r.tokens.color;
            let what = format!("{} {:?}", def.name, r.variant_used);
            assert!(lum(c.data.key_white) > 0.5, "{what}: the white key {:?} is light", c.data.key_white);
            assert!(lum(c.data.key_black) < 0.2, "{what}: the black key {:?} is dark", c.data.key_black);
        }
    }
}

/// A painted pointer's colour is `overlay.stroke` in a theme that does not pin `overlay.cursor`, in every appearance;
/// a theme that pins it gets its pin with `overlay.stroke` unchanged, and a pin that misses the halo minimum is
/// reported.
#[test]
fn the_cursor_colour_follows_the_overlay_stroke_and_a_theme_can_pin_it() {
    for def in [grey_blue(), violet()] {
        for a in appearances() {
            let c = &resolve(&def, a, None).tokens.color;
            assert_eq!(c.overlay.cursor, c.overlay.stroke, "{} {a:?}: overlay.cursor follows overlay.stroke", def.name);
        }
    }
    let reported = |r: &Resolved| r.warnings.iter().any(|w| w.fg == T::OverlayCursor && w.bg == T::OverlayHalo);
    let unpinned = resolve(&grey_blue(), app(Mode::Dark, Contrast::Standard), None).tokens.color.overlay.stroke;
    let mut pinned = grey_blue();
    pinned.pins.dark = Pins::from_iter([(T::OverlayCursor, Rgba::WHITE)]);
    let r = resolve(&pinned, app(Mode::Dark, Contrast::Standard), None);
    assert_eq!(r.tokens.color.overlay.cursor, Rgba::WHITE, "a theme's pinned overlay.cursor is used");
    assert_eq!(r.tokens.color.overlay.stroke, unpinned, "the pin leaves overlay.stroke as it was");
    assert!(!reported(&r), "white reads on the halo: {:?}", r.warnings);
    pinned.pins.dark = Pins::from_iter([(T::OverlayCursor, hex("#404040"))]);
    let r = resolve(&pinned, app(Mode::Dark, Contrast::Standard), None);
    assert!(reported(&r), "a dark grey on the dark halo is reported: {:?}", r.warnings);
}

/// A window's four bars are `surface.chrome`, whatever sets that, until a theme sets one; that one alone then changes.
#[test]
fn each_bar_follows_the_chrome_until_a_theme_sets_it() {
    use crate::values::BARS;
    let own = hex("#5a1414");
    let mut chrome = grey_blue();
    chrome.pins.dark = Pins::from_iter([(T::SurfaceChrome, hex("#30343c"))]);
    for a in [app(Mode::Dark, Contrast::Standard), app(Mode::Dark, Contrast::High)] {
        for def in [grey_blue(), chrome.clone()] {
            let before = resolve(&def, a, None).tokens.color;
            for bar in BARS {
                assert_eq!(before.get(bar), before.surface.chrome, "{} {a:?}: an unset bar", bar.path());
                let mut set = def.clone();
                set.pins.dark.colors.insert(bar, own);
                let after = resolve(&set, a, None).tokens.color;
                for &t in T::ALL.iter().filter(|t| t.path().starts_with("surface.")) {
                    assert_eq!(after.get(t), if t == bar { own } else { before.get(t) }, "{a:?}: {} with {} set", t.path(), bar.path());
                }
            }
        }
    }
}

/// Fields and selects have a 3:1 edge in High contrast on control surfaces, chrome, and bars the theme sets.
/// Standard keeps the edge the theme pins.
#[test]
fn high_contrast_strengthens_the_edges_of_controls() {
    let surfaces = [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome, T::SurfaceOptionsBar];
    let mut faint = 0;
    for def in crate::builtins() {
        for mode in [Mode::Light, Mode::Dark] {
            let high = resolve(def, app(mode, Contrast::High), None);
            let standard = resolve(def, app(mode, Contrast::Standard), None).tokens;
            let worst =
                |t: &crate::Tokens| surfaces.map(|bg| contrast_ratio(t.color(T::LineControlEdge), t.color(bg))).into_iter().fold(21.0, f64::min);
            assert!(worst(&high.tokens) >= 3.0, "{} {mode:?}: {}", def.name, worst(&high.tokens));
            faint += usize::from(worst(&standard) < 3.0);
            if let Some(&pin) = def.pins.get(high.variant_used).colors.get(&T::LineControlEdge) {
                assert_eq!(standard.color(T::LineControlEdge), pin, "{} {mode:?}: Standard keeps the pin", def.name);
            }
        }
    }
    assert!(faint > 0, "a built-in theme has a fainter edge in Standard contrast");

    // The edge must pass on both the dark control surfaces and the lighter bar.
    let mut def = grey_blue();
    let black = [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome, T::LineControlEdge].map(|t| (t, Rgba::BLACK));
    for bar in crate::values::BARS {
        def.pins.dark = black.into_iter().chain([(bar, hex("#777777"))]).collect();
        let (resolved, steps) = resolve::resolve_with_steps(&def, app(Mode::Dark, Contrast::High), None, &AppSizes::default());
        let tokens = resolved.tokens;
        for bg in [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome, bar] {
            let ratio = contrast_ratio(tokens.color(T::LineControlEdge), tokens.color(bg));
            assert!(ratio >= 3.0, "{} beside {}: {ratio}", bg.path(), bar.path());
        }
        let bars: Vec<_> = steps
            .color
            .pairs
            .iter()
            .filter(|pair| pair.fg == T::LineControlEdge && crate::values::BARS.contains(&pair.bg))
            .map(|pair| pair.bg)
            .collect();
        assert_eq!(bars, [bar]);
    }
}

#[test]
fn conflicting_bars_keep_the_high_contrast_control_edge_minimum() {
    let mut def = grey_blue();
    let controls = [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome].map(|t| (t, Rgba::BLACK));
    def.pins.dark = controls
        .into_iter()
        .chain([(T::SurfaceToolBar, hex("#777777")), (T::SurfaceOptionsBar, Rgba::WHITE), (T::LineControlEdge, hex("#383838"))])
        .collect();
    let resolved = resolve(&def, app(Mode::Dark, Contrast::High), None);
    for bg in CONTROL_BGS {
        let ratio = contrast_ratio(resolved.tokens.color(T::LineControlEdge), resolved.tokens.color(bg));
        assert!(ratio >= 3.0, "{}: {ratio}", bg.path());
    }
    assert!(resolved.warnings.iter().any(|pair| pair.fg == T::LineControlEdge && matches!(pair.bg, T::SurfaceToolBar | T::SurfaceOptionsBar)));
}

/// An app section with distinct controls keeps its 4.5:1 edge on the control surfaces in High contrast.
#[test]
fn a_bar_never_weakens_the_edges_of_distinct_controls() {
    use crate::values::ControlDerivation;
    let id = AppId::parse("test-app").unwrap();
    for (surfaces, bar, edge, bar_passes) in
        [("#000000", "#d7d7d7", "#000000", true), ("#888888", "#5f5f5f", "#dddddd", true), ("#000000", "#b0b0b0", "#000000", false)]
    {
        let mut def = grey_blue();
        let controls = [T::SurfacePanel, T::SurfaceRaised, T::SurfaceSunken, T::SurfaceChrome].map(|t| (t, hex(surfaces)));
        def.pins.dark = controls.into_iter().chain([(T::SurfaceOptionsBar, hex(bar)), (T::LineControlEdge, hex(edge))]).collect();
        def.apps.insert(id.clone(), AppOverrides { controls: ControlDerivation::Distinct, ..AppOverrides::default() });
        let resolved = resolve(&def, app(Mode::Dark, Contrast::High), Some(&id));
        let tokens = &resolved.tokens;
        let on = |bg: T| contrast_ratio(tokens.color(T::LineControlEdge), tokens.color(bg));
        for bg in CONTROL_BGS {
            assert!(on(bg) >= 4.5, "{} beside {bar}: {}", bg.path(), on(bg));
        }
        let ratio = on(T::SurfaceOptionsBar);
        assert_eq!(ratio >= 3.0, bar_passes, "the bar {bar}: {ratio}");
        let missed = resolved.warnings.iter().any(|pair| pair.fg == T::LineControlEdge && pair.bg == T::SurfaceOptionsBar);
        assert_eq!(missed, !bar_passes, "the bar {bar} warning");
    }
}

#[test]
fn contrast_reports_each_pair_once_at_its_strictest_minimum() {
    let def = crate::builtins().iter().find(|def| def.id.as_str() == "craft.artcraft").unwrap();
    let deckcraft = AppId::parse("deckcraft").unwrap();
    assert_eq!(def.apps[&deckcraft].controls, crate::values::ControlDerivation::Distinct);
    for (app_id, contrast, minimum) in [
        (None, Contrast::Standard, 0.0),
        (None, Contrast::High, 3.0),
        (Some(&deckcraft), Contrast::Standard, 3.0),
        (Some(&deckcraft), Contrast::High, 4.5),
    ] {
        let (_, steps) = resolve::resolve_with_steps(def, app(Mode::Dark, contrast), app_id, &AppSizes::default());
        let (before, after) = (&steps.color.pairs_before, &steps.color.pairs);
        assert_eq!(before.len(), after.len());
        let mut seen = std::collections::BTreeSet::new();
        for (before, after) in before.iter().zip(after) {
            assert_eq!((before.fg, before.bg, before.minimum), (after.fg, after.bg, after.minimum));
            assert!(seen.insert((after.fg, after.bg)), "duplicate pair: {after:?}");
        }
        for bg in CONTROL_BGS {
            let edge = after.iter().find(|pair| pair.fg == T::LineControlEdge && pair.bg == bg).expect("the control edge has a contrast rule");
            assert_eq!(edge.minimum, minimum, "{app_id:?} {contrast:?} {bg:?}");
        }
    }
}

/// A user's accent leaves the pinned edges of panels and controls as they are in Standard contrast, also where a bar takes
/// the accent.
#[test]
fn an_accent_on_a_bar_keeps_the_pinned_edges() {
    let edges = [(T::LineBorder, hex("#4b4f58")), (T::LineDivider, hex("#44484f")), (T::LineControlEdge, hex("#50545e"))];
    let mut def = grey_blue();
    def.pins.dark = Pins::from_iter(edges);
    def.pins.dark.refs.insert(T::SurfaceOptionsBar, T::AccentIndicator);
    let tokens = resolve(&def.with_accent(hex("#128030")), app(Mode::Dark, Contrast::Standard), None).tokens;
    for (edge, pin) in edges {
        assert_eq!(tokens.color(edge), pin, "{}", edge.path());
    }
}

/// Text is held to its minimum on a bar a theme sets. An unset bar has no pair of its own: a miss on the chrome is
/// reported once, not again for each bar that shows the chrome.
#[test]
fn text_is_measured_on_the_bars_a_theme_sets() {
    use crate::values::BARS;
    let dark = app(Mode::Dark, Contrast::Standard);
    let bar_color = hex("#4a4a52");
    let faint = resolve(&grey_blue(), dark, None).tokens.color.text.faint;
    assert!(contrast_ratio(faint, bar_color) < 4.5, "the derived text needs moving on this bar");
    for bar in BARS {
        let mut def = grey_blue();
        def.pins.dark = Pins::from_iter([(bar, bar_color)]);
        let text = resolve(&def, dark, None).tokens.color.text.faint;
        assert!(contrast_ratio(text, bar_color) >= 4.5, "text.faint {text:?} on {}", bar.path());

        // Pinned text stays, and its miss is reported.
        def.pins.dark.colors.insert(T::TextFaint, hex("#404040"));
        let missed: Vec<T> = resolve(&def, dark, None).warnings.iter().filter(|w| w.fg == T::TextFaint).map(|w| w.bg).collect();
        assert!(missed.contains(&T::SurfaceChrome) && missed.contains(&bar), "{missed:?}");
        assert!(!missed.iter().any(|&bg| bg != bar && BARS.contains(&bg)), "an unset bar is reported beside the chrome: {missed:?}");
    }
}

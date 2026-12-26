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

/// An on checkbox with the accent look changes only its fill when pressed, and so does one with the fill look, so
/// each of Charcoal's two pressed accents must differ enough from its resting one to be seen, in high contrast too.
#[test]
fn charcoals_pressed_accent_stands_out_from_the_resting_one() {
    let def = crate::builtins().iter().find(|d| d.id.as_str() == "craft.charcoal").expect("Charcoal is built in");
    for app in std::iter::once(None).chain(def.apps.keys().map(Some)) {
        for a in appearances() {
            let t = resolve(def, a, app).tokens;
            for (rest, pressed) in [(T::AccentIndicator, T::AccentIndicatorPressed), (T::AccentFill, T::AccentFillPressed)] {
                let ratio = contrast_ratio(t.color(pressed), t.color(rest));
                assert!(ratio >= 1.15, "{:?} {a:?}: {} on {} is {ratio:.2}", app.map(|a| a.as_str()), pressed.path(), rest.path());
            }
        }
    }
}

/// The plain status red reads on Charcoal's panels but not on its lighter pressed and selected rows, and the focus ring
/// is stroked just inside a control, so on an accent control it is on the fill itself. In every app's palette the focus
/// line and error text read on the greys below, and the focus line on the accent fills too. High contrast leaves out
/// the indicator fills, which may be light there. Status-coloured fills (a lit Mute, a red button) are not covered.
#[test]
fn charcoals_focus_and_error_colours_read_on_its_greys_and_accent_fills() {
    let def = crate::builtins().iter().find(|d| d.id.as_str() == "craft.charcoal").expect("Charcoal is built in");
    let grounds = [
        T::SurfaceBackground,
        T::SurfacePanel,
        T::SurfaceRaised,
        T::SurfaceSunken,
        T::StateStripe,
        T::StateHover,
        T::StatePressed,
        T::StateSelected,
        T::StateSelectedHover,
        T::AccentSoft,
    ];
    for app in std::iter::once(None).chain(def.apps.keys().map(Some)) {
        for a in appearances().into_iter().filter(|a| a.mode == Mode::Dark) {
            let t = resolve(def, a, app).tokens;
            let check = |fg: T, bg: T, minimum: f64| {
                let ratio = contrast_ratio(t.color(fg), presented(&t, bg));
                assert!(ratio >= minimum, "{:?} {a:?}: {} on {} is {ratio:.2}, needs {minimum}", app.map(|a| a.as_str()), fg.path(), bg.path());
            };
            for bg in grounds {
                check(T::LineFocus, bg, 3.0);
                check(T::StatusBadText, bg, 4.5);
            }
            check(T::StatusBadText, T::StatusBadSoft, 4.5);
            for fill in [T::AccentFill, T::AccentFillHover, T::AccentFillPressed] {
                check(T::LineFocus, fill, 3.0);
            }
            if a.contrast == Contrast::Standard {
                check(T::LineFocus, T::AccentIndicator, 3.0);
                check(T::LineFocus, T::AccentIndicatorPressed, 3.0);
            }
        }
    }
}

/// Charcoal's accent fill is a deep blue that white button text reads on, too dark to be text itself on its greys:
/// accent text (links, accent labels) takes the lighter `accent.text` and reads on the panel and on the row stripe,
/// which the contrast pass does not measure.
#[test]
fn charcoals_accent_text_reads_on_its_panel_greys() {
    let def = crate::builtins().iter().find(|d| d.id.as_str() == "craft.charcoal").expect("Charcoal is built in");
    for app in std::iter::once(None).chain(def.apps.keys().map(Some)) {
        for a in appearances() {
            let t = resolve(def, a, app).tokens;
            let min = crate::contrast::text_contrast_min(a.contrast);
            for bg in [T::SurfacePanel, T::StateStripe] {
                let ratio = contrast_ratio(t.color(T::AccentText), presented(&t, bg));
                assert!(ratio >= min, "{:?} {a:?}: accent.text on {} is {ratio:.2}, needs {min}", app.map(|a| a.as_str()), bg.path());
            }
        }
    }
}

/// A find mark is painted over what it marks, a page picture included, so an app without its own section keeps the
/// found word in sight: Charcoal's base palette leaves `state.match` see-through.
#[test]
fn charcoals_find_mark_lets_the_marked_word_show_through() {
    let def = crate::builtins().iter().find(|d| d.id.as_str() == "craft.charcoal").expect("Charcoal is built in");
    for a in appearances() {
        let found = resolve(def, a, None).tokens.color.state.r#match;
        assert!(found.a() < Rgba::WHITE.a(), "{a:?}: state.match {found:?} hides what it marks");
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

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::edit::Seed;
use super::graph::{DependencyGraph, Parent, Reached};
use super::*;

fn appearance(mode: Mode) -> Appearance {
    Appearance { mode, contrast: Contrast::Standard, size: Size::Comfortable, text_size: TextSize::Small, reduced_motion: false }
}

fn theme() -> ThemeDef {
    // A built-in with its pins removed, so every role shows its own rule.
    let mut theme = builtins().first().expect("a built-in theme").clone();
    theme.pins = ModePins::default();
    theme.high_contrast = ModePins::default();
    theme.apps.clear();
    theme
}

fn graph(theme: &ThemeDef, mode: Mode) -> DependencyGraph {
    DependencyGraph::from_explained(&explain(theme, appearance(mode), None))
}

fn driven(g: &DependencyGraph, seed: Seed) -> Vec<ColorToken> {
    g.driven_by(seed).into_iter().map(|d| d.token).collect()
}

#[test]
fn neutral_drives_greys_and_what_follows_them() {
    for mode in [Mode::Light, Mode::Dark] {
        let g = graph(&theme(), mode);
        let all = g.driven_by(Seed::Neutral);
        let find = |t| all.iter().find(|d| d.token == t).map(|d| d.reached);
        assert!(matches!(find(ColorToken::SurfacePanel), Some(Reached::Step(_))));
        assert!(matches!(find(ColorToken::StateSelected), Some(Reached::Step(_))));
        assert!(matches!(find(ColorToken::StatePressed), Some(Reached::Step(_))));
        assert_eq!(find(ColorToken::SurfaceCanvas), Some(Reached::Through(ColorToken::SurfaceBackground)));
        assert_eq!(find(ColorToken::SurfaceChrome), Some(Reached::Through(ColorToken::SurfacePanel)));
        assert_eq!(find(ColorToken::AccentIndicator), None);
        assert_eq!(find(ColorToken::StatusGoodSolid), None);
        assert!(g.parents(ColorToken::StateSelected).contains(&Parent::Role(ColorToken::SurfacePanel)));
    }
}

#[test]
fn accent_drives_fills_and_the_text_on_them() {
    let g = graph(&theme(), Mode::Light);
    let all = g.driven_by(Seed::Accent);
    let find = |t| all.iter().find(|d| d.token == t).map(|d| d.reached);
    assert_eq!(find(ColorToken::AccentIndicator), Some(Reached::Step(9)));
    assert_eq!(find(ColorToken::AccentFillHover), Some(Reached::Through(ColorToken::AccentFill)));
    assert_eq!(find(ColorToken::StateTextSelection), Some(Reached::Through(ColorToken::AccentIndicator)));
    assert!(find(ColorToken::TextOnAccentIndicator).is_some());
    assert_eq!(find(ColorToken::SurfacePanel), None);
    let followers = g.followers(ColorToken::AccentIndicator);
    assert!(followers.iter().any(|f| f.token == ColorToken::AccentBorder && f.via.is_none()));
    assert!(followers.iter().any(|f| f.token == ColorToken::AccentFillHover && f.via == Some(ColorToken::AccentFill)));
}

#[test]
fn parents_and_followers_agree() {
    let g = graph(&theme(), Mode::Dark);
    for &t in ColorToken::ALL {
        for p in g.parents(t) {
            if let Parent::Role(r) = p {
                assert!(g.followers(*r).iter().any(|f| f.token == t), "{} not a follower of {}", t.path(), r.path());
            }
        }
    }
}

#[test]
fn a_pinned_role_leaves_its_seed_and_a_followed_one_moves_to_the_other() {
    let mode = Mode::Dark;
    let mut pinned = theme();
    pinned.pins.dark.colors.insert(ColorToken::StateSelected, Rgba::rgb(0x4a, 0x4a, 0x4a));
    let g = graph(&pinned, mode);
    assert!(g.parents(ColorToken::StateSelected).is_empty());
    assert!(!driven(&g, Seed::Neutral).contains(&ColorToken::StateSelected));
    assert!(!driven(&g, Seed::Accent).contains(&ColorToken::StateSelected));

    let mut followed = theme();
    followed.pins.dark.refs.insert(ColorToken::StateSelected, ColorToken::AccentSoft);
    let g = graph(&followed, mode);
    assert_eq!(g.parents(ColorToken::StateSelected), [Parent::Role(ColorToken::AccentSoft)]);
    assert!(!driven(&g, Seed::Neutral).contains(&ColorToken::StateSelected));
    let accent = g.driven_by(Seed::Accent);
    assert_eq!(accent.iter().find(|d| d.token == ColorToken::StateSelected).map(|d| d.reached), Some(Reached::Through(ColorToken::AccentSoft)));
}

#[test]
fn hand_set_roles_are_listed_under_the_seeds_they_would_read() {
    let mut pinned = theme();
    for token in [ColorToken::AccentIndicator, ColorToken::TextOnAccentIndicator] {
        pinned.pins.dark.colors.insert(token, Rgba::rgb(0x40, 0x40, 0x40));
    }
    let g = graph(&pinned, Mode::Dark);
    let by_hand = g.hand_set_under(Seed::Accent);
    assert!(by_hand.contains(&ColorToken::AccentIndicator), "a pin on a step the seed takes");
    assert!(by_hand.contains(&ColorToken::TextOnAccentIndicator), "a pin on a role that reads another pinned role of the seed");
    assert!(!driven(&g, Seed::Accent).contains(&ColorToken::AccentIndicator), "driven_by still stops at pins");
    assert!(!by_hand.contains(&ColorToken::AccentBorder), "a role that follows a pinned role is in neither list");
    assert!(!g.hand_set_under(Seed::Neutral).contains(&ColorToken::AccentIndicator));
}

#[test]
fn every_role_says_where_it_shows() {
    for &t in ColorToken::ALL {
        let line = where_it_shows(t);
        assert!(!line.is_empty() && line.len() <= 34 && line == line.to_lowercase(), "{}: {line}", t.path());
    }
}

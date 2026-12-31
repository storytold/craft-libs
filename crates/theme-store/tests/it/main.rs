//! The screen tests of craft-theme-store, folded into the lib's test target.

use craft_theme::builtins;
use craft_theme_store::ui::AppearancePage;
use craft_theme_store::{SelectionChange, SuiteClient};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};

/// The page over a memory suite with the first built-in theme a favourite; `keep_only` leaves out favourites, Size and
/// Contrast, as an app with its own appearance setting does.
fn page(keep_only: bool) -> Fixture {
    let favorites = vec![builtins()[0].id.clone()];
    let mut draft = SelectionChange::default();
    let mut fixture = Fixture::new(move |ui| {
        let client = SuiteClient::memory().app_view(&crate::tests::app("gallery"));
        let page = AppearancePage::new(&client, Bind::bound(&mut draft)).favorites(&favorites);
        let page = if keep_only { page.can_favorite(false).size(false).contrast(false) } else { page };
        page.show(ui);
    });
    fixture.settle();
    fixture
}

/// The Sequencer chip's lamp dot is lit in the theme's accent, the colour of its on steps, not a status colour: an app
/// whose good and accent differ shows a violet lamp where its theme's accent is violet.
#[trial]
fn the_sequencer_chips_dot_is_the_themes_accent() {
    use craft_theme::{Appearance, Contrast, Mode, Size, TextSize};
    use craft_theme_store::ui::{ThemeChip, ThemeChipLook};
    use craft_ui::contract::Show as _;
    let theme = builtins()[0].clone();
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let colors = craft_theme::resolve(&theme, appearance, None).tokens.color;
    let egui = |rgba: craft_theme::Rgba| {
        let [r, g, b, a] = rgba.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    let (accent, good) = (egui(colors.accent.indicator), egui(colors.status.good.solid));
    assert_ne!(accent, good, "the trial's theme tells the accent from the good colour");
    let shown = theme.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ThemeChip::new(&shown, true).look(ThemeChipLook::Sequencer).can_favorite(false).show(ui);
    });
    fixture.settle();
    let dots: Vec<egui::Color32> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Circle(circle) => Some(circle.fill),
            _ => None,
        })
        .collect();
    assert!(dots.contains(&accent), "the dot is the accent: {dots:?}");
    assert!(!dots.contains(&good), "no dot is the good colour: {dots:?}");
}

// An app that keeps its own appearance shows only what it keeps: no Size or Contrast row and no favourite star, while
// the mode, theme and Motion rows stay; the full page has them all.
#[trial]
fn an_app_with_its_own_appearance_shows_only_the_rows_it_keeps() {
    let star = format!("Remove from Favorites: {}", builtins()[0].name);
    let full = page(false);
    for label in ["Size", "Contrast", star.as_str()] {
        assert!(full.by_label(label).is_some(), "the full page has {label}");
    }
    let kept = page(true);
    for label in ["Size", "Contrast", star.as_str()] {
        assert!(kept.by_label(label).is_none(), "the kept page leaves out {label}");
    }
    for label in ["Appearance Mode", "Light Theme", "Dark Theme", "Motion"] {
        assert!(kept.by_label(label).is_some(), "the kept page keeps {label}");
    }
}

/// A change of a scope's settings.
type Change = fn(&mut craft_ui::runtime::env::Overrides);

/// The size of the first theme's Sequencer chip with `change` around it.
fn sequencer(change: Change) -> egui::Vec2 {
    use craft_theme_store::ui::{ThemeChip, ThemeChipLook};
    use craft_ui::contract::{Show as _, ShowContainer as _};
    let size = std::rc::Rc::new(std::cell::Cell::new(egui::Vec2::ZERO));
    let seen = size.clone();
    let theme = builtins()[0].clone();
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::layout_components::Stack::new().show(ui, |ui, _| {
            let chip = ThemeChip::new(&theme, true).look(ThemeChipLook::Sequencer);
            seen.set(craft_ui::runtime::env::with_env(ui, change, |ui| chip.show(ui)).response.rect.size());
        });
    });
    fixture.settle();
    size.get()
}

/// Each part of the Sequencer miniature an app changes by ten points changes the chip by as much for every time it
/// stands in it.
#[trial]
fn a_sequencer_chip_is_as_large_as_its_parts() {
    use craft_theme_store::ui::ThemeChipStyle;
    use craft_ui::style::Adjust;
    static STEP: Adjust<ThemeChipStyle> = Adjust::new("test.step", |style, _| style.step += 10.0);
    static STEP_GAP: Adjust<ThemeChipStyle> = Adjust::new("test.step-gap", |style, _| style.step_gap += 10.0);
    static WELL: Adjust<ThemeChipStyle> = Adjust::new("test.well", |style, _| style.well += 10.0);
    static NARROW: Adjust<ThemeChipStyle> = Adjust::new("test.narrow", |style, _| style.step -= 10.0);
    static WELL_PAD: Adjust<ThemeChipStyle> = Adjust::new("test.well-pad", |style, _| style.well_pad += 10.0);
    static STRIP: Adjust<ThemeChipStyle> = Adjust::new("test.strip", |style, _| style.strip += 10.0);
    static INSET: Adjust<ThemeChipStyle> = Adjust::new("test.inset", |style, _| style.inset += 10.0);
    static NAME: Adjust<ThemeChipStyle> = Adjust::new("test.name", |style, _| style.name = craft_theme::TypeRole::PageTitle);
    let shared = sequencer(|_| {});
    let rows: [(&str, Change, egui::Vec2); 7] = [
        ("step", |scope| _ = scope.adjust(&STEP), egui::vec2(40.0, 0.0)),
        ("narrower step", |scope| _ = scope.adjust(&NARROW), egui::vec2(-40.0, 0.0)),
        ("step gap", |scope| _ = scope.adjust(&STEP_GAP), egui::vec2(30.0, 20.0)),
        ("well", |scope| _ = scope.adjust(&WELL), egui::vec2(0.0, 10.0)),
        ("well pad", |scope| _ = scope.adjust(&WELL_PAD), egui::vec2(20.0, 0.0)),
        ("strip", |scope| _ = scope.adjust(&STRIP), egui::vec2(0.0, 10.0)),
        ("inset", |scope| _ = scope.adjust(&INSET), egui::vec2(20.0, 20.0)),
    ];
    for (name, change, by) in rows {
        let grown = sequencer(change) - shared;
        assert!((grown - by).abs().max_elem() < 0.6, "{name}: {grown:?}, not {by:?}");
    }
    let name = sequencer(|scope| _ = scope.adjust(&NAME)) - shared;
    assert!(name.x.abs() < 0.6 && name.y > 2.0, "a larger name: {name:?}");
}

/// The badge takes the pointer over the whole star an app enlarged.
#[trial]
fn an_enlarged_star_is_pressed_to_its_edge() {
    use craft_theme_store::ui::{ThemeChip, ThemeChipStyle};
    use craft_ui::contract::{Show as _, ShowContainer as _};
    use craft_ui::style::Adjust;
    static STAR: Adjust<ThemeChipStyle> = Adjust::new("test.star", |style, _| style.star = style.badge * 2.0);
    // Whether a press further from the chip's top end corner than the shared badge reaches is one on the star.
    let pressed = |change: Change| {
        let seen = std::rc::Rc::new(std::cell::Cell::new((egui::Rect::NOTHING, 0.0, false)));
        let out = seen.clone();
        let theme = builtins()[0].clone();
        let mut fixture = Fixture::new(move |ui| {
            craft_ui::layout_components::Stack::new().show(ui, |ui, _| {
                let badge = craft_ui::runtime::env::Env::of(ui).tokens.size.icon.md;
                let shown = craft_ui::runtime::env::with_env(ui, change, |ui| ThemeChip::new(&theme, true).favorite(true).show(ui));
                out.set((shown.response.rect, badge, out.get().2 || shown.favorite_clicked));
            });
        });
        fixture.settle();
        let (chip, badge, _) = seen.get();
        fixture.click_at(chip.right_top() + egui::vec2(-badge * 1.25, badge / 2.0));
        seen.get().2
    };
    assert!(!pressed(|_| {}), "past the shared badge the chip has the press");
    assert!(pressed(|scope| _ = scope.adjust(&STAR)), "the enlarged star takes the press");
}

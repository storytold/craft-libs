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

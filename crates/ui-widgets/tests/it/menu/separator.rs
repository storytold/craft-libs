//! Menu separators: a strong separator draws a rule that must be seen, where a plain one keeps the theme's decorative
//! divider (storytold/photocraft#18699: the groups of the Layers panel's new-layer menu were hard to tell apart).

use craft_behavior::MotionMode;
use craft_theme::{Contrast, Mode, Rgba, contrast_ratio};
use craft_ui::buttons::Button;
use craft_ui::contract::{Entry, Show as _, Trigger};
use craft_ui::menu::Menu;
use craft_ui::testing::style::tokens;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape};

/// The rows of the menu, top to bottom: a plain separator after the first, a strong one after the second.
const ROWS: [&str; 3] = ["Levels", "Curves", "Solid Color"];

/// The menu the tests open: three rows, a plain separator between the first two and a strong one between the last two.
fn menu_fixture() -> Fixture {
    Fixture::new(|ui| {
        let opener = Button::new("New layer").show(ui);
        let entries =
            [Entry::new(1_u8, ROWS[0]), Entry::separator(), Entry::new(2_u8, ROWS[1]), Entry::strong_separator(), Entry::new(3_u8, ROWS[2])];
        let _ = Menu::new("Layer kinds").opened_by(&opener, Trigger::Click).pick(ui, &entries);
    })
}

/// The ink of each level line painted in the gap between the rows `above` and `below`, across most of their width.
fn rules_between(shapes: &[Shape], above: Rect, below: Rect) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points: [from, to], stroke }
                if (from.y - to.y).abs() < 0.5
                    && from.y > above.bottom() - 0.5
                    && from.y < below.top() + 0.5
                    && (to.x - from.x).abs() > above.width() / 2.0 =>
            {
                Some(stroke.color)
            }
            _ => None,
        })
        .collect()
}

/// In dark and light mode, at standard and high contrast: the strong separator's rule reaches the non-text minimum
/// (3:1, 4.5:1 at high contrast) on the menu's surface, the plain separator keeps the theme's divider ink, and both
/// take the same room between their rows.
#[trial]
fn a_strong_menu_separator_reaches_the_non_text_minimum_and_a_plain_one_keeps_the_divider() {
    for (mode, contrast, minimum) in [
        (Mode::Dark, Contrast::Standard, 3.0),
        (Mode::Light, Contrast::Standard, 3.0),
        (Mode::Dark, Contrast::High, 4.5),
        (Mode::Light, Contrast::High, 4.5),
    ] {
        let case = format!("{mode:?} {contrast:?}");
        let theme = tokens(mode, contrast);
        let surface = theme.color.surface.panel;
        let ratio_on_surface = |ink: Rgba| contrast_ratio(craft_theme::over(ink, surface), surface);
        let mut fixture = menu_fixture();
        fixture.theme(mode, contrast).motion(MotionMode::Off).settle();
        let opener = fixture.by_label("New layer").expect("the opener has a node");
        fixture.click(&opener).settle();
        let rows = ROWS.map(|label| fixture.by_label(label).map(|row| row.rect));
        let [Some(first), Some(second), Some(third)] = rows else {
            panic!("{case}: the open menu shows every row: {rows:?}");
        };
        let shapes = fixture.frame_shapes();
        let plain = rules_between(&shapes, first, second);
        let strong = rules_between(&shapes, second, third);
        assert_eq!(plain.len(), 1, "{case}: one rule between the first two rows: {plain:?}");
        assert_eq!(strong.len(), 1, "{case}: one rule between the last two rows: {strong:?}");
        let (plain, strong) = (ratio_on_surface(Rgba::from(plain[0])), ratio_on_surface(Rgba::from(strong[0])));
        let divider = ratio_on_surface(theme.color.line.divider);
        assert!((plain - divider).abs() < 0.05, "{case}: the plain separator keeps the divider ink: {plain:.2}:1, the divider {divider:.2}:1");
        assert!(strong >= minimum, "{case}: the strong separator reads {strong:.2}:1 on the menu, below {minimum}:1 (plain {plain:.2}:1)");
        assert!(
            (second.top() - first.bottom() - (third.top() - second.bottom())).abs() < 0.5,
            "{case}: both separators take the same room: {first:?} {second:?} {third:?}"
        );
    }
}

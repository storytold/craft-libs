//! The default button's ring (`line.default_edge`): a theme that sets it (Classic) rings the button Enter activates,
//! and only that one, whatever the other buttons' variants.

use craft_theme::{Contrast, Mode, ThemeId, Variant};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape};

/// The black rectangles a Classic dialog paints with a body button in the primary look, a Cancel and an OK, and the
/// rectangles of the body button and OK. `enter` is whether Enter answers OK.
fn black_rects(enter: bool) -> (Vec<Rect>, Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let _ = Dialog::new("About")
            .opened(Bind::bound(&mut open))
            .close_on_enter(enter)
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                let _ = Button::new("Join us").variant(Variant::PRIMARY).show(ui);
            });
    });
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::Standard).pixels_per_point(1.0);
    fixture.idle(30);
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let (join, ok) = (rect("Join us"), rect("OK"));
    let rings = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.color == Color32::BLACK && rect.stroke.width > 0.0 => Some(rect.rect),
            _ => None,
        })
        .collect();
    (rings, join, ok)
}

/// Whether `ring` frames the button at `button`: it lies within a pixel of the button's edges.
fn frames(ring: Rect, button: Rect) -> bool {
    button.expand(1.0).contains_rect(ring) && ring.contains_rect(button.shrink(1.0))
}

#[trial]
fn classic_rings_the_default_button_only() {
    let (rings, join, ok) = black_rects(true);
    assert!(rings.iter().any(|&ring| frames(ring, ok)), "OK, which Enter answers, is ringed: {rings:?} around {ok:?}");
    assert!(!rings.iter().any(|&ring| frames(ring, join)), "the primary body button is not: {rings:?} around {join:?}");
    let (rings, _, ok) = black_rects(false);
    assert!(!rings.iter().any(|&ring| frames(ring, ok)), "OK is not ringed when Enter does not answer it: {rings:?}");
}

//! `Icon`'s inks: the muted ink paints a glyph dimmer than the panel's ink.

use craft_behavior::IconId;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Icon;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::style::Ink;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Regression: an icon asked for the muted ink painted in the panel's text colour, so a glyph meant to sit back beside
/// its subject (a sampler's eyedropper beside its swatch) drew the eye as much as the subject.
#[trial]
fn a_muted_icon_paints_in_the_muted_text_colour_and_a_plain_one_in_the_normal() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        let plain = Icon::new(IconSpec::svg(IconId::new("settings"))).id_salt("plain").show(ui).rect;
        let muted = Icon::new(IconSpec::svg(IconId::new("settings")).ink(Ink::Muted)).id_salt("muted").show(ui).rect;
        held.set((plain, muted, color(text.normal.0), color(text.muted.0)));
    });
    fixture.room(Vec2::new(200.0, 200.0));
    fixture.settle();
    let (plain, muted, normal, dim) = seen.get();
    assert_ne!(normal, dim, "the themes the fixture uses tell the muted ink from the normal one");
    let shapes = fixture.frame_shapes();
    let tints = |rect: Rect| -> Vec<Color32> {
        let mut tints: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if rect.contains(mesh.calc_bounds().center()) => {
                    Some(mesh.vertices.iter().map(|vertex| vertex.color).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .filter(|color| color.a() > 0)
            .collect();
        tints.dedup();
        tints
    };
    let (plain_tints, muted_tints) = (tints(plain), tints(muted));
    assert!(
        !plain_tints.is_empty() && plain_tints.iter().all(|tint| *tint == normal),
        "a plain icon paints in text.normal {normal:?}: {plain_tints:?}"
    );
    assert!(!muted_tints.is_empty() && muted_tints.iter().all(|tint| *tint == dim), "a muted icon paints in text.muted {dim:?}: {muted_tints:?}");
}

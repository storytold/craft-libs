//! `ActiveLook::Inverted`: a selected icon button lies on the `surface.inverse` tile, apart from the soft accent
//! tile of the default look.

use craft_behavior::IconId;
use craft_ui::buttons::{ActiveLook, IconButton};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::Color32;
use std::cell::Cell;
use std::rc::Rc;

/// The theme colours the test tells apart: `surface.inverse` and `accent.soft`.
#[derive(Clone, Copy)]
struct Tiles {
    inverse: Color32,
    accent_soft: Color32,
}

/// The fills of the frame's filled rects, and the theme's tile colours, for a selected icon button under `look`.
fn fills(look: ActiveLook) -> (Vec<Color32>, Tiles) {
    let tiles = Rc::new(Cell::new(Tiles { inverse: Color32::TRANSPARENT, accent_soft: Color32::TRANSPARENT }));
    let seen = tiles.clone();
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let color = &env.tokens.tokens().color;
        let rgba = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        seen.set(Tiles { inverse: rgba(color.surface.inverse.0), accent_soft: rgba(color.accent.soft.0) });
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                let _ = IconButton::new(IconId::new("bookmark")).label("Bookmarks").selected(true).show(ui);
            },
        );
    });
    fixture.room(egui::vec2(120.0, 80.0)).settle();
    let fills = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect.fill),
            _ => None,
        })
        .collect();
    (fills, tiles.get())
}

#[trial]
fn a_selected_button_under_the_inverted_look_lies_on_the_inverse_surface() {
    let (inverted, tiles) = fills(ActiveLook::Inverted);
    assert!(inverted.contains(&tiles.inverse), "the selected button's tile is surface.inverse: {inverted:?}");
    let (accent, _) = fills(ActiveLook::Accent);
    assert!(accent.contains(&tiles.accent_soft), "the default look draws its soft accent tile: {accent:?}");
    assert!(!accent.contains(&tiles.inverse), "the default look does not take the inverse tile: {accent:?}");
}

//! `ActiveLook::Inverted`: a selected icon button lies on the `surface.inverse` tile, apart from the soft accent
//! tile of the default look, and a button that is not selected keeps its clear rest.

use craft_behavior::IconId;
use craft_ui::buttons::{ActiveLook, IconButton};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::Color32;
use std::cell::Cell;
use std::rc::Rc;

/// The fills of the frame's filled rects, and the theme's `surface.inverse`, for a `selected` icon button under `look`.
fn fills(look: ActiveLook, selected: bool) -> (Vec<Color32>, Color32) {
    let inverse = Rc::new(Cell::new(Color32::TRANSPARENT));
    let seen = inverse.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.inverse.0;
        seen.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                let _ = IconButton::new(IconId::new("bookmark")).label("Bookmarks").selected(selected).show(ui);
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
    (fills, inverse.get())
}

#[trial]
fn a_selected_button_under_the_inverted_look_lies_on_the_inverse_surface() {
    let (inverted, inverse) = fills(ActiveLook::Inverted, true);
    assert!(inverted.contains(&inverse), "the selected button's tile is surface.inverse: {inverted:?}");
    let (accent, _) = fills(ActiveLook::Accent, true);
    assert!(!accent.contains(&inverse), "the default look keeps its soft accent tile: {accent:?}");
}

#[trial]
fn a_button_that_is_not_selected_keeps_its_clear_rest_under_the_inverted_look() {
    let (rest, inverse) = fills(ActiveLook::Inverted, false);
    assert!(!rest.contains(&inverse), "only the selected button takes the inverse tile: {rest:?}");
}

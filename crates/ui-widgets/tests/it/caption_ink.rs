//! `CaptionInk`: a field's caption in the muted ink by default and in the faint ink under `CaptionInk::Faint`, so a
//! readout's captions stand back from its values (FilmCraft's Info panel).

use craft_ui::contract::{CaptionInk, Props as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

#[trial]
fn a_faint_caption_paints_in_the_faint_ink_and_a_plain_one_in_the_muted() {
    let inks = Rc::new(Cell::new((Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = inks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        held.set((color(text.muted.0), color(text.faint.0)));
        Field::new("Speed").id_salt("plain").value("12 fps").show(ui, |ui, _| {
            craft_ui::contract::Show::show(Text::new("12 fps"), ui);
        });
        with_env(
            ui,
            |overrides| {
                overrides.values.set(CaptionInk::Faint);
            },
            |ui| {
                Field::new("Codec").id_salt("faint").value("H.264").show(ui, |ui, _| {
                    craft_ui::contract::Show::show(Text::new("H.264"), ui);
                });
            },
        );
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let (muted, faint) = inks.get();
    assert_ne!(muted, faint, "the fixture's theme tells the faint ink from the muted one");
    let caption = |name: &str| -> Rect {
        fixture
            .texts()
            .iter()
            .find(|painted| painted.text.starts_with(name))
            .map(|painted| painted.rect)
            .unwrap_or_else(|| panic!("{name} is painted"))
    };
    let (plain, quiet) = (caption("Speed"), caption("Codec"));
    let shapes = fixture.frame_shapes();
    let tints = |rect: Rect| -> Vec<Color32> {
        let mut tints: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) if rect.contains(text.visual_bounding_rect().center()) => {
                    Some(text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter().map(|vertex| vertex.color)).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .filter(|color| color.a() > 0)
            .collect();
        tints.sort_by_key(|color| color.to_array());
        tints.dedup();
        tints
    };
    assert_eq!(tints(plain), [muted], "a caption rests in text.muted");
    assert_eq!(tints(quiet), [faint], "a faint caption paints in text.faint");
}

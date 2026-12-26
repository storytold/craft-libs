//! Selected text in a field: the fill behind it stands apart from the field's own fill, and the selected text reads on
//! that fill.

use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio, text_contrast_min};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Color32, Key, Modifiers, Shape};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The least contrast between the selection, as it shows over the field, and the field's fill. A fill that misses it
/// looks like the unselected field: 1.06:1 in the light gray theme before the fix.
const SELECTION_APART: f64 = 1.2;

/// The text the field holds.
const TEXT: &str = "1 pt";

/// The text shapes among `shapes`, those inside a `Shape::Vec` included.
fn text_shapes<'a>(shapes: &'a [Shape], out: &mut Vec<&'a egui::epaint::TextShape>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => text_shapes(shapes, out),
            Shape::Text(text) => out.push(text),
            _ => {}
        }
    }
}

/// `color` (premultiplied, as a mesh holds it) laid over the opaque `under`.
fn over(color: Color32, under: Rgba) -> Rgba {
    let keep = 255 - u16::from(color.a());
    let mix = |top: u8, bottom: u8| (u16::from(top) + (u16::from(bottom) * keep + 127) / 255).min(255) as u8;
    let [r, g, b, _] = under.0;
    Rgba::rgb(mix(color.r(), r), mix(color.g(), g), mix(color.b(), b))
}

/// The fill egui laid behind the selected text, and the ink of the selected glyphs, in the field's galley.
fn selection_colors(fixture: &mut Fixture) -> (Color32, Color32) {
    let shapes = fixture.frame_shapes();
    let mut texts = Vec::new();
    text_shapes(&shapes, &mut texts);
    let text = texts.into_iter().find(|text| text.galley.job.text == TEXT).expect("the field paints its text");
    let row = &text.galley.rows[0].row;
    let mesh = &row.visuals.mesh;
    // egui puts the selection's triangles just before the glyphs' in the row's indices.
    let index = *mesh.indices.get(row.visuals.glyph_index_start).expect("a selection rectangle in the row");
    let fill = mesh.vertices[index as usize].color;
    let glyph = row.glyphs.first().expect("a glyph").first_vertex as usize;
    (fill, mesh.vertices[glyph].color)
}

/// With all of a field's text selected, in the light gray theme (where the field fill and the old selection fill were
/// nearly equal), the classic theme (where the old selection put dark text on a dark fill) and a dark theme, the
/// selection stands apart from the field and the selected text keeps the text contrast minimum on it.
#[trial]
fn selected_text_shows_on_a_fill_apart_from_the_field() {
    for (theme, mode) in [("craft.pro-light-gray", Mode::Light), ("craft.classic", Mode::Light), ("craft.pro", Mode::Dark)] {
        let value = Rc::new(RefCell::new(TEXT.to_owned()));
        let field_fill = Rc::new(Cell::new(Rgba::BLACK));
        let (shown, fill_seen) = (value.clone(), field_fill.clone());
        let mut fixture = Fixture::new(move |ui| {
            fill_seen.set(Env::of(ui).tokens.tokens().color.surface.sunken);
            TextField::new("Weight", Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
        fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).theme(mode, Contrast::Standard).settle();
        let field = fixture.by_label("Weight").expect("the field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).settle();
        let (selection, ink) = selection_colors(&mut fixture);
        let (field_fill, shown) = (field_fill.get(), over(selection, field_fill.get()));
        let apart = contrast_ratio(shown, field_fill);
        assert!(apart >= SELECTION_APART, "{theme} {mode:?}: the selection {shown:?} on the field {field_fill:?} is {apart:.2}:1");
        let read = contrast_ratio(Rgba::rgb(ink.r(), ink.g(), ink.b()), shown);
        assert!(read >= text_contrast_min(Contrast::Standard), "{theme} {mode:?}: the selected text is {read:.2}:1 on the selection");
        assert_eq!(*value.borrow(), TEXT, "selecting changes no text");
    }
}

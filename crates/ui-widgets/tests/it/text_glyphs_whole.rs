//! A `Text` shows its glyphs whole.

use craft_ui::contract::Show as _;
use craft_ui::display::Text;
use craft_ui::style::TypeRole;
use craft_ui::testing::{Fixture, trial};

/// Lines that end in letters of different shapes, and a sentence.
const LINES: &[&str] = &["Layer W", "Layer f", "Layer k", "Layer y", "Layer /", "Overflow", "Skip this layer?", "Results for similar fonts:"];
/// How far float error may leave a count of pixels from the whole number it stands for.
const PIXEL_ERROR: f32 = 0.01;

/// Every pixel a text draws its glyphs on is inside its clip, wherever in a pixel the text starts, in every role and at
/// every scale. egui draws glyphs on whole pixels and a renderer cuts at whole pixels, so the pixels are counted as
/// they do. Guards against a text clipped to the rect it measured: the measure adds up advances, and the last glyph of
/// a line can end one pixel after them, which cut the last column of that glyph in a stock egui layout.
#[trial]
fn a_text_draws_its_glyphs_inside_its_clip() {
    let mut cut = Vec::new();
    for scale in [1.0_f32, 1.25, 1.5, 2.0] {
        for step in 0_u8..8 {
            let start = f32::from(step) / 8.0;
            for role in [TypeRole::Body, TypeRole::Caption, TypeRole::Label, TypeRole::Title] {
                let mut fixture = Fixture::new(move |ui| {
                    ui.add_space(start);
                    for line in LINES {
                        ui.horizontal(|ui| {
                            ui.add_space(start);
                            Text::new(*line).role(role).show(ui);
                        });
                    }
                });
                fixture.pixels_per_point(scale).settle();
                for (clip, shape) in fixture.frame_clipped_shapes() {
                    let egui::Shape::Text(text) = shape else { continue };
                    let pixels = |at: egui::Pos2| (at.to_vec2() * scale).round();
                    let (origin, drawn) = (pixels(text.pos), text.visual_bounding_rect().translate(-text.pos.to_vec2()));
                    let (first, last) = (origin + drawn.min.to_vec2() * scale, origin + drawn.max.to_vec2() * scale);
                    let (from, to) = (pixels(clip.min), pixels(clip.max));
                    if first.x < from.x - PIXEL_ERROR || first.y < from.y - PIXEL_ERROR || last.x > to.x + PIXEL_ERROR || last.y > to.y + PIXEL_ERROR
                    {
                        cut.push(format!(
                            "scale {scale}, start {start}, {role:?}, {:?}: pixels {first:?} to {last:?}, clip {from:?} to {to:?}",
                            text.galley.text()
                        ));
                    }
                }
            }
        }
    }
    assert!(cut.is_empty(), "{} texts are cut by their own clip, the first: {}", cut.len(), cut[0]);
}

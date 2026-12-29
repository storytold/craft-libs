#![cfg(all(feature = "interpret", feature = "test-support"))]
#![allow(clippy::unwrap_used)]

//! `RasterImage::alpha_is_shape` answers each draw of an image by the alpha source parameter (`AIS`)
//! of the graphics state at that draw (ISO 32000-2 §8.4.5 and §11.6.4.3).

use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
    font::Glyph, pattern::Pattern,
};
use craft_pdf::testing::Pdf;
use kurbo::{Affine, BezPath, Rect};

/// Whether alpha is shape for each raster image drawn, those of the glyphs of Type 3 fonts and of the
/// cells of tiling patterns included.
#[derive(Default)]
struct Shapes(Vec<bool>);

impl<'a> Device<'a> for Shapes {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, paint: &Paint<'a>, _: &PathDrawMode) {
        if let Paint::Pattern(pattern) = paint
            && let Pattern::Tiling(cell) = &**pattern
        {
            cell.interpret(self, Affine::IDENTITY, false);
        }
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, _: &GlyphDrawMode) {
        if let Glyph::Type3(glyph) = glyph {
            glyph.interpret(self, transform, glyph_transform, paint);
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, _: Affine) {
        if let Image::Raster(r) = image {
            self.0.push(r.alpha_is_shape());
        }
    }
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// A page that draws `page`, and the form /Fm that draws `form`. Both have the image /Im with a soft
/// mask, the font /F whose colored glyph `a` draws the image, the tiling pattern /P whose cell draws it,
/// and the graphics states /On and /Off with `AIS` true and false, /Alpha without `AIS` and /Bad with a
/// number for it.
fn draw(page: &str, form: &str) -> Vec<bool> {
    let states = "/ExtGState << /On << /AIS true >> /Off << /AIS false >> /Alpha << /ca 0.5 >> /Bad << /AIS 1 >> >>";
    let resources = format!("/Resources << {states} /Font << /F 8 0 R >> /Pattern << /P 10 0 R >> /XObject << /Im 5 0 R /Fm 7 0 R >> >>");
    let image = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray";
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R {resources} >>"))
        .stream("", page)
        .stream(&format!("{image} /SMask 6 0 R"), [0])
        .stream(image, [128])
        .stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] {resources}"), form)
        .obj(format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs << /a 9 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1] {resources} >>"
        ))
        .stream("", "1 0 d0 /Im Do")
        .stream(
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /Resources << /XObject << /Im 5 0 R >> >>",
            "/Im Do",
        )
        .build();
    let pdf = craft_pdf::open_slice(&bytes, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context =
        Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 10.0, 10.0), &cache, page.xref(), InterpreterSettings::default());
    let mut shapes = Shapes::default();
    craft_pdf::interpret_page(page, &mut context, &mut shapes).unwrap();
    shapes.0
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_image_reports_the_alpha_source_of_each_draw() {
    let inline = "BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID 00> EI";
    for image in ["/Im Do", inline] {
        // One state sets it, one without the entry or with a value of another type leaves it, `Q` restores it.
        let page = format!("{image} q /On gs {image} /Alpha gs {image} /Bad gs {image} /Off gs {image} /On gs Q {image}");
        assert_eq!(draw(&page, ""), [false, true, true, true, false, false], "{image}");
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_form_and_a_glyph_start_with_the_alpha_source_of_what_draws_them() {
    // The form sets it for itself only.
    assert_eq!(draw("/Fm Do /Im Do /On gs /Fm Do /Im Do", "/Im Do /On gs /Im Do /Off gs"), [false, true, false, true, true, true]);
    let glyph = "BT /F 1 Tf (a) Tj ET";
    assert_eq!(draw(&format!("{glyph} /On gs {glyph}"), ""), [false, true]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_pattern_cell_starts_with_the_alpha_source_of_the_start_of_the_content_that_sets_it() {
    let fill = "/Pattern cs /P scn 0 0 1 1 re f";
    // The page starts without it, and the form here with it, whatever each sets before its fills.
    let (page, form) = (format!("{fill} /On gs {fill} /Fm Do {fill}"), format!("{fill} /Off gs {fill} /Im Do"));
    assert_eq!(draw(&page, &form), [false, false, true, true, false, false]);
    // A form that starts without it and sets it.
    assert_eq!(draw("/Fm Do", &format!("/On gs {fill} /Im Do")), [false, true]);
}

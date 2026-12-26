//! Text read from simple fonts: the Unicode each drawn glyph gives. The text device is adapted from
//! PdfCraft a2ec27b4775f53c40cad3456936d9406611e3a8d (MIT OR Apache-2.0).
#![cfg(feature = "interpret")]
#![allow(clippy::unwrap_used, clippy::panic)]

use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
    font::Glyph,
};
use hayro_cmap::BfString;
use kurbo::{Affine, BezPath, Rect};

/// The text of each glyph drawn, `None` where the font gives none.
#[derive(Default)]
struct TextDevice {
    glyphs: Vec<Option<String>>,
}

impl Device<'_> for TextDevice {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        self.glyphs.push(glyph.as_unicode().map(|text| match text {
            BfString::Char(c) => c.to_string(),
            BfString::String(s) => s,
        }));
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The glyphs a one-page PDF draws with its font `/F1`, object 5; `extra` holds further objects.
fn drawn_glyphs(font: &str, extra: &str, content: &[u8]) -> TextDevice {
    let mut pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n\
         4 0 obj << /Length {} >> stream\n",
        content.len()
    )
    .into_bytes();
    pdf.extend_from_slice(content);
    pdf.extend_from_slice(format!("\nendstream endobj\n5 0 obj {font} endobj\n{extra}trailer << /Root 1 0 R >>\n%%EOF\n").as_bytes());
    let pdf = craft_pdf::open_slice(&pdf, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context =
        Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 300.0, 300.0), &cache, page.xref(), InterpreterSettings::default());
    let mut device = TextDevice::default();
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device
}

fn glyph_texts(font: &str, extra: &str, content: &[u8]) -> Vec<Option<String>> {
    drawn_glyphs(font, extra, content).glyphs
}

fn helvetica_texts(encoding: &str, content: &[u8]) -> Vec<String> {
    let font = format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding {encoding} >>");
    glyph_texts(&font, "", content).into_iter().map(|text| text.unwrap_or_default()).collect()
}

/// Craft patch (numbered names in a base encoding): the Windows PostScript driver names the glyphs
/// of the fonts it converts `/G41` … over WinAnsiEncoding. A numbered name at its own code reads
/// as the base encoding's character there, so 0x92 and 0x96 are a quote and a dash rather than C1
/// controls, MacRoman's 0x8A is `ä` and Standard's 0xAE is `ﬁ`. A font that names no base
/// encoding keeps Latin-1.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn numbered_glyph_names_read_through_the_base_encoding_the_font_names() {
    let names = "/Differences [65 /G41 128 /G80 133 /G85 138 /G8A 146 /G92 /G93 /G94 /G95 /G96 /G97 174 /GAE 233 /GE9]";
    let content = b"BT /F1 20 Tf 20 150 Td (A\x80\x85\x92\x93\x94\x95\x96\x97\xe9) Tj ET";
    let read = |base: &str, content: &[u8]| helvetica_texts(&format!("<< /Type /Encoding {base} {names} >>"), content).concat();
    assert_eq!(read("/BaseEncoding /WinAnsiEncoding", content), "A\u{20ac}\u{2026}\u{2019}\u{201c}\u{201d}\u{2022}\u{2013}\u{2014}\u{e9}");
    assert_eq!(read("/BaseEncoding /MacRomanEncoding", b"BT /F1 20 Tf 20 150 Td (\x8a) Tj ET"), "\u{e4}");
    assert_eq!(read("/BaseEncoding /StandardEncoding", b"BT /F1 20 Tf 20 150 Td (\xae) Tj ET"), "\u{fb01}");
    assert_eq!(read("", content), "A\u{e9}", "Latin-1 has C1 controls at 0x80-0x9F");
}

/// The base encodings' second codes for the space and the hyphen read as those characters, not
/// as U+00A0 and U+00AD, for a numbered name as for any other glyph.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn numbered_glyph_names_read_the_base_encodings_alias_codes_as_space_and_hyphen() {
    let read = |base: &str, content: &[u8]| {
        let encoding = format!("<< /Type /Encoding /BaseEncoding /{base} /Differences [160 /GA0 173 /GAD 202 /GCA] >>");
        helvetica_texts(&encoding, content).concat()
    };
    assert_eq!(read("WinAnsiEncoding", b"BT /F1 20 Tf 20 150 Td (\xa0\xad) Tj ET"), " -");
    assert_eq!(read("MacRomanEncoding", b"BT /F1 20 Tf 20 150 Td (\xca) Tj ET"), " ");
}

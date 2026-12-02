//! A TrueType CIDFont the PDF doesn't embed, named after a standard font (Arial, Times New Roman)
//! and with `Identity` CIDs or a producer's own, numbers its glyphs as the named font does. When
//! the font resolver has that font, its glyph at the CID is drawn; before, a standard font stood in
//! and drew Vietnamese letters past its own glyphs blank or as other letters.
//!
//! The named font is the fonts-build fixture `Tiny-glyf.ttf` with its `name` table rewritten to
//! call it Arial, built in memory.

use super::vertical_forms::{u16s, with_table};
use craft_pdf::interpret::font::{FontData, FontQuery, Glyph};
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
};
use kurbo::{Affine, BezPath, Rect};
use std::sync::Arc;

const TINY_GLYF: &[u8] = include_bytes!("../../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");

/// Each glyph drawn: its index, and whether it came from `face`.
struct Drawn<'f> {
    face: &'f [u8],
    glyphs: Vec<(u32, bool)>,
}

impl Device<'_> for Drawn<'_> {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        if let Glyph::Outline(glyph) = glyph {
            let from_face = glyph.font_data().is_some_and(|f| (*f.data).as_ref() == self.face);
            self.glyphs.push((glyph.glyph_id().to_u32(), from_face));
        }
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The fixture's glyph for `c`.
fn glyph(c: char) -> u16 {
    let face = ttf_parser::Face::parse(TINY_GLYF, 0).unwrap();
    face.glyph_index(c).unwrap_or_else(|| panic!("the fixture covers {c:?}")).0
}

/// A `name` table giving `family` as the family, full and PostScript name (Windows, Unicode BMP,
/// US English).
fn name_table(family: &str, postscript: &str) -> Vec<u8> {
    let strings: Vec<(u16, Vec<u8>)> =
        [(1, family), (4, family), (6, postscript)].into_iter().map(|(id, s)| (id, s.encode_utf16().flat_map(u16::to_be_bytes).collect())).collect();
    let count = u16::try_from(strings.len()).unwrap();
    let mut records = u16s(&[0, count, 6 + 12 * count]);
    let mut data = Vec::new();
    for (id, bytes) in &strings {
        let (length, offset) = (u16::try_from(bytes.len()).unwrap(), u16::try_from(data.len()).unwrap());
        records.extend(u16s(&[3, 1, 0x409, *id, length, offset]));
        data.extend(bytes);
    }
    [records, data].concat()
}

/// A page showing CID `cid` (an `Identity-H` code) in an ArialMT that the PDF doesn't embed, a
/// `CIDFontType2` of `registry`-`ordering`, whose `ToUnicode` map gives the code as "A".
fn pdf(registry: &str, ordering: &str, cid: u16) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{cid:04X}> Tj ET");
    let to_unicode = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Adobe-Identity-UCS def /CMapType 2 def
1 begincodespacerange <0000> <FFFF> endcodespacerange
1 beginbfchar <{cid:04X}> <0041> endbfchar
endcmap CMapName currentdict /CMap defineresource pop end end"
    );
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /ArialMT-Identity-H /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 8 0 R >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /ArialMT /CIDSystemInfo << /Registry ({registry}) /Ordering ({ordering}) /Supplement 0 >>
  /FontDescriptor 7 0 R /DW 1000 >> endobj
7 0 obj << /Type /FontDescriptor /FontName /ArialMT /Flags 32 /FontBBox [-665 -325 2000 1040] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 >> endobj
8 0 obj << /Length {} >> stream
{to_unicode}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len(),
        to_unicode.len()
    )
    .into_bytes()
}

/// The glyphs drawn for `pdf`'s page, whose resolver answers a query for a font by name with
/// `named` (when given) and every other query with a standard font.
fn drawn(pdf: &[u8], named: Option<&[u8]>) -> Vec<(u32, bool)> {
    drawn_in(pdf, named, TINY_GLYF)
}

/// [`drawn`], telling whether each glyph came from `face`.
fn drawn_in(pdf: &[u8], named: Option<&[u8]>, face: &[u8]) -> Vec<(u32, bool)> {
    let named: Option<FontData> = named.map(|f| Arc::new(f.to_vec()) as FontData);
    let resolver = move |query: &FontQuery| match (query, &named) {
        (FontQuery::Fallback(_), Some(named)) => Some((named.clone(), 0)),
        (FontQuery::Fallback(query), None) => Some(query.pick_standard_font().get_font_data()),
        (FontQuery::Standard(standard), _) => Some(standard.get_font_data()),
    };
    let settings = InterpreterSettings { font_resolver: Arc::new(resolver), ..InterpreterSettings::default() };
    let pdf = craft_pdf::open_slice(pdf, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 100.0, 100.0), &cache, page.xref(), settings);
    let mut device = Drawn { face, glyphs: Vec::new() };
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device.glyphs
}

/// The fixture, named Arial.
fn arial() -> Vec<u8> {
    with_table(TINY_GLYF, b"name", Some(&name_table("Arial", "ArialMT")))
}

/// With the named font, the CID is its glyph index, whether the CIDs are `Identity` or a
/// producer's own collection, and even where the `ToUnicode` map tells another character.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_named_true_type_cid_font_draws_its_glyph_index_in_the_named_font() {
    let arial = arial();
    let bracket = glyph('\u{300C}');
    assert_ne!(bracket, glyph('A'), "the CID's glyph is not the one the text tells");
    for (registry, ordering) in [("Adobe", "Identity"), ("Producer", "Custom")] {
        let drawn = drawn_in(&pdf(registry, ordering, bracket), Some(&arial), &arial);
        assert_eq!(drawn, [(u32::from(bracket), true)], "{registry}-{ordering}: the named font's glyph at the CID");
    }
}

/// A resolver without the named font, or one answering with a face of another name, leaves the
/// standard stand-in as before.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn without_the_named_font_a_standard_font_stands_in() {
    let page = pdf("Adobe", "Identity", glyph('A'));
    for (which, named) in [("no named font", None), ("a face of another name", Some(TINY_GLYF))] {
        let drawn = drawn(&page, named);
        assert!(!drawn.is_empty() && drawn.iter().all(|(_, from_face)| !from_face), "{which}: the standard font draws it");
    }
}

/// CIDs of an Adobe collection are not glyph indexes, so even a resolver offering the named font
/// leaves them to the standard stand-in.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_adobe_collection_keeps_the_standard_stand_in() {
    let arial = arial();
    let drawn = drawn_in(&pdf("Adobe", "Japan1", glyph('A')), Some(&arial), &arial);
    assert!(drawn.iter().all(|(_, from_face)| !from_face), "the named font is not used: {drawn:?}");
}

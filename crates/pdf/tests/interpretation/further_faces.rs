//! A Type 0 font the PDF doesn't embed draws through a substitute; a character the substitute
//! lacks is drawn by the first of `InterpreterSettings::further_faces` that has it (vendored
//! hayro-interpret, PdfCraft #5352, PdfCraft #5329). Also: which fonts of a CJK collection take a
//! standard face, and what an Adobe-KR CID with no Unicode draws.
//!
//! The faces are the fonts-build fixture `Tiny-glyf.ttf`; a substitute that lacks a character is
//! that fixture with its `cmap` replaced by one that maps a single other character.

use super::vertical_forms::{TINY_GLYF, cmap, glyph, vertical_bracket, with_table};
use craft_pdf::interpret::font::{FontData, FontQuery, Glyph, StandardFont};
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
};
use kurbo::{Affine, BezPath, Rect};
use std::sync::{Arc, Mutex};

/// A glyph drawn: its id, whether the device gets the font program, and whether it has an outline.
#[derive(Debug, PartialEq)]
struct Drawn {
    id: u32,
    has_font_data: bool,
    has_outline: bool,
}

#[derive(Default)]
struct Glyphs(Vec<Drawn>);

impl Device<'_> for Glyphs {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        if let Glyph::Outline(glyph) = glyph {
            self.0.push(Drawn {
                id: glyph.glyph_id().to_u32(),
                has_font_data: glyph.font_data().is_some(),
                has_outline: !glyph.outline().is_empty(),
            });
        }
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// A page showing `code` in a non-embedded CID font named `name` of collection `ordering`
/// (registry Adobe), through CMap `encoding`.
fn pdf(name: &str, ordering: &str, encoding: &str, code: &str) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{code}> Tj ET");
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /{encoding} /DescendantFonts [6 0 R] >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType0 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement 0 >>
  /FontDescriptor 7 0 R /DW 1000 >> endobj
7 0 obj << /Type /FontDescriptor /FontName /{name} /Flags 6 /FontBBox [-170 -331 1024 903] /ItalicAngle 0 /Ascent 752 /Descent -271 /CapHeight 742 /StemV 54 >> endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len()
    )
    .into_bytes()
}

/// A page showing `code` in a Ryumin-Light of Adobe-Japan1 through `encoding`.
fn japanese(encoding: &str, code: &str) -> Vec<u8> {
    pdf("Ryumin-Light", "Japan1", encoding, code)
}

/// The glyphs drawn for `pdf`'s page with `substitute` for every font and `further` as its
/// further faces.
fn draw(pdf: &[u8], substitute: &[u8], further: &[&[u8]]) -> Vec<Drawn> {
    let substitute: FontData = Arc::new(substitute.to_vec());
    let further: Vec<(FontData, u32)> = further.iter().map(|face| (Arc::new(face.to_vec()) as FontData, 0)).collect();
    let settings = InterpreterSettings {
        font_resolver: Arc::new(move |_| Some((substitute.clone(), 0))),
        further_faces: Arc::new(move |_| further.clone()),
        ..Default::default()
    };
    draw_with(pdf, settings)
}

fn draw_with(pdf: &[u8], settings: InterpreterSettings) -> Vec<Drawn> {
    let pdf = craft_pdf::open_slice(pdf, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 100.0, 100.0), &cache, page.xref(), settings);
    let mut device = Glyphs::default();
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device.0
}

/// The fixture with a `cmap` that maps only 「, so it lacks "A".
fn without_a() -> Vec<u8> {
    with_table(TINY_GLYF, b"cmap", Some(&cmap('「', glyph('「'))))
}

/// "A" (U+0041) is missing from the substitute: with no further faces it draws .notdef; with a
/// further face that has it, it draws that face's "A", whose outline the interpreter
/// gives, and whose font program it does not hand out as the substitute's.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_further_face_draws_a_character_the_substitute_lacks() {
    let page = japanese("UniJIS-UCS2-H", "0041");
    let substitute = without_a();

    let alone = draw(&page, &substitute, &[]);
    assert_eq!(alone.iter().map(|g| g.id).collect::<Vec<_>>(), [0], "without further faces: .notdef");

    let lacking = with_table(TINY_GLYF, b"cmap", Some(&cmap('、', glyph('、'))));
    let helped = draw(&page, &substitute, &[&lacking, TINY_GLYF]);
    let [drawn] = helped.as_slice() else { panic!("one glyph: {helped:?}") };
    assert!(drawn.has_outline, "the further face draws the A: {drawn:?}");
    assert!(!drawn.has_font_data, "the substitute's program is not this glyph's: {drawn:?}");
    assert_ne!(drawn.id, u32::from(glyph('A')), "the glyph id says which face it is from");
    assert_eq!(drawn.id & 0xFFFF, u32::from(glyph('A')), "and keeps the face's own glyph");
}

/// A character the substitute has is drawn by the substitute, further faces or not, and a CID that
/// is its character's vertical form still takes the substitute's vertical glyph (patch 107).
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_substitute_comes_first_and_keeps_its_vertical_forms() {
    let horizontal = draw(&japanese("UniJIS-UCS2-H", "300C"), TINY_GLYF, &[TINY_GLYF]);
    assert_eq!(horizontal.iter().map(|g| g.id).collect::<Vec<_>>(), [u32::from(glyph('「'))]);
    assert!(horizontal[0].has_font_data, "a substitute glyph comes with the substitute's program");

    let vertical = draw(&japanese("UniJIS-UCS2-V", "300C"), TINY_GLYF, &[TINY_GLYF]);
    assert_eq!(vertical.iter().map(|g| g.id).collect::<Vec<_>>(), [u32::from(vertical_bracket())]);
}

/// A vertical form the substitute lacks the character for is drawn by a further face, in that
/// face's ordinary form: a further face's glyph is never substituted vertically.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_further_faces_glyph_is_not_turned_vertical() {
    let substitute = with_table(TINY_GLYF, b"cmap", Some(&cmap('A', glyph('A'))));
    let drawn = draw(&japanese("UniJIS-UCS2-V", "300C"), &substitute, &[TINY_GLYF]);
    let [drawn] = drawn.as_slice() else { panic!("one glyph: {drawn:?}") };
    assert!(drawn.has_outline && !drawn.has_font_data, "a further face draws it: {drawn:?}");
    assert_eq!(drawn.id & 0xFFFF, u32::from(glyph('「')), "in its ordinary form");
}

/// The query a non-embedded font asks the font resolver for.
#[derive(Debug)]
enum Asked {
    Standard,
    /// A stand-in, with the standard face the query suggests if no stand-in is found.
    Fallback(Option<StandardFont>),
}

/// Which query a non-embedded font named `name` of collection `ordering` asks the font resolver.
fn query(name: &str, ordering: &str) -> Asked {
    let asked = Arc::new(Mutex::new(None));
    let record = asked.clone();
    let data: FontData = Arc::new(TINY_GLYF.to_vec());
    let settings = InterpreterSettings {
        font_resolver: Arc::new(move |query| {
            *record.lock().unwrap() = Some(match query {
                FontQuery::Standard(_) => Asked::Standard,
                FontQuery::Fallback(query) => Asked::Fallback(query.standard_hint),
            });
            Some((data.clone(), 0))
        }),
        ..Default::default()
    };
    draw_with(&pdf(name, ordering, "Identity-H", "0022"), settings);
    asked.lock().unwrap().take().expect("the resolver was asked")
}

/// A CJK font whose name only suggests a standard family (by "Sans") asks for a stand-in, with the
/// standard face as its hint; one named after Arial or the Dingbats still takes the standard face,
/// and so does a "Sans" font of a collection that is not CJK.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_cjk_font_takes_a_standard_face_only_by_name() {
    let asked = query("KozGoPr6N-Sans", "Japan1");
    assert!(
        matches!(asked, Asked::Fallback(Some(StandardFont::Helvetica))),
        "a CJK Sans font asks for a stand-in, hinting the face its name suggests: {asked:?}"
    );
    for (name, ordering) in [("ArialUnicodeMS", "Japan1"), ("ZapfDingbats-Bold", "GB1"), ("Noto-Sans", "Identity")] {
        let asked = query(name, ordering);
        assert!(matches!(asked, Asked::Standard), "{name} of {ordering} takes the standard face: {asked:?}");
    }
}

/// A CID of Adobe-KR, which has no Unicode mapping here, draws .notdef in a substitute rather than
/// the substitute's glyph with that number; a CID of a collection that is not Adobe's still does.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_adobe_kr_cid_without_unicode_draws_notdef() {
    let ids = |ordering| draw(&pdf("Batang", ordering, "Identity-H", "0022"), TINY_GLYF, &[]).into_iter().map(|g| g.id).collect::<Vec<_>>();
    assert_eq!(ids("KR"), [0], "Adobe-KR: .notdef");
    assert_eq!(ids("Identity"), [0x22], "another collection: the CID as the glyph number");
}

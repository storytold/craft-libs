//! The text of a Type 0 font whose program is embedded and whose `/ToUnicode` is missing or leaves
//! a code out (vendored hayro-interpret, PdfCraft #1699): the glyph the code draws, looked up in
//! the font's own `cmap`. Such text drew, and read as nothing.

use super::vertical_forms::{TINY_GLYF, cmap, glyph, with_table};
use craft_pdf::interpret::font::Glyph;
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
};
use hayro_cmap::BfString;
use kurbo::{Affine, BezPath, Rect};

/// The text of each glyph drawn, in order.
#[derive(Default)]
struct Texts(Vec<Option<BfString>>);

impl Device<'_> for Texts {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        self.0.push(glyph.as_unicode());
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// The text read for `codes`, shown in an `Identity-H` font of no Adobe collection that embeds
/// `face`. `cid_to_gid` is its `/CIDToGIDMap` stream (`/Identity` without one), and `to_unicode`
/// its `/ToUnicode` CMap, if it has one.
fn texts(face: &[u8], codes: &[u16], cid_to_gid: Option<&[u8]>, to_unicode: Option<&str>) -> Vec<Option<BfString>> {
    let codes: String = codes.iter().map(|code| format!("{code:04X}")).collect();
    let content = format!("BT /F1 20 Tf 10 60 Td <{codes}> Tj ET");
    let font_file = hex(face);
    let map_entry = if cid_to_gid.is_some() { "9 0 R" } else { "/Identity" };
    let map = hex(cid_to_gid.unwrap_or_default());
    let to_unicode_entry = if to_unicode.is_some() { "/ToUnicode 10 0 R" } else { "" };
    let to_unicode = to_unicode.unwrap_or_default();
    let pdf = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Tiny /Encoding /Identity-H /DescendantFonts [6 0 R] {to_unicode_entry} >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Tiny /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>
  /FontDescriptor 7 0 R /CIDToGIDMap {map_entry} /DW 1000 >> endobj
7 0 obj << /Type /FontDescriptor /FontName /Tiny /Flags 4 /FontFile2 8 0 R >> endobj
8 0 obj << /Filter /ASCIIHexDecode /Length {} >> stream
{font_file}
endstream endobj
9 0 obj << /Filter /ASCIIHexDecode /Length {} >> stream
{map}
endstream endobj
10 0 obj << /Length {} >> stream
{to_unicode}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len(),
        font_file.len(),
        map.len(),
        to_unicode.len()
    );
    let pdf = craft_pdf::open_slice(pdf.as_bytes(), None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), area, &cache, page.xref(), InterpreterSettings::default());
    let mut device = Texts::default();
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device.0
}

/// A `cmap` table whose one subtable (Windows Unicode full repertoire, format 12) maps `character`
/// to `glyph`.
fn full_cmap(character: char, glyph: u16) -> Vec<u8> {
    let code = u32::from(character);
    // Version 0, one record: platform 3, encoding 10, its subtable at offset 12.
    let header = [0u16, 1, 3, 10, 0, 12];
    // Format 12, its length, no language and one group: first code, last code, first glyph.
    let subtable = [12 << 16, 28, 0, 1, code, code, u32::from(glyph)];
    header.iter().flat_map(|v| v.to_be_bytes()).chain(subtable.iter().flat_map(|v| v.to_be_bytes())).collect()
}

fn read(c: char) -> Option<BfString> {
    Some(BfString::Char(c))
}

/// With `/CIDToGIDMap /Identity` a code is a glyph index. `.notdef`, and a glyph the `cmap` does
/// not name (the fixture's last, `uni300C.vert`), have no text.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_identity_map_reads_the_glyphs_characters() {
    let codes = [glyph('A'), glyph('あ'), 0, 10];
    assert_eq!(texts(TINY_GLYF, &codes, None, None), [read('A'), read('あ'), None, None]);
}

/// With a `/CIDToGIDMap` stream a code is a CID, which the map takes to another glyph index.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_map_stream_reads_the_mapped_glyphs_characters() {
    // CIDs 0 to 2: CID 1 draws あ and CID 2 draws 一.
    let map: Vec<u8> = [0, glyph('あ'), glyph('一')].iter().flat_map(|gid| gid.to_be_bytes()).collect();
    assert_eq!(texts(TINY_GLYF, &[1, 2], Some(&map), None), [read('あ'), read('一')]);
}

/// A code `/ToUnicode` maps keeps that text; one it leaves out reads through the `cmap`.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_to_unicode_entry_comes_first() {
    let to_unicode = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Partial def /CMapType 2 def
1 begincodespacerange <0000> <FFFF> endcodespacerange 1 beginbfchar <{:04X}> <0058> endbfchar
endcmap CMapName currentdict /CMap defineresource pop end end",
        glyph('A')
    );
    assert_eq!(texts(TINY_GLYF, &[glyph('A'), glyph('あ')], None, Some(&to_unicode)), [read('X'), read('あ')]);
}

/// Private Use Area code points, as a symbol font's `cmap` has, and controls are not text.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn private_use_and_control_code_points_are_no_text() {
    let a = glyph('A');
    for (character, expected) in [('B', read('B')), ('\u{F041}', None), ('\t', None)] {
        let face = with_table(TINY_GLYF, b"cmap", Some(&cmap(character, a)));
        assert_eq!(texts(&face, &[a], None, None), [expected], "{character:?}");
    }
    // Planes 15 and 16 are Private Use Areas too; another supplementary character reads.
    for (character, expected) in [('\u{20000}', read('\u{20000}')), ('\u{F0000}', None), ('\u{100000}', None)] {
        let face = with_table(TINY_GLYF, b"cmap", Some(&full_cmap(character, a)));
        assert_eq!(texts(&face, &[a], None, None), [expected], "{character:?}");
    }
}

/// The codes of a symbol `cmap` (platform 3, encoding 0) are not Unicode: one at the code of a
/// letter gives no text either.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_symbol_cmap_gives_no_text() {
    let a = glyph('A');
    let mut table = cmap('B', a);
    // The encoding of the one record, after the version, the count and the platform.
    table[6..8].copy_from_slice(&0u16.to_be_bytes());
    let face = with_table(TINY_GLYF, b"cmap", Some(&table));
    assert_eq!(texts(&face, &[a], None, None), [None]);
}

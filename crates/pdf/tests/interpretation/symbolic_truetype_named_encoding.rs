//! Exhaustive matrix for a symbolic TrueType font with a named Latin encoding (vendored
//! hayro-interpret, PdfCraft #10341).
//!
//! Every font here is built in memory by the test: glyphs 0..12 have simple square outlines,
//! the `cmap` table carries the chosen Windows Symbol (3, 0), Windows Unicode (3, 1) and
//! Macintosh Roman (1, 0) subtables, and no external font or customer file is used. The glyph
//! ids tell the expected paths apart: WinAnsi 0x80 is `Euro`, MacRoman 0x80 is `Adieresis`,
//! and raw Unicode byte 0xDB is `Ucircumflex` while MacRoman 0xDB names `currency`.

use craft_pdf::interpret::font::Glyph;
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
};
use kurbo::{Affine, BezPath, Rect};

const NOTDEF: u16 = 0;
const EURO: u16 = 1;
const QUOTERIGHT: u16 = 2;
const EACUTE: u16 = 3;
const ADIERESIS: u16 = 4;
const IACUTE: u16 = 5;
const EGRAVE: u16 = 6;
const CURRENCY: u16 = 7;
const UCIRCUMFLEX: u16 = 8;
const OTILDE: u16 = 9;
const A_GLYPH: u16 = 10;
const SYMBOL_GLYPH: u16 = 11;
const GLYPH_COUNT: u16 = 12;

/// Unicode (3, 1) mappings of the synthetic font.
const UNICODE: &[(u16, u16)] = &[
    (0x20AC, EURO),        // €
    (0x2019, QUOTERIGHT),  // ’
    (0x00E9, EACUTE),      // é
    (0x00C4, ADIERESIS),   // Ä
    (0x00ED, IACUTE),      // í
    (0x00C8, EGRAVE),      // È
    (0x00A4, CURRENCY),    // ¤, MacRomanEncoding 0xDB
    (0x00DB, UCIRCUMFLEX), // Û, raw byte 0xDB trap
    (0x00D5, OTILDE),      // Õ, raw byte 0xD5 trap
    (0x0041, A_GLYPH),     // A
];

/// Unicode (3, 1) mappings with the Euro glyph missing.
const UNICODE_WITHOUT_EURO: &[(u16, u16)] = &[
    (0x2019, QUOTERIGHT),
    (0x00E9, EACUTE),
    (0x00C4, ADIERESIS),
    (0x00ED, IACUTE),
    (0x00C8, EGRAVE),
    (0x00A4, CURRENCY),
    (0x00DB, UCIRCUMFLEX),
    (0x00D5, OTILDE),
    (0x0041, A_GLYPH),
];

/// Macintosh Roman (1, 0) mappings: the old raw symbolic path reads these directly.
const MAC_ROMAN: &[(u8, u8)] = &[(0x80, ADIERESIS as u8), (0x8E, EACUTE as u8), (0x92, IACUTE as u8), (0xE9, EGRAVE as u8)];

/// Macintosh Roman (1, 0) mappings that also map 0xDB (Mac OS Roman Euro) to the Euro glyph.
const MAC_ROMAN_WITH_EURO: &[(u8, u8)] =
    &[(0x80, ADIERESIS as u8), (0x8E, EACUTE as u8), (0x92, IACUTE as u8), (0xE9, EGRAVE as u8), (0xDB, EURO as u8)];

/// The glyph ids drawn, in order.
#[derive(Default)]
struct Glyphs(Vec<u32>);

impl Device<'_> for Glyphs {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn draw_glyph(&mut self, glyph: &Glyph<'_>, _: Affine, _: Affine, _: &Paint<'_>, _: &GlyphDrawMode) {
        if let Glyph::Outline(glyph) = glyph {
            self.0.push(glyph.glyph_id().to_u32());
        }
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn be16(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_be_bytes());
}

fn be32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_be_bytes());
}

fn out16(out: &mut Vec<u8>, n: i16) {
    out.extend_from_slice(&n.to_be_bytes());
}

/// Cmap format 4 mapping each `(codepoint, glyph)` pair with an idDelta segment.
fn format4(mappings: &[(u16, u16)]) -> Vec<u8> {
    let mut sorted = mappings.to_vec();
    sorted.sort_unstable_by_key(|(codepoint, _)| *codepoint);
    let seg_count = sorted.len() + 1;
    let seg_count_x2 = u16::try_from(seg_count * 2).unwrap();
    let power = 1usize << seg_count.ilog2();
    let search_range = u16::try_from(power * 2).unwrap();
    let entry_selector = u16::try_from(power.ilog2()).unwrap();
    let range_shift = seg_count_x2 - search_range;
    let length = u16::try_from(16 + seg_count * 8).unwrap();

    let mut out = Vec::new();
    be16(&mut out, 4);
    be16(&mut out, length);
    be16(&mut out, 0);
    be16(&mut out, seg_count_x2);
    be16(&mut out, search_range);
    be16(&mut out, entry_selector);
    be16(&mut out, range_shift);
    for (codepoint, _) in &sorted {
        be16(&mut out, *codepoint);
    }
    be16(&mut out, 0xFFFF);
    be16(&mut out, 0); // reservedPad
    for (codepoint, _) in &sorted {
        be16(&mut out, *codepoint);
    }
    be16(&mut out, 0xFFFF);
    for (codepoint, glyph) in &sorted {
        be16(&mut out, glyph.wrapping_sub(*codepoint));
    }
    be16(&mut out, 1); // 0xFFFF + 1 wraps to .notdef
    for _ in 0..seg_count {
        be16(&mut out, 0); // idRangeOffset
    }
    out
}

/// Cmap format 0 mapping single bytes to glyph ids.
fn format0(mappings: &[(u8, u8)]) -> Vec<u8> {
    let mut glyphs = [0u8; 256];
    for &(code, glyph) in mappings {
        glyphs[usize::from(code)] = glyph;
    }
    let mut out = Vec::with_capacity(262);
    be16(&mut out, 0);
    be16(&mut out, 262);
    be16(&mut out, 0);
    out.extend_from_slice(&glyphs);
    out
}

/// A minimal TrueType font with the given `cmap` subtables and `glyphs` square outlines.
fn synthetic_font(symbol: Option<&[(u16, u16)]>, unicode: Option<&[(u16, u16)]>, mac_roman: Option<&[(u8, u8)]>) -> Vec<u8> {
    let mut records: Vec<(u16, u16, Vec<u8>)> = Vec::new();
    if let Some(mappings) = mac_roman {
        records.push((1, 0, format0(mappings)));
    }
    if let Some(mappings) = symbol {
        records.push((3, 0, format4(mappings)));
    }
    if let Some(mappings) = unicode {
        records.push((3, 1, format4(mappings)));
    }
    font_with_cmap(records)
}

/// [`synthetic_font`] with `cmap` subtables given as platform id, encoding id and data.
fn font_with_cmap(mut records: Vec<(u16, u16, Vec<u8>)>) -> Vec<u8> {
    // One square glyph, 32 bytes, repeated for every glyph id so each id draws its outline.
    let mut square = Vec::new();
    for n in [1i16, 0, 0, 1000, 1000] {
        out16(&mut square, n);
    }
    be16(&mut square, 3);
    be16(&mut square, 0);
    square.extend([1u8; 4]);
    for dx in [0i16, 1000, 0, -1000] {
        out16(&mut square, dx);
    }
    for dy in [0i16, 0, 1000, 0] {
        out16(&mut square, dy);
    }
    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    be16(&mut loca, 0);
    for _ in 0..GLYPH_COUNT {
        glyf.extend_from_slice(&square);
        be16(&mut loca, u16::try_from(glyf.len() / 2).unwrap());
    }

    let mut head = vec![0; 54];
    head[0..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5f0f_3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&1000i16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[0..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[4..6].copy_from_slice(&1000i16.to_be_bytes());
    hhea[34..36].copy_from_slice(&GLYPH_COUNT.to_be_bytes());
    let mut hmtx = Vec::new();
    for _ in 0..GLYPH_COUNT {
        be16(&mut hmtx, 1000);
        be16(&mut hmtx, 0);
    }
    let mut maxp = vec![0, 1, 0, 0];
    be16(&mut maxp, GLYPH_COUNT);
    maxp.resize(32, 0);

    records.sort_unstable_by_key(|(platform, encoding, _)| (*platform, *encoding));
    let mut cmap = Vec::new();
    be16(&mut cmap, 0);
    be16(&mut cmap, u16::try_from(records.len()).unwrap());
    let mut offset = 4 + records.len() * 8;
    for (platform, encoding, data) in &records {
        be16(&mut cmap, *platform);
        be16(&mut cmap, *encoding);
        be32(&mut cmap, u32::try_from(offset).unwrap());
        offset += data.len();
    }
    for (_, _, data) in &records {
        cmap.extend_from_slice(data);
    }

    let tables = [(*b"cmap", cmap), (*b"glyf", glyf), (*b"head", head), (*b"hhea", hhea), (*b"hmtx", hmtx), (*b"loca", loca), (*b"maxp", maxp)];
    let mut out = vec![0, 1, 0, 0];
    be16(&mut out, u16::try_from(tables.len()).unwrap());
    let count = tables.len();
    let power = 1usize << count.ilog2();
    for n in [u16::try_from(power * 16).unwrap(), u16::try_from(power.ilog2()).unwrap(), u16::try_from((count - power) * 16).unwrap()] {
        be16(&mut out, n);
    }
    let mut payload = Vec::new();
    let mut offset = 12 + 16 * tables.len();
    for (tag, bytes) in tables {
        out.extend(tag);
        let mut padded = bytes;
        padded.resize(padded.len().div_ceil(4) * 4, 0);
        let sum = padded.as_chunks::<4>().0.iter().fold(0u32, |s, b| s.wrapping_add(u32::from_be_bytes(*b)));
        be32(&mut out, sum);
        be32(&mut out, u32::try_from(offset).unwrap());
        be32(&mut out, u32::try_from(padded.len()).unwrap());
        offset += padded.len();
        payload.extend_from_slice(&padded);
    }
    out.extend(payload);
    out
}

fn base_font() -> Vec<u8> {
    synthetic_font(None, Some(UNICODE), Some(MAC_ROMAN))
}

/// A page drawing one byte `code` in an embedded `face` named `name`, with `flags` and `encoding`.
fn pdf(name: &str, face: &[u8], flags: u32, encoding: &str, code: u8) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{code:02X}> Tj ET");
    let mut out = format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /TrueType /BaseFont /{name} /FirstChar 0 /LastChar 255 /Encoding {encoding} /Widths [",
        content.len()
    )
    .into_bytes();
    for _ in 0..=255 {
        out.extend_from_slice(b"500 ");
    }
    out.extend_from_slice(
        format!(
            "] /FontDescriptor 6 0 R >> endobj
6 0 obj << /Type /FontDescriptor /FontName /{name} /Flags {flags} /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 7 0 R >> endobj
7 0 obj << /Length {} /Length1 {} >> stream
",
            face.len(),
            face.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(face);
    out.extend_from_slice(b"\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF");
    out
}

/// The glyphs drawn for `code` on [`pdf`]'s page, by a font whose name says nothing about it.
fn glyphs(face: &[u8], flags: u32, encoding: &str, code: u8) -> Vec<u32> {
    glyphs_named("Synthetic", face, flags, encoding, code)
}

/// The glyphs drawn for `code` on [`pdf`]'s page.
fn glyphs_named(name: &str, face: &[u8], flags: u32, encoding: &str, code: u8) -> Vec<u32> {
    let bytes = pdf(name, face, flags, encoding, code);
    let pdf = craft_pdf::open_slice(&bytes, None).unwrap();
    let page = &pdf.pages()[0];
    let cache = InterpreterCache::new();
    let mut context =
        Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, 100.0, 100.0), &cache, page.xref(), InterpreterSettings::default());
    let mut device = Glyphs::default();
    craft_pdf::interpret_page(page, &mut context, &mut device).unwrap();
    device.0
}

fn glyph_ids(ids: &[u16]) -> Vec<u32> {
    ids.iter().map(|id| u32::from(*id)).collect()
}

/// Ca 1: Flags 14 + `/WinAnsiEncoding` + Unicode (3, 1) + MacRoman (1, 0), as the Cerfa
/// ArialMT: 0x80, 0x92 and 0xE9 draw Euro, quoteright and eacute, not MacRoman's Adieresis,
/// iacute and Egrave.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case1_symbolic_with_named_winansi_uses_unicode_cmap() {
    let face = base_font();
    for (code, expected) in [(0x80u8, EURO), (0x92, QUOTERIGHT), (0xE9, EACUTE)] {
        assert_eq!(
            glyphs(&face, 14, "/WinAnsiEncoding", code),
            glyph_ids(&[expected]),
            "Flags 14 and /WinAnsiEncoding draw the WinAnsi glyph for 0x{code:02X}"
        );
    }
    assert_eq!(glyphs(&face, 14, "/WinAnsiEncoding", 0x80), glyph_ids(&[EURO]));
    assert_ne!(EURO, ADIERESIS, "the MacRoman 0x80 trap must differ from the WinAnsi 0x80 glyph");
}

/// Ca 2: Flags 4 + `/MacRomanEncoding` + Unicode (3, 1) + MacRoman (1, 0): 0xDB, 0xD5 and
/// 0x8E draw the named encoding's glyphs through the Unicode cmap, not the raw byte glyphs
/// (raw 0xDB is U+00DB Ucircumflex, raw 0xD5 is U+00D5 Otilde).
///
/// PDF's MacRomanEncoding 0xDB names `currency` (U+00A4); the Euro at 0xDB belongs to the
/// newer Mac OS Roman table, not this PDF base encoding, so `CURRENCY` is expected here.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case2_symbolic_with_named_mac_roman_uses_unicode_cmap() {
    let face = base_font();
    for (code, expected, raw_trap) in [(0xDBu8, CURRENCY, UCIRCUMFLEX), (0xD5, QUOTERIGHT, OTILDE), (0x8E, EACUTE, EACUTE)] {
        let actual = glyphs(&face, 4, "/MacRomanEncoding", code);
        assert_eq!(actual, glyph_ids(&[expected]), "/MacRomanEncoding draws its named glyph for 0x{code:02X}");
        if expected != raw_trap {
            assert_ne!(actual, glyph_ids(&[raw_trap]), "0x{code:02X} was read as a raw Unicode byte");
        }
    }
}

/// Ca 3: Flags 4 + (3, 0) Microsoft Symbol cmap + `/WinAnsiEncoding`: a real Symbol/Wingdings
/// font keeps the (3, 0) path. Code 0x41 maps through the (3, 0) subtable's U+F041 entry to the
/// symbol glyph, not to the Unicode `A` glyph nor `.notdef`.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case3_symbolic_with_ms_symbol_cmap_ignores_named_encoding() {
    let face = synthetic_font(Some(&[(0xF041, SYMBOL_GLYPH)]), Some(UNICODE), Some(MAC_ROMAN));
    assert_eq!(glyphs(&face, 4, "/WinAnsiEncoding", 0x41), glyph_ids(&[SYMBOL_GLYPH]), "the (3, 0) Symbol subtable stays in charge");
    assert_ne!(SYMBOL_GLYPH, NOTDEF);
}

/// Ca 4: Flags 4 + `/Encoding` dictionary with `/Differences` (PdfCraft #2980): a symbolic font
/// still ignores the Encoding dictionary and its Differences, keeping MacRoman 0x80 = Adieresis
/// for both a remapped and a `.notdef` Differences entry.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case4_symbolic_with_differences_ignores_encoding_and_differences() {
    let face = base_font();
    for difference in ["/quoteright", "/.notdef"] {
        let encoding = format!("<< /BaseEncoding /WinAnsiEncoding /Differences [128 {difference}] >>");
        for flags in [4, 4 | (1 << 20)] {
            assert_eq!(
                glyphs(&face, flags, &encoding, 0x80),
                glyph_ids(&[ADIERESIS]),
                "Flags {flags} with /Differences [{difference}] keeps the raw symbolic path"
            );
        }
    }
}

/// Ca 5: Flags 4 + `/WinAnsiEncoding` with only a (1, 0) MacRoman subtable (no Unicode cmap):
/// the named-encoding recovery must not trigger, so 0x80 stays the raw MacRoman Adieresis.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case5_symbolic_without_unicode_cmap_keeps_raw_cmap_path() {
    let face = synthetic_font(None, None, Some(MAC_ROMAN));
    assert_eq!(glyphs(&face, 4, "/WinAnsiEncoding", 0x80), glyph_ids(&[ADIERESIS]), "without a Unicode cmap the raw (1, 0) path stays in charge");
}

/// Ca 6: Flags 4 + `/WinAnsiEncoding` + Unicode (3, 1) with one glyph (Euro) missing from the
/// Unicode subtable, while Macintosh (1, 0) maps both 0x80 (raw -> Adieresis) and 0xDB
/// (MacRoman Euro -> Euro). The named lookup is limited to the Unicode cmap, so it fails and
/// the code falls back to the old raw cmap path (0x80 -> Adieresis), not `.map_name`'s
/// Macintosh fallback (0xDB -> Euro) and not `.notdef`.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case6_symbolic_missing_unicode_glyph_falls_back_to_raw_cmap() {
    let face = synthetic_font(None, Some(UNICODE_WITHOUT_EURO), Some(MAC_ROMAN_WITH_EURO));
    let actual = glyphs(&face, 4, "/WinAnsiEncoding", 0x80);
    assert_eq!(actual, glyph_ids(&[ADIERESIS]), "a missing Unicode glyph falls back to the raw (1, 0) path");
    assert_ne!(actual, glyph_ids(&[EURO]), "0x80 must not resolve through the Macintosh 0xDB Euro entry");
    assert_ne!(actual, glyph_ids(&[NOTDEF]), "the fallback must not draw .notdef instead");
}

/// Case 7: a Symbol or Dingbats font with a Unicode cmap and a (1, 0) subtable but no (3, 0) one
/// draws code 0x41 through (1, 0) (Symbol's own Alpha, ISO 32000-2 Annex D.5), not as the Latin
/// letter its Unicode cmap has at U+0041, whatever the kind of Unicode subtable and the encoding.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case7_symbol_font_reads_its_own_codes_before_a_latin_encoding() {
    let face = |platform, encoding| font_with_cmap(vec![(1, 0, format0(&[(0x41, SYMBOL_GLYPH as u8)])), (platform, encoding, format4(UNICODE))]);
    let windows = face(3, 1);
    assert_eq!(glyphs(&windows, 4, "/WinAnsiEncoding", 0x41), glyph_ids(&[A_GLYPH]), "another font draws the Latin letter");

    for (platform, encoding_id) in [(3, 1), (3, 10), (0, 0), (0, 3)] {
        let face = face(platform, encoding_id);
        for encoding in ["/WinAnsiEncoding", "/MacRomanEncoding", "<< >>"] {
            assert_eq!(
                glyphs_named("Symbol", &face, 4, encoding, 0x41),
                glyph_ids(&[SYMBOL_GLYPH]),
                "Symbol with {encoding} and a ({platform}, {encoding_id}) subtable"
            );
        }
    }
    for name in ["ABCDEF+SymbolMT", "Symbol,Bold", "Symbol#20MT", "SYMBOL", "ZapfDingbats", "ABCDEF+ITCZapfDingbats-Medium"] {
        assert_eq!(glyphs_named(name, &windows, 4, "/WinAnsiEncoding", 0x41), glyph_ids(&[SYMBOL_GLYPH]), "{name}");
    }

    let with_symbol_cmap = synthetic_font(Some(&[(0xF041, SYMBOL_GLYPH)]), Some(UNICODE), Some(&[(0x41, IACUTE as u8)]));
    assert_eq!(
        glyphs_named("Symbol", &with_symbol_cmap, 4, "/WinAnsiEncoding", 0x41),
        glyph_ids(&[SYMBOL_GLYPH]),
        "the (3, 0) subtable comes before (1, 0)"
    );
    let without_the_code = synthetic_font(Some(&[(0xF042, SYMBOL_GLYPH)]), Some(UNICODE), Some(&[(0x41, IACUTE as u8)]));
    assert_eq!(
        glyphs_named("Symbol", &without_the_code, 4, "/WinAnsiEncoding", 0x41),
        glyph_ids(&[A_GLYPH]),
        "with a (3, 0) subtable that leaves the code out, (3, 1) still comes before (1, 0)"
    );
}

/// Case 8: a code that a Symbol font's (1, 0) subtable leaves out, or a font without one, is still
/// read through the named encoding and the Unicode cmap, and then as a raw Unicode byte.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case8_symbol_font_falls_back_to_the_unicode_cmap() {
    let partial = synthetic_font(None, Some(UNICODE), Some(&[(0x41, SYMBOL_GLYPH as u8)]));
    let unicode_only = synthetic_font(None, Some(UNICODE), None);
    for face in [&partial, &unicode_only] {
        for (encoding, code, expected) in [("/WinAnsiEncoding", 0x80, EURO), ("/MacRomanEncoding", 0xDB, CURRENCY), ("<< >>", 0xDB, UCIRCUMFLEX)] {
            assert_eq!(glyphs_named("Symbol", face, 4, encoding, code), glyph_ids(&[expected]), "0x{code:02X} with {encoding}");
        }
    }

    let two_unicode =
        font_with_cmap(vec![(0, 0, format4(&[(0x41, IACUTE)])), (1, 0, format0(&[(0x42, SYMBOL_GLYPH as u8)])), (3, 1, format4(UNICODE))]);
    assert_eq!(glyphs_named("Symbol", &two_unicode, 4, "<< >>", 0x41), glyph_ids(&[A_GLYPH]), "the raw (3, 1) subtable comes before (0, 0)");
}

/// Case 9: a font whose name only contains a word such as Symbol, Zapf or Dingbat keeps the named encoding.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn case9_font_with_a_similar_name_keeps_the_named_encoding() {
    let face = base_font();
    for name in ["SegoeUISymbol", "ABCDEF+Symbola", "ZapfChancery-MediumItalic", "DingbatSans", "ZapfDingbatsSans"] {
        assert_eq!(glyphs_named(name, &face, 4, "/WinAnsiEncoding", 0x80), glyph_ids(&[EURO]), "{name}");
    }
}

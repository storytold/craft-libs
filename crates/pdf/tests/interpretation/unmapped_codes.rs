//! A character code that lies in a CMap's codespace but has no CID takes all its bytes and draws
//! .notdef (ISO 32000-2 §9.7.6.3), so the codes after it are read where they start.

use super::vertical_forms::{TINY_GLYF, glyph, glyphs, pdf};

/// A page showing `code` in a font the PDF doesn't embed, whose own CMap has one-byte codes 40 to 7F
/// and two-byte codes 0000 to 00FF and maps only `<0041>`, to CID 1. The font is of no Adobe CJK
/// collection, so a CID is a glyph index of the substitute.
fn mixed_length_pdf(code: &str) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{code}> Tj ET");
    let cmap = "/CMapName /Mixed def /CMapType 1 def begincmap
2 begincodespacerange <40> <7F> <0000> <00FF> endcodespacerange
1 begincidchar <0041> 1 endcidchar
endcmap";
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Mixed /Encoding 7 0 R /DescendantFonts [6 0 R] >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Mixed /CIDSystemInfo << /Registry (Test) /Ordering (Mixed) /Supplement 0 >> /DW 1000 >> endobj
7 0 obj << /Type /CMap /CMapName /Mixed /Length {} >> stream
{cmap}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len(),
        cmap.len()
    )
    .into_bytes()
}

/// `<41>` and `<0041>` are different codes with the same value: the unmapped one doesn't take the
/// other's CID.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn an_unmapped_code_does_not_take_the_cid_of_a_longer_one() {
    assert_eq!(glyphs(&mixed_length_pdf("0041"), TINY_GLYF), [1], "the mapped code");
    assert_eq!(glyphs(&mixed_length_pdf("410041"), TINY_GLYF), [0, 1], "the unmapped code before it");
}

/// `UniJIS-UTF16-H` has no CID for U+E000 (two bytes) or U+1F600 (a surrogate pair, four bytes).
/// Read one byte on, the text after them became other characters.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_character_after_an_unmapped_code_is_drawn() {
    let bracket = u32::from(glyph('「'));
    for unmapped in ["E000", "D83DDE00"] {
        assert_eq!(glyphs(&pdf("UniJIS-UTF16-H", &format!("{unmapped}300C")), TINY_GLYF), [0, bracket], "<{unmapped}> then 「");
    }
}

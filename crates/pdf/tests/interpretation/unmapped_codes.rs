//! A character code that lies in a CMap's codespace but has no CID takes all its bytes and draws
//! .notdef (ISO 32000-2 §9.7.6.3), so the codes after it are read where they start.

use super::vertical_forms::{TINY_GLYF, glyph, glyphs, glyphs_and_text, pdf};
use craft_pdf::interpret::InterpreterSettings;
use hayro_cmap::BfString;

/// A page showing `code` in a font the PDF doesn't embed, whose own CMap has one-byte codes 40 to 7F
/// and two-byte codes 0000 to 00FF and the CIDs of `cid_chars`. The font is of no Adobe CJK
/// collection, so a CID is a glyph index of the substitute. `text_entries` gives the /ToUnicode
/// operator and its entries, if present.
fn mixed_length_pdf(cid_chars: &[&str], text_entries: Option<(&str, &[&str])>, code: &str) -> Vec<u8> {
    let content = format!("BT /F1 40 Tf 20 60 Td <{code}> Tj ET");
    let cmap = |name: &str, kind: u8, operator: &str, entries: &[&str]| {
        format!(
            "/CMapName /{name} def /CMapType {kind} def begincmap
2 begincodespacerange <40> <7F> <0000> <00FF> endcodespacerange
{} begin{operator} {} end{operator}
endcmap",
            entries.len(),
            entries.join(" ")
        )
    };
    let encoding = cmap("Mixed", 1, "cidchar", cid_chars);
    let (to_unicode, text) = match text_entries {
        Some((operator, entries)) => ("/ToUnicode 8 0 R", cmap("Text", 2, operator, entries)),
        None => ("", String::new()),
    };
    format!(
        "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type0 /BaseFont /Mixed /Encoding 7 0 R {to_unicode} /DescendantFonts [6 0 R] >> endobj
6 0 obj << /Type /Font /Subtype /CIDFontType2 /BaseFont /Mixed /CIDSystemInfo << /Registry (Test) /Ordering (Mixed) /Supplement 0 >> /DW 1000 >> endobj
7 0 obj << /Type /CMap /CMapName /Mixed /Length {} >> stream
{encoding}
endstream endobj
8 0 obj << /Length {} >> stream
{text}
endstream endobj
trailer << /Root 1 0 R >>
%%EOF",
        content.len(),
        encoding.len(),
        text.len()
    )
    .into_bytes()
}

/// `<41>` and `<0041>` are different codes with the same value: neither takes the other's CID.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn codes_of_one_value_and_two_lengths_have_their_own_cids() {
    let drawn = |cid_chars: &[&str], code| glyphs(&mixed_length_pdf(cid_chars, None, code), TINY_GLYF);
    assert_eq!(drawn(&["<0041> 1"], "0041"), [1], "the mapped code");
    assert_eq!(drawn(&["<0041> 1"], "410041"), [0, 1], "the unmapped code before it");
    assert_eq!(drawn(&["<41> 2", "<0041> 1"], "410041"), [2, 1], "both mapped");
}

/// A code has the text of the /ToUnicode entry of its own length, also when it has no CID. An entry
/// of another length counts only while no other code has its value.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_code_has_the_text_written_for_its_length() {
    let (short, long) = ("<41> <0058>", "<0041> <0059>");
    let text = |cid_chars: &[&str], operator, entries: &[&str], code| -> Vec<Option<char>> {
        let pdf = mixed_length_pdf(cid_chars, Some((operator, entries)), code);
        let character = |text| match text {
            BfString::Char(c) => c,
            BfString::String(s) => panic!("each entry gives one character, not {s:?}"),
        };
        glyphs_and_text(&pdf, TINY_GLYF, InterpreterSettings::default()).into_iter().map(|(_, text)| text.map(character)).collect()
    };
    assert_eq!(text(&["<0041> 1"], "bfchar", &[short], "41"), [Some('X')], "an unmapped code with an entry");
    assert_eq!(text(&["<0041> 1"], "bfchar", &[long], "410041"), [None, Some('Y')], "the entry of the longer code");
    let both = ["<41> 2", "<0041> 1"];
    assert_eq!(text(&both, "bfchar", &[short, long], "410041"), [Some('X'), Some('Y')], "an entry for each");
    assert_eq!(text(&both, "cidchar", &["<41> 88", "<0041> 89"], "410041"), [Some('X'), Some('Y')], "a numeric entry for each");
    assert_eq!(text(&["<0041> 1"], "bfchar", &[short], "0041"), [Some('X')], "an entry written with another length");
}

/// A byte that starts no code, and the first byte of a code that the string cuts off, are stepped
/// over alone.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_byte_that_is_no_code_is_stepped_over_alone() {
    let drawn = |code| glyphs(&mixed_length_pdf(&["<0041> 1"], None, code), TINY_GLYF);
    assert_eq!(drawn("FF0041"), [0, 1], "a byte outside the codespace, then a code");
    assert_eq!(drawn("004100"), [1, 0], "a code, then half of one");
}

/// `UniJIS-UTF16-H` has no CID for U+E000 (two bytes) or U+1F600 (a surrogate pair, four bytes).
/// `UniJIS-UTF16-V` inherits its codespace from `UniJIS-UTF16-H`.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_character_after_an_unmapped_code_is_drawn() {
    for (encoding, codes, next) in
        [("UniJIS-UTF16-H", "E000300C", '「'), ("UniJIS-UTF16-H", "D83DDE00300C", '「'), ("UniJIS-UTF16-V", "E0000041", 'A')]
    {
        assert_eq!(glyphs(&pdf(encoding, codes), TINY_GLYF), [0, u32::from(glyph(next))], "{encoding} <{codes}>");
    }
}

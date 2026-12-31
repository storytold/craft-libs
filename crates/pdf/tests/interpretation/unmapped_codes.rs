//! A character code that lies in a CMap's codespace but has no CID takes all its bytes and draws
//! .notdef (ISO 32000-2 §9.7.6.3), so the codes after it are read where they start.

use super::vertical_forms::{TINY_GLYF, glyph, glyphs, pdf};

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

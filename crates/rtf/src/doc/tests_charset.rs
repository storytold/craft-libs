//! The code page 8-bit text is read in follows the font's `\fcharset` ([RTF 1.9.1] `\fcharset`,
//! `\ansicpg`): ANSI (0) is Windows-1252 even when the document's code page is another.

use super::*;

/// The text of each body paragraph of `rtf`.
fn texts(rtf: &str) -> Vec<String> {
    import(rtf.as_bytes()).unwrap().body.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect()
}

#[test]
fn an_ansi_font_is_windows_1252_in_a_document_with_another_code_page() {
    // Byte 0xB2 is superscript two in Windows-1252 and another letter in code page 1251.
    let t = texts(r"{\rtf1\ansi\ansicpg1251\deff0{\fonttbl{\f0\fcharset204 A;}{\f1\fcharset0 B;}}\f0 \'b2{\f1 \'b2}\par}");
    let chars: Vec<char> = t[0].chars().collect();
    assert_eq!(chars.len(), 2, "{t:?}");
    assert_eq!(chars[1], '\u{b2}', "{t:?}");
    assert_ne!(chars[0], chars[1], "the Cyrillic font reads the same byte in its own code page: {t:?}");
}

#[test]
fn text_that_selects_no_font_stays_in_the_document_code_page() {
    // The default font is ANSI, yet no font is selected before the text: `\ansicpg` reads it.
    let t = texts(r"{\rtf1\ansi\ansicpg1251\deff0{\fonttbl{\f0\fcharset0 A;}}\'b2\par}");
    assert_eq!(t, ["\u{0406}"]);
}

#[test]
fn a_font_keeps_its_code_page_across_a_new_paragraph_until_plain() {
    // Font 1 is ANSI in a document whose code page is 1251: `\pard` leaves the font on, `\plain` ends it.
    let t = texts(r"{\rtf1\ansi\ansicpg1251\deff0{\fonttbl{\f0 A;}{\f1\fcharset0 B;}}\f1 \'b2\par\pard \'b2\par\plain \'b2\par}");
    assert_eq!(t, ["\u{b2}", "\u{b2}", "\u{0406}"]);
}

#[test]
fn an_explicit_code_page_of_the_default_font_applies_to_text_that_selects_no_font() {
    // `\cpg1252` names the code page outright; it is not the ANSI charset standing in for the document's.
    let t = texts(r"{\rtf1\ansi\ansicpg1251\deff0{\fonttbl{\f0\cpg1252 A;}}\'b2\par}");
    assert_eq!(t, ["\u{b2}"]);
}

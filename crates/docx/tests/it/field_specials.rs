//! Original synthetic cases for ECMA-376 Part 1 §§17.3.3.1 (br), 17.3.3.30 (sym)
//! and 17.16.18 (fldChar). No external documents or font files are used.
use std::io::Read;

use craft_wordmodel::{InlineObject, Path, StoryRef};

fn read_result(result: &str) -> craft_wordmodel::Document {
    read_field("QUOTE x", result)
}

fn read_field(code: &str, result: &str) -> craft_wordmodel::Document {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:fldSimple w:instr="{code}"><w:r>{result}</w:r></w:fldSimple></w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

#[test]
fn cached_field_breaks_survive_edited_saves() {
    let mut doc = read_result(
        r#"<w:t>A</w:t><w:br w:type="page"/><w:t>B</w:t><w:br w:type="column"/><w:t>C</w:t><w:tab/><w:br/><w:noBreakHyphen/><w:softHyphen/>"#,
    );
    let expected = doc.body[0].as_para().unwrap().plain_text();
    assert!(expected.contains('\u{c}') && expected.contains('\u{e}'));
    for _ in 0..2 {
        doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
        assert_eq!(doc.body[0].as_para().unwrap().plain_text(), expected);
    }
}

/// U+2011 and U+00AD are the non-breaking and optional hyphens (`w:noBreakHyphen`,
/// `w:softHyphen`) only without a symbol font: with one they are that font's characters.
#[test]
fn cached_field_symbols_keep_their_own_font_through_edited_saves() {
    for code in ["F041", "2011", "00AD"] {
        let mut doc = read_result(&format!(r#"<w:sym w:font="Synthetic Symbols" w:char="{code}"/>"#));
        let p = doc.body[0].as_para().unwrap();
        let text = p.plain_text();
        let font = p.props_of_char(0).sym_font.clone();
        assert!(font.is_some(), "{code}");
        for _ in 0..2 {
            doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
            doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
            let p = doc.body[0].as_para().unwrap();
            assert_eq!(p.plain_text(), text, "{code}");
            assert!(matches!(p.objects.as_slice(), [InlineObject::Field { .. }]), "{code}");
            assert_eq!(p.props_of_char(0).sym_font, font, "{code}");
        }
    }
}

/// `word/document.xml` of a written package.
fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

const SYMBOL: &str = r#"<w:sym w:font="Synthetic Symbols" w:char="F041"/>"#;
const SYMBOL_WRITTEN: &str = r#"<w:sym w:font="Synthetic Symbols" w:char="F041"/>"#;

/// A symbol next to ordinary text. Read as one run in the symbol's formatting, such a result
/// went out all as symbols: the text, its no-break space and its ordinary `w:noBreakHyphen` and
/// `w:softHyphen` took the symbol's font (#3890). Read as one run in the text's, the symbol went
/// out as plain text. Each piece keeps its own font instead, whichever comes first.
#[test]
fn cached_field_mixed_symbol_and_ordinary_text_keep_their_own_fonts_through_edited_saves() {
    for (name, ordinary, written) in [
        ("no-break hyphen", "<w:noBreakHyphen/>", Some("<w:noBreakHyphen/>")),
        ("soft hyphen", "<w:softHyphen/>", Some("<w:softHyphen/>")),
        ("no-break space", "<w:t>a\u{00A0}b</w:t>", None),
    ] {
        for symbol_first in [true, false] {
            let case = format!("{name}, symbol first: {symbol_first}");
            let text = format!("<w:t>a</w:t>{ordinary}<w:t>b</w:t>");
            let mut doc = read_result(&if symbol_first { format!("{SYMBOL}{text}") } else { format!("{text}{SYMBOL}") });
            let expected = doc.body[0].as_para().unwrap().plain_text();
            assert_eq!(expected.matches('\u{F041}').count(), 1, "{case}");
            for _ in 0..2 {
                doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
                let bytes = craft_docx::write(&doc).unwrap();
                let xml = document_xml(&bytes);
                assert_eq!(xml.matches("<w:sym ").count(), 1, "{case}: {xml}");
                assert!(xml.contains(SYMBOL_WRITTEN), "{case}: {xml}");
                if let Some(written) = written {
                    assert!(xml.contains(written), "{case}: {xml}");
                }
                // Nothing else of the result is written as a symbol.
                for code in ["0061", "0062", "2011", "00AD", "00A0"] {
                    assert!(!xml.contains(&format!(r#"w:char="{code}""#)), "{case}: {xml}");
                }
                doc = craft_docx::read(&bytes).unwrap();
                let p = doc.body[0].as_para().unwrap();
                assert_eq!(p.plain_text(), expected, "{case}");
                let sym_at = p.text.find('\u{F041}').unwrap_or_else(|| panic!("{case}: {}", p.text));
                let a_at = p.text.find('a').unwrap_or_else(|| panic!("{case}: {}", p.text));
                assert_eq!(p.props_of_char(sym_at).sym_font.as_deref(), Some("Synthetic Symbols"), "{case}");
                assert_eq!(p.props_of_char(a_at).sym_font, None, "{case}");
            }
        }
    }
}

/// Only literal text is kept as runs. Another field shows something else than its stored result:
/// a page number and a reference are worked out anew, `SET` shows nothing. As runs, the stored
/// result would show, so the field stays whole, and its ordinary text isn't saved as symbols.
#[test]
fn a_field_that_is_not_literal_text_stays_whole_with_a_symbol_in_its_result() {
    for code in ["PAGE", r"REF target \h", "SET name"] {
        for symbol_first in [true, false] {
            let case = format!("{code}, symbol first: {symbol_first}");
            let text = "<w:t>ab</w:t>";
            let mut doc = read_field(code, &if symbol_first { format!("{SYMBOL}{text}") } else { format!("{text}{SYMBOL}") });
            for _ in 0..2 {
                doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
                let bytes = craft_docx::write(&doc).unwrap();
                let xml = document_xml(&bytes);
                assert!(!xml.contains(r#"w:char="0061""#), "{case}: {xml}");
                doc = craft_docx::read(&bytes).unwrap();
                let objects = &doc.body[0].as_para().unwrap().objects;
                assert!(matches!(objects.as_slice(), [InlineObject::Field { .. }]), "{case}: {objects:?}");
            }
        }
    }
}

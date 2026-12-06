//! Positive pre-PR contracts for ordinary glyphs in retained legacy-form caches.
//! Synthetic OOXML only. No assertion requires a symbol to lose its font; first-read mixed-form
//! collapse and all-symbol form limitations remain separate observations.
use std::io::{Cursor, Read};

use craft_wordmodel::para::OBJ;
use craft_wordmodel::{Document, InlineObject, Paragraph, Path, StoryRef};

const BODY: &str = "Review Body";
const FORM: &str = r#"<w:ffData><w:name w:val="RoundtripField"/><w:enabled/><w:calcOnExit w:val="0"/><w:textInput><w:maxLength w:val="17"/></w:textInput></w:ffData>"#;

fn run(content: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rFonts w:ascii="{BODY}" w:hAnsi="{BODY}" w:eastAsia="{BODY}"/></w:rPr>{content}</w:r>"#)
}

fn document(instruction: &str, ordinary: &str, symbol_first: bool) -> Document {
    let symbol = run(r#"<w:sym w:font="Review Symbols" w:char="F041"/>"#);
    let ordinary = run(ordinary);
    let result = if symbol_first { format!("{symbol}{ordinary}") } else { format!("{ordinary}{symbol}") };
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1" w:dirty="true">{FORM}</w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

fn field(paragraph: &Paragraph) -> &InlineObject {
    paragraph.objects.iter().find(|object| matches!(object, InlineObject::Field { .. } | InlineObject::FieldStart { .. })).expect("field retained")
}

fn ordinary_format(paragraph: &Paragraph, ordinary: char) -> (Option<String>, Option<String>) {
    let mut object = 0;
    for (offset, ch) in paragraph.text.char_indices() {
        let text = if ch == OBJ {
            let text = paragraph.objects[object].plain_text().to_string();
            object += 1;
            text
        } else {
            ch.to_string()
        };
        if text.contains(ordinary) {
            let props = paragraph.props_of_char(offset);
            return (props.shown_font().map(str::to_owned), props.sym_font.clone());
        }
    }
    panic!("ordinary glyph missing");
}

#[test]
fn ordinary_form_glyphs_keep_body_font_and_payload_after_edited_saves() {
    for instruction in ["FORMTEXT", "QUOTE x"] {
        for symbol_first in [false, true] {
            for (name, content, ordinary) in
                [("ascii", "<w:t>x</w:t>", 'x'), ("no-break-hyphen", "<w:noBreakHyphen/>", '\u{2011}'), ("soft-hyphen", "<w:softHyphen/>", '\u{AD}')]
            {
                let mut document = document(instruction, content, symbol_first);
                let initial = field(document.body[0].as_para().unwrap());
                let InlineObject::Field { form: initial_payload, .. } = initial else { panic!("the form must retain its definition") };
                let payload = initial_payload.clone();
                let identity = initial.legacy_form();
                assert!(identity.is_some());
                let expected = if symbol_first { format!("\u{F041}{ordinary}") } else { format!("{ordinary}\u{F041}") };
                for save in 1..=2 {
                    document.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
                    let bytes = craft_docx::write(&document).unwrap();
                    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
                    let mut xml = String::new();
                    archive.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
                    assert!(xml.contains("<w:ffData>") && xml.contains("RoundtripField"));
                    document = craft_docx::read(&bytes).unwrap();
                    let paragraph = document.body[0].as_para().unwrap();
                    assert_eq!(paragraph.plain_text(), expected, "cached characters survive");
                    let f = field(paragraph);
                    assert_eq!(f.legacy_form(), identity, "form identity survives");
                    let InlineObject::Field { form, instr, locked, dirty, .. } = f else { panic!("form data was discarded") };
                    assert_eq!(form, &payload, "the retained payload survives unchanged");
                    assert_eq!(instr, instruction);
                    assert!(*locked && *dirty);
                    let (font, symbol_font) = ordinary_format(paragraph, ordinary);
                    eprintln!(
                        "FORM_ROUNDTRIP instruction={instruction:?} symbol_first={symbol_first} case={name} save={save} font={font:?} symbol_font={symbol_font:?}"
                    );
                    assert_eq!(font.as_deref(), Some(BODY), "{instruction}, {name}, save {save}: ordinary glyph keeps its body font");
                    assert!(symbol_font.is_none(), "an ordinary glyph must not become an explicit symbol");
                    assert!(
                        !xml.to_ascii_uppercase().contains(&format!("W:CHAR=\"{:04X}\"", u32::from(ordinary))),
                        "ordinary glyph was serialised as a symbol"
                    );
                }
            }
        }
    }
}

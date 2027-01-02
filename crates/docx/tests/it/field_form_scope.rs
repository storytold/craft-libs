//! Original synthetic controls for information-preserving supplementary field handling.
//! In literal text fields, coverage follows the presence of ffData, not the field code. No external
//! documents/fonts.
use std::io::{Cursor, Read};

use craft_wordmodel::para::OBJ;
use craft_wordmodel::{Document, InlineObject, Paragraph, Path, StoryRef};

const BODY: &str = "Synthetic Body";
const SYMBOLS: &str = "Synthetic Symbols";
const FORM: &str =
    r#"<w:ffData><w:name w:val="ScopeField"/><w:enabled/><w:calcOnExit w:val="0"/><w:textInput><w:maxLength w:val="37"/></w:textInput></w:ffData>"#;

fn document(instruction: &str, form: &str, ordinary: &str) -> Document {
    let run = |content: &str| format!(r#"<w:r><w:rPr><w:rFonts w:ascii="{BODY}" w:hAnsi="{BODY}" w:eastAsia="{BODY}"/></w:rPr>{content}</w:r>"#);
    let result = format!("{}{}", run(r#"<w:sym w:font="Synthetic Symbols" w:char="F041"/>"#), run(&format!("<w:t>{ordinary}</w:t>")));
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1" w:dirty="true">{form}</w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

fn shown(p: &Paragraph) -> Vec<(char, String)> {
    let mut out = Vec::new();
    let mut object = 0;
    for (offset, c) in p.text.char_indices() {
        let font = p.props_of_char(offset).shown_font().unwrap_or_default().to_string();
        if c == OBJ {
            out.extend(p.objects[object].plain_text().chars().map(|c| (c, font.clone())));
            object += 1;
        } else {
            out.push((c, font));
        }
    }
    out
}

/// A form definition must not be traded away for font metadata, including metadata retained on
/// an opaque field code. Conversely, a form-like code without a definition needs no exemption.
#[test]
fn supplementary_font_coverage_follows_definition_presence_not_instruction_name() {
    for (instruction, form) in [("FORMTEXT", FORM), ("FORMTEXT", ""), ("QUOTE x", FORM)] {
        for ordinary in ["\u{1F600}", "\u{20000}"] {
            let mut doc = document(instruction, form, ordinary);
            for stage in 0..=2 {
                let p = doc.body[0].as_para().unwrap();
                assert_eq!(p.plain_text(), format!("\u{F041}{ordinary}"), "fixture text must be present");
                let field = p.objects.iter().find(|o| matches!(o, InlineObject::Field { .. } | InlineObject::FieldStart { .. })).unwrap();
                match field {
                    InlineObject::Field { instr, locked, dirty, .. } | InlineObject::FieldStart { instr, locked, dirty, .. } => {
                        assert_eq!(instr, instruction);
                        assert!(*locked && *dirty);
                    }
                    _ => unreachable!(),
                }
                if form.is_empty() {
                    assert!(field.legacy_form().is_none());
                    assert_eq!(
                        shown(p),
                        vec![('\u{F041}', SYMBOLS.to_string()), (ordinary.chars().next().unwrap(), BODY.to_string())],
                        "a code name alone must not disable the ordinary-field font correction"
                    );
                } else {
                    let InlineObject::Field { form: retained, .. } = field else { panic!("form information lost for {instruction}, stage {stage}") };
                    for required in ["ScopeField", "<w:enabled/>", "<w:calcOnExit w:val=\"0\"/>", "<w:maxLength w:val=\"37\"/>"] {
                        assert!(retained.contains(required), "{instruction}, stage {stage}: missing {required}");
                    }
                    assert!(field.legacy_form().is_some(), "the retained definition keeps its form identity");
                    // Font repair for this compact, single-formatting result is deliberately not claimed.
                }
                eprintln!("FORM_SCOPE instruction={instruction:?} definition={} stage={stage} shown={:?}", !form.is_empty(), shown(p));
                if stage < 2 {
                    doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
                    let bytes = craft_docx::write(&doc).unwrap();
                    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
                    let mut xml = String::new();
                    archive.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
                    assert_eq!(xml.contains("<w:ffData>"), !form.is_empty());
                    if !form.is_empty() {
                        assert!(xml.contains("ScopeField") && xml.contains("<w:maxLength w:val=\"37\"/>"));
                    }
                    doc = craft_docx::read(&bytes).unwrap();
                }
            }
        }
    }
}

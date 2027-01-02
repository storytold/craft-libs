//! Synthetic original-public-head information controls for the whole #3890 stack.
//! No external document, font or image file is used. Predating tracked/framed paths are separate.
use std::io::{Cursor, Read};

use craft_wordmodel::{Document, InlineObject, Path, StoryRef};
use serde_json::json;

const FORM: &str = r#"<w:ffData><w:name w:val="PublicBaselineField"/><w:enabled/><w:calcOnExit w:val="0"/><w:textInput><w:maxLength w:val="41"/></w:textInput></w:ffData>"#;

fn run(content: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rFonts w:ascii="Synthetic Body" w:hAnsi="Synthetic Body" w:eastAsia="Synthetic Body"/></w:rPr>{content}</w:r>"#)
}

fn document(result: &str) -> Document {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body><w:p><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1" w:dirty="true">{FORM}</w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> FORMTEXT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    craft_docx::read(&super::fixtures::zip(&[("word/document.xml", xml.as_bytes())])).unwrap()
}

fn save_again(mut doc: Document) -> (Document, String) {
    doc.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
    let bytes = craft_docx::write(&doc).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    archive.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    (craft_docx::read(&bytes).unwrap(), xml)
}

fn field(p: &craft_wordmodel::Paragraph) -> &InlineObject {
    p.objects.iter().find(|o| matches!(o, InlineObject::Field { .. } | InlineObject::FieldStart { .. })).expect("field identity is retained")
}

fn flags(field: &InlineObject) {
    match field {
        InlineObject::Field { instr, locked, dirty, .. } | InlineObject::FieldStart { instr, locked, dirty, .. } => {
            assert_eq!(instr, "FORMTEXT");
            assert!(*locked && *dirty);
        }
        _ => unreachable!(),
    }
}

/// These definitions survive on the original public PR head. A new mixed-symbol fallback must
/// not discard them merely to correct cached glyph formatting. Both run orders are material.
#[test]
fn untracked_unframed_mixed_forms_keep_original_public_head_information() {
    let mut failures = Vec::new();
    let mut cases = 0;
    for first in [false, true] {
        for (name, ordinary) in [("bmp", "x"), ("emoji", "\u{1F600}"), ("cjk_extension", "\u{20000}")] {
            cases += 1;
            let case = format!("{name}:symbol_first={first}");
            let sym = run(r#"<w:sym w:font="Synthetic Symbols" w:char="F041"/>"#);
            let txt = run(&format!("<w:t>{ordinary}</w:t>"));
            let result = if first { format!("{sym}{txt}") } else { format!("{txt}{sym}") };
            let expected = if first { format!("\u{F041}{ordinary}") } else { format!("{ordinary}\u{F041}") };
            let mut doc = document(&result);
            let mut lost = false;
            for stage in 0..=2 {
                let p = doc.body[0].as_para().unwrap();
                assert_eq!(p.plain_text(), expected, "the two source runs must survive");
                let field = field(p);
                flags(field);
                let definition = matches!(field, InlineObject::Field { form, .. } if form.contains("PublicBaselineField") && form.contains("<w:maxLength w:val=\"41\"/>"));
                let identity = field.legacy_form().is_some();
                let emitted = if stage < 2 {
                    let (next, xml) = save_again(doc);
                    let present = xml.contains("<w:ffData>") && xml.contains("PublicBaselineField") && xml.contains("<w:maxLength w:val=\"41\"/>");
                    doc = next;
                    Some(present)
                } else {
                    None
                };
                eprintln!("{}", json!({"case":case,"stage":stage,"definition":definition,"legacy_form":identity,"emitted_ffData":emitted}));
                lost |= !definition || !identity || emitted == Some(false);
            }
            if lost {
                failures.push(case);
            }
        }
    }
    assert!(failures.is_empty(), "{} of {cases} cases lost information retained by public head: {}", failures.len(), failures.join(", "));
}

/// Tracked result content already requires a range on the public head. A form check must not
/// suppress that independent path and move the revision onto the whole compact field.
#[test]
fn tracked_form_result_keeps_the_predating_range_path() {
    let result = format!(r#"<w:ins w:id="7" w:author="Synthetic Revision">{}</w:ins>"#, run("<w:t>Tracked result.</w:t>"));
    let mut doc = document(&result);
    for stage in 0..=2 {
        let p = doc.body[0].as_para().unwrap();
        let field = field(p);
        flags(field);
        assert!(matches!(field, InlineObject::FieldStart { .. }), "tracked content retains the original range representation");
        let offset = p.text.find("Tracked result.").expect("result text remains ordinary content");
        assert!(p.props_of_char(offset).ins.is_some(), "the tracked revision remains on its result text");
        assert!(p.objects.iter().any(|o| matches!(o, InlineObject::FieldEnd)));
        eprintln!("{}", json!({"case":"tracked_range_control","stage":stage,"range":true,"legacy_form":field.legacy_form().is_some()}));
        if stage < 2 {
            let (next, xml) = save_again(doc);
            assert!(xml.contains("<w:ins"));
            doc = next;
        }
    }
}

/// A framed result likewise predates the mixed-symbol fallback. Retain the drawing and range;
/// do not flatten it into a compact string in order to keep a form definition.
#[test]
fn framed_form_result_keeps_the_predating_range_path() {
    let drawing = r##"<w:r><w:pict><v:rect id="SyntheticShape" style="width:24pt;height:16pt" fillcolor="#ff0000" stroked="f"/></w:pict></w:r>"##;
    let mut doc = document(&format!("{drawing}{}", run("<w:t>After shape.</w:t>")));
    for stage in 0..=2 {
        let p = doc.body[0].as_para().unwrap();
        let field = field(p);
        flags(field);
        assert!(matches!(field, InlineObject::FieldStart { .. }), "framed content retains the original range representation");
        assert!(p.objects.iter().any(|o| o.frame().is_some()), "fixture and result must contain a genuine framed object");
        assert!(p.text.contains("After shape."));
        assert!(p.objects.iter().any(|o| matches!(o, InlineObject::FieldEnd)));
        eprintln!("{}", json!({"case":"framed_range_control","stage":stage,"range":true,"legacy_form":field.legacy_form().is_some()}));
        if stage < 2 {
            doc = save_again(doc).0;
        }
    }
}

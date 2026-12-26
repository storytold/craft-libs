//! Reviewer-owned synthetic ffData probe; no production change or external document.
use std::io::{Cursor, Read, Write};

use craft_wordmodel::{InlineObject, Path, StoryRef};
use serde_json::json;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const FORM: &str = r#"<w:ffData><w:name w:val="SyntheticField"/><w:enabled/><w:calcOnExit w:val="0"/><w:textInput><w:maxLength w:val="40"/></w:textInput></w:ffData>"#;

fn run(body: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rFonts w:ascii="Synthetic Body" w:hAnsi="Synthetic Body" w:eastAsia="Synthetic Body"/></w:rPr>{body}</w:r>"#)
}

fn input(ordinary: &str, symbol_first: Option<bool>) -> Vec<u8> {
    let text = run(&format!("<w:t>{ordinary}</w:t>"));
    let symbol = run(r#"<w:sym w:font="Synthetic Symbols" w:char="F041"/>"#);
    let result = match symbol_first {
        Some(true) => format!("{symbol}{text}"),
        Some(false) => format!("{text}{symbol}"),
        None => text,
    };
    let xml = format!(
        r#"<w:document {NS}><w:body><w:p><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1" w:dirty="true">{FORM}</w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> FORMTEXT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>Outside.</w:t></w:r></w:p></w:body></w:document>"#
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[derive(Debug)]
struct Observation {
    definition: bool,
    legacy_form: bool,
    emitted: Option<bool>,
}

fn observe(case: &str, ordinary: &str, symbol_first: Option<bool>) -> Vec<Observation> {
    let mut document = craft_docx::read(&input(ordinary, symbol_first)).unwrap();
    let mut observations = Vec::new();
    for stage in 0..=2 {
        let paragraph = document.body[0].as_para().unwrap();
        let compact = matches!(paragraph.objects.as_slice(), [InlineObject::Field { .. }]);
        let field = paragraph.objects.iter().find(|o| matches!(o, InlineObject::Field { .. } | InlineObject::FieldStart { .. })).unwrap();
        match field {
            InlineObject::Field { instr, locked, dirty, .. } | InlineObject::FieldStart { instr, locked, dirty, .. } => {
                assert_eq!(instr, "FORMTEXT");
                assert!(*locked && *dirty, "field flags survive in either representation");
            }
            _ => unreachable!(),
        }
        let definition = matches!(field, InlineObject::Field { form, .. } if form.contains("<w:ffData>") && form.contains("SyntheticField"));
        let legacy_form = field.legacy_form().is_some();
        let expected = match symbol_first {
            Some(true) => format!("\u{F041}{ordinary}"),
            Some(false) => format!("{ordinary}\u{F041}"),
            None => ordinary.to_string(),
        };
        assert_eq!(paragraph.plain_text(), expected, "the actual cached text survives");
        let emitted = if stage < 2 {
            document.para_mut(StoryRef::Body, &Path::top(1)).unwrap().insert_text(0, "Edit. ", &Default::default()).unwrap();
            let bytes = craft_docx::write(&document).unwrap();
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
            let mut xml = String::new();
            archive.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
            let retained = xml.contains("<w:ffData>") && xml.contains("SyntheticField") && xml.contains("<w:maxLength w:val=\"40\"/>");
            document = craft_docx::read(&bytes).unwrap();
            Some(retained)
        } else {
            None
        };
        eprintln!(
            "{}",
            json!({"case":case,"stage":stage,"compact":compact,"definition":definition,"legacy_form":legacy_form,"emitted_ffData":emitted})
        );
        observations.push(Observation { definition, legacy_form, emitted });
    }
    observations
}

#[test]
fn symbol_first_supplementary_form_keeps_definition() {
    let mut missing = Vec::new();
    for (case, ordinary) in [("emoji_form", "\u{1F600}"), ("cjk_extension_form", "\u{20000}")] {
        for (stage, observation) in observe(case, ordinary, Some(true)).into_iter().enumerate() {
            if !observation.definition || !observation.legacy_form || observation.emitted == Some(false) {
                missing.push(format!("{case}:stage={stage}"));
            }
        }
    }
    assert!(missing.is_empty(), "form definition lost: {}", missing.join(", "));
}

#[test]
fn ordinary_supplementary_form_control_keeps_definition() {
    for observation in observe("ordinary_only_form", "\u{1F600}\u{20000}", None) {
        assert!(observation.definition && observation.legacy_form);
        assert_ne!(observation.emitted, Some(false));
    }
}

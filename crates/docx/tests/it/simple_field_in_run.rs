//! Simple fields (`w:fldSimple`) nested inside a run (`w:r`).
use std::io::Write;

use craft_wordmodel::{InlineObject, StoryRef};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

fn package(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let xml = format!("<w:document {W_NS}><w:body>{body}</w:body></w:document>");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, value) in [("word/document.xml", xml.as_str()), ("_rels/.rels", ROOT_RELS)].into_iter().chain(extra.iter().copied()) {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(value.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn simple_field_inside_run_keeps_result_and_survives_save() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">This letter is dated </w:t></w:r><w:r><w:fldSimple w:instr=" DATE "><w:r><w:t>8 November 2026</w:t></w:r></w:fldSimple></w:r><w:r><w:t>.</w:t></w:r></w:p>"#;
    let mut doc = craft_docx::read(&package(body, &[])).unwrap();
    for pass in 0..2 {
        assert_eq!(doc.plain_text(StoryRef::Body), "This letter is dated 8 November 2026.", "pass {pass}");
        let para = doc.body[0].as_para().unwrap();
        assert_eq!(
            para.objects,
            vec![InlineObject::Field {
                instr: "DATE".into(),
                result: "8 November 2026".into(),
                locked: false,
                dirty: false,
                code: false,
                form: String::new(),
            }],
            "pass {pass}"
        );
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    }
}

#[test]
fn simple_field_inside_run_inherits_outer_formatting_when_result_has_no_rpr() {
    let body = concat!(
        // Outer bold reaches a result run that has no own w:rPr.
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:fldSimple w:instr=" DATE "><w:r><w:t>8 November 2026</w:t></w:r></w:fldSimple></w:r></w:p>"#,
        // A result run with its own w:rPr owns the field's formatting, matching complex fields.
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:fldSimple w:instr=" DATE "><w:r><w:rPr><w:i/></w:rPr><w:t>8 November 2026</w:t></w:r></w:fldSimple></w:r></w:p>"#,
        // An empty simple field inside a formatted run keeps the enclosing run's formatting.
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:fldSimple w:instr=" DATE "/></w:r></w:p>"#,
    );
    let mut doc = craft_docx::read(&package(body, &[])).unwrap();
    for pass in 0..2 {
        let p0 = doc.body[0].as_para().unwrap();
        assert_eq!(p0.plain_text(), "8 November 2026", "pass {pass}");
        assert_eq!(p0.props_of_char(0).bold, Some(true), "pass {pass}");

        let p1 = doc.body[1].as_para().unwrap();
        assert_eq!(p1.plain_text(), "8 November 2026", "pass {pass}");
        assert_eq!(p1.props_of_char(0).italic, Some(true), "pass {pass}");
        assert_eq!(p1.props_of_char(0).bold, None, "pass {pass}");

        let p2 = doc.body[2].as_para().unwrap();
        assert_eq!(p2.props_at(0).bold, Some(true), "pass {pass}");
        assert!(matches!(&p2.objects[0], InlineObject::Field { instr, result, .. } if instr == "DATE" && result.is_empty()), "pass {pass}");

        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    }
}

#[test]
fn simple_field_inside_run_keeps_attrs_revisions_and_footnote_order() {
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#;
    let footnotes = format!(r#"<w:footnotes {W_NS}><w:footnote w:id="1"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#);
    let body = concat!(
        r#"<w:p><w:ins w:id="1" w:author="Alice"><w:r><w:rPr><w:b/></w:rPr><w:fldSimple w:instr=" DATE " w:fldLock="1" w:dirty="1"><w:r><w:t>8 November 2026</w:t></w:r></w:fldSimple></w:r></w:ins></w:p>"#,
        r#"<w:p><w:del w:id="2" w:author="Bob"><w:r><w:fldSimple w:instr=" DATE "><w:r><w:delText>7 November 2026</w:delText></w:r></w:fldSimple></w:r></w:del></w:p>"#,
        r#"<w:p><w:r><w:footnoteReference w:id="1"/><w:fldSimple w:instr=" DATE "><w:r><w:t>8 November 2026</w:t></w:r></w:fldSimple></w:r></w:p>"#,
    );
    let doc = craft_docx::read(&package(body, &[("word/_rels/document.xml.rels", rels), ("word/footnotes.xml", &footnotes)])).unwrap();

    let p0 = doc.body[0].as_para().unwrap();
    assert!(p0.props_of_char(0).ins.is_some());
    assert_eq!(p0.props_of_char(0).bold, Some(true));
    assert_eq!(
        p0.objects,
        vec![InlineObject::Field {
            instr: "DATE".into(),
            result: "8 November 2026".into(),
            locked: true,
            dirty: true,
            code: false,
            form: String::new(),
        }]
    );

    let p1 = doc.body[1].as_para().unwrap();
    assert!(p1.props_of_char(0).del.is_some());
    assert!(matches!(&p1.objects[0], InlineObject::Field { instr, result, .. } if instr == "DATE" && result == "7 November 2026"));

    let p2 = doc.body[2].as_para().unwrap();
    assert_eq!(p2.objects.len(), 2);
    assert!(matches!(p2.objects[0], InlineObject::NoteRef { .. }));
    assert!(matches!(&p2.objects[1], InlineObject::Field { instr, result, .. } if instr == "DATE" && result == "8 November 2026"));
}

#[test]
fn deeply_nested_simple_fields_past_field_depth_keep_innermost_text() {
    let mut direct = String::from("<w:p>");
    for _ in 0..36 {
        direct.push_str(r#"<w:fldSimple w:instr=" DATE ">"#);
    }
    direct.push_str("<w:r><w:t>inner direct</w:t></w:r>");
    for _ in 0..36 {
        direct.push_str("</w:fldSimple>");
    }
    direct.push_str("</w:p>");

    let mut alternating = String::from("<w:p>");
    for _ in 0..36 {
        alternating.push_str(r#"<w:r><w:fldSimple w:instr=" DATE ">"#);
    }
    alternating.push_str("<w:r><w:t>inner run</w:t></w:r>");
    for _ in 0..36 {
        alternating.push_str("</w:fldSimple></w:r>");
    }
    alternating.push_str("</w:p>");

    let body = format!("{direct}{alternating}");
    let mut doc = craft_docx::read(&package(&body, &[])).unwrap();
    for pass in 0..2 {
        assert_eq!(doc.body[0].as_para().unwrap().plain_text(), "inner direct", "direct pass {pass}");
        assert_eq!(doc.body[1].as_para().unwrap().plain_text(), "inner run", "alternating pass {pass}");
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    }
}

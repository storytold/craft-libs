//! The `wc:khmer` mark that tells Khmer Justify from Thai Distributed counts only in WordCraft's
//! namespace (`urn:wordcraft:ext`), whatever prefix a file binds it to: an unqualified `khmer`
//! attribute or one in another namespace leaves Thai Distributed as it is.

use std::io::Write;

use craft_wordmodel::Document;
use craft_wordmodel::props::Align;

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// A package whose body is `body`, with `ns` declared on the document element.
fn docx(ns: &str, body: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" {ns}><w:body>{body}</w:body></w:document>"#
    );
    zip(&[("_rels/.rels", root.as_bytes()), ("word/document.xml", doc.as_bytes())])
}

fn aligns(d: &Document) -> Vec<Option<Align>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.align).collect()
}

#[test]
fn only_the_wordcraft_namespace_marks_khmer_justify() {
    let para = |jc: &str| format!(r#"<w:p><w:pPr>{jc}</w:pPr><w:r><w:t>ខ្មែរ</w:t></w:r></w:p>"#);
    let body = [
        para(r#"<w:jc w:val="thaiDistribute" khmer="1"/>"#),
        para(r#"<w:jc w:val="thaiDistribute" x:khmer="1"/>"#),
        para(r#"<w:jc w:val="thaiDistribute" k:khmer="true"/>"#),
        para(r#"<w:jc w:val="thaiDistribute"/>"#),
    ]
    .concat();
    let d = craft_docx::read(&docx(r#"xmlns:x="urn:example:other" xmlns:k="urn:wordcraft:ext""#, &body)).unwrap();
    assert_eq!(
        aligns(&d),
        [Some(Align::ThaiDistribute), Some(Align::ThaiDistribute), Some(Align::KhmerJustify), Some(Align::ThaiDistribute)],
        "unqualified, another namespace, WordCraft's under another prefix, no mark"
    );
}

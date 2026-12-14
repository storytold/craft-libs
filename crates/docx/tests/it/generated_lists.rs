//! A table of authorities, an index or a bibliography is a field whose result is its entries,
//! one paragraph each. Reading and saving keeps that result inside the field, so a program that
//! updates the list replaces the entries instead of adding a second copy (storytold/wordcraft#8005).
//! All markup here is synthetic, written from ECMA-376.

use std::io::Write;

use craft_docx::{read, write};
use craft_wordmodel::{Document, Path, StoryRef};

fn package(body: &str) -> Vec<u8> {
    let xml = format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, value) in [
        ("word/document.xml", xml.as_str()),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(value.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn fld(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// The list's field opens before its heading entry, its entries follow one paragraph each, and
/// it closes at the end of the last; a paragraph of ordinary text comes after it.
fn list(code: &str) -> Vec<u8> {
    let head = format!(
        "<w:p>{}<w:r><w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r>{}{}</w:p>",
        fld("begin"),
        fld("separate"),
        run("Heading")
    );
    let entry = format!("<w:p>{}<w:r><w:tab/></w:r>{}</w:p>", run("First entry"), run("1"));
    let last = format!("<w:p>{}<w:r><w:tab/></w:r>{}{}</w:p>", run("Second entry"), run("2"), fld("end"));
    package(&format!("{head}{entry}{last}<w:p>{}</w:p>", run("After")))
}

fn para_text(d: &Document, i: usize) -> String {
    d.para(StoryRef::Body, &Path::top(i)).map(|p| p.plain_text()).unwrap_or_default()
}

/// The list's field runs from the heading paragraph to the last entry, around all three.
fn assert_spans_entries(d: &Document, code: &str) {
    let r = d.field_ranges(StoryRef::Body);
    let f = r.iter().find(|f| f.instr.starts_with(code)).unwrap_or_else(|| panic!("{code}: no range field in {r:?}"));
    assert_eq!(f.start.path, Path::top(0), "{code}");
    assert_eq!(f.end.path, Path::top(2), "{code}: the field ends after its last entry");
    assert!(!d.has_unbalanced_field_ranges(), "{code}");
    assert!(para_text(d, 2).contains("Second entry"), "{code}");
    assert!(para_text(d, 3).contains("After"), "{code}");
}

#[test]
fn a_generated_list_keeps_its_entries_inside_its_field_through_a_save() {
    for code in ["TOA \\h \\c \"1\" \\p", "INDEX \\c \"2\"", "BIBLIOGRAPHY"] {
        let read_back = read(&list(code)).unwrap();
        assert_spans_entries(&read_back, code);
        let saved = read(&write(&read_back).unwrap()).unwrap();
        assert_spans_entries(&saved, code);
    }
}

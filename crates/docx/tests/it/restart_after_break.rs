//! `w15:restartNumberingAfterBreak` on a list definition: Word starts the list over after each
//! section break, continuous or not, in modes 14 and 15 (measured in Word for Windows,
//! wordcraft#7382). A save kept the sections and items but dropped the flag, so the list counted
//! on across the break.

use std::io::{Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

fn docx(flag: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let item = |t: &str| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let body = format!(
        r#"{}{}<w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/></w:sectPr></w:pPr></w:p>{}{}"#,
        item("a1"),
        item("a2"),
        item("b1"),
        item("b2")
    );
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let attr = if flag.is_empty() { String::new() } else { format!(r#" w15:restartNumberingAfterBreak="{flag}""#) };
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}" xmlns:w15="{W15}"><w:abstractNum w:abstractNumId="0"{attr}><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in
        [("_rels/.rels", root), ("word/document.xml", &doc), ("word/_rels/document.xml.rels", doc_rels), ("word/numbering.xml", &numbering)]
    {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(xml.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn numbering_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/numbering.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn a_list_that_restarts_after_a_section_break_keeps_its_flag_through_a_save() {
    for (flag, restarts) in [("1", true), ("true", true), ("on", true), ("0", false), ("false", false), ("", false)] {
        let d = craft_docx::read(&docx(flag)).unwrap();
        assert_eq!(d.numbering.abstracts[0].restart_after_section_break, restarts, "{flag:?}");
        let saved = craft_docx::write(&d).unwrap();
        let xml = numbering_xml(&saved);
        assert_eq!(xml.contains(r#"w15:restartNumberingAfterBreak="1""#), restarts, "{flag:?}: {xml}");
        if restarts {
            assert!(xml.contains(&format!(r#"xmlns:w15="{W15}""#)), "the prefix is declared: {xml}");
        }
        let again = craft_docx::read(&saved).unwrap();
        assert_eq!(again.numbering.abstracts[0].restart_after_section_break, restarts, "{flag:?}: read back");
    }
}

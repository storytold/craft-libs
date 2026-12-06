//! A `w:num` that defines a level itself (`w:lvlOverride/w:lvl`) without a `w:startOverride` goes
//! on counting with its abstract list, from the abstract list's start: its own `w:start` counts
//! only with a `w:startOverride`, which then restarts the level there (measured in Word for
//! Windows, wordcraft#7381). The reader took the level's own start as a start override, and a save
//! wrote it as one, so Apache POI's NumberingWOverrides.docx went from 1, B, C, A, B, 4 to
//! 1, A, B, A, B, 3.

use craft_wordmodel::numbering::Counters;
use std::io::{Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn lvl(fmt: &str, start: u32, text: &str) -> String {
    format!(r#"<w:lvl w:ilvl="0"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/></w:lvl>"#)
}

fn docx(over: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let item =
        |num: u32| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
    let body: String = [1, 2, 2, 1, 2].iter().map(|n| item(*n)).collect();
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0">{over}</w:lvlOverride></w:num></w:numbering>"#,
        lvl("decimal", 5, "%1.")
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

/// The labels of the five paragraphs (lists 1, 2, 2, 1, 2), counted in document order.
fn labels(d: &craft_wordmodel::Document) -> Vec<String> {
    let mut c = Counters::default();
    d.body.iter().filter_map(|b| b.as_para()?.props.numbering).map(|n| c.next_label(&d.numbering, n.num, n.level).unwrap().0).collect()
}

fn numbering_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/numbering.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn a_level_a_list_defines_itself_counts_on_with_its_abstract_list() {
    // Word: 5. F. G. 8. I. — the abstract list's start, the override's own (3) unused.
    for start in [1, 3] {
        let d = craft_docx::read(&docx(&lvl("upperLetter", start, "%1."))).unwrap();
        assert!(d.numbering.nums[1].start_overrides.is_empty(), "start {start}");
        assert_eq!(labels(&d), ["5.", "F.", "G.", "8.", "I."], "start {start}");
        let saved = craft_docx::write(&d).unwrap();
        assert!(!numbering_xml(&saved).contains("w:startOverride"), "start {start}: a save adds no restart");
        assert_eq!(labels(&craft_docx::read(&saved).unwrap()), ["5.", "F.", "G.", "8.", "I."], "start {start}: read back");
        // Used first, it starts at the abstract list's 5 too: Word gives E. F. 7. H. for lists
        // 2, 2, 1, 2.
        let mut c = Counters::default();
        let second_first: Vec<String> = [2, 2, 1, 2].iter().map(|n| c.next_label(&d.numbering, *n, 0).unwrap().0).collect();
        assert_eq!(second_first, ["E.", "F.", "7.", "H."], "start {start}");
    }
}

/// A start override beside a level that gives no start restarts at the override's (Word: G. H. for
/// 7), and a save, which writes the level's start, keeps it.
#[test]
fn a_start_override_beside_a_level_with_no_start_keeps_its_value_through_a_save() {
    let no_start = r#"<w:lvl w:ilvl="0"><w:numFmt w:val="upperLetter"/><w:lvlText w:val="%1."/></w:lvl>"#;
    let d = craft_docx::read(&docx(&format!(r#"<w:startOverride w:val="7"/>{no_start}"#))).unwrap();
    let again = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    for d in [&d, &again] {
        assert_eq!(d.numbering.nums[1].start_overrides, [(0, 7)]);
        assert_eq!(d.numbering.nums[1].level_overrides[0].1.start, 7);
        let mut c = Counters::default();
        let labels: Vec<String> = [2, 2].iter().map(|n| c.next_label(&d.numbering, *n, 0).unwrap().0).collect();
        assert_eq!(labels, ["G.", "H."]);
    }
}

#[test]
fn a_start_override_beside_a_level_restarts_at_the_level_s_start() {
    // Word: 5. C. D. 5. F. — restarted at the level's 3, not the override's 1, then counting on.
    let d = craft_docx::read(&docx(&format!(r#"<w:startOverride w:val="1"/>{}"#, lvl("upperLetter", 3, "%1.")))).unwrap();
    assert_eq!(d.numbering.nums[1].start_overrides, [(0, 3)]);
    assert_eq!(labels(&d), ["5.", "C.", "D.", "5.", "F."]);
    assert_eq!(labels(&craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap()), ["5.", "C.", "D.", "5.", "F."]);
}

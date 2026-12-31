//! Compound border lines of thin and thick strokes (`thinThickSmallGap` to
//! `thinThickThinLargeGap`, ECMA-376 Part 1 §17.18.2 ST_Border) on paragraphs, table cells and
//! pages: written back as read, not as a single line. Fixtures are hand-written from the spec.

use std::io::{Read, Write};

use craft_wordmodel::props::BorderStyle;

const LINES: [(&str, BorderStyle); 9] = [
    ("thinThickSmallGap", BorderStyle::ThinThickSmallGap),
    ("thickThinSmallGap", BorderStyle::ThickThinSmallGap),
    ("thinThickThinSmallGap", BorderStyle::ThinThickThinSmallGap),
    ("thinThickMediumGap", BorderStyle::ThinThickMediumGap),
    ("thickThinMediumGap", BorderStyle::ThickThinMediumGap),
    ("thinThickThinMediumGap", BorderStyle::ThinThickThinMediumGap),
    ("thinThickLargeGap", BorderStyle::ThinThickLargeGap),
    ("thickThinLargeGap", BorderStyle::ThickThinLargeGap),
    ("thinThickThinLargeGap", BorderStyle::ThinThickThinLargeGap),
];

fn docx(body: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [("_rels/.rels", root.as_bytes()), ("word/document.xml", doc.as_bytes())] {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

fn side(name: &str, val: &str) -> String {
    format!(r#"<w:{name} w:val="{val}" w:sz="36" w:space="1" w:color="2F5496"/>"#)
}

#[test]
fn compound_paragraph_borders_are_written_back_as_read() {
    let body: String = LINES
        .iter()
        .map(|(val, _)| {
            format!(r#"<w:p><w:pPr><w:pBdr>{}{}</w:pBdr></w:pPr><w:r><w:t>{val}</w:t></w:r></w:p>"#, side("top", val), side("bottom", val))
        })
        .collect();
    let d = craft_docx::read(&docx(&body)).unwrap();
    let got: Vec<Option<BorderStyle>> =
        d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.borders.and_then(|b| b.top).map(|t| t.style)).collect();
    assert_eq!(got, LINES.iter().map(|(_, s)| Some(*s)).collect::<Vec<_>>());
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    for (val, _) in LINES {
        assert_eq!(xml.matches(&format!(r#"w:val="{val}""#)).count(), 2, "{val}: {xml}");
    }
    assert!(!xml.contains(r#"w:val="single""#), "{xml}");
}

#[test]
fn compound_cell_and_page_borders_are_written_back_as_read() {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders>{}</w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders>{}</w:tcBorders></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/><w:sectPr><w:pgBorders w:offsetFrom="text">{}</w:pgBorders></w:sectPr>"#,
        side("top", "thickThinLargeGap"),
        side("left", "thinThickSmallGap"),
        side("right", "thinThickThinMediumGap")
    );
    let xml = document_xml(&craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap());
    for val in ["thickThinLargeGap", "thinThickSmallGap", "thinThickThinMediumGap"] {
        assert_eq!(xml.matches(&format!(r#"w:val="{val}""#)).count(), 1, "{val}: {xml}");
    }
}

#[test]
fn built_in_page_border_art_and_point_sizes_survive_save_and_reopen() {
    // Hand-written from ST_Border. Keep ordinary and unknown styles in a separate section.
    let body = r#"
      <w:p><w:pPr><w:sectPr><w:pgBorders w:offsetFrom="text">
        <w:top w:val="stars" w:sz="31" w:space="3"/>
        <w:left w:val="hearts" w:sz="1" w:space="4"/>
        <w:bottom w:val="apples" w:sz="18" w:space="24"/>
        <w:right w:val="zigZagStitch" w:sz="12" w:space="5"/>
      </w:pgBorders></w:sectPr></w:pPr><w:r><w:t>Art</w:t></w:r></w:p>
      <w:p><w:r><w:t>Ordinary</w:t></w:r></w:p>
      <w:sectPr><w:pgBorders w:offsetFrom="text">
        <w:top w:val="double" w:sz="8" w:space="6" w:color="112233"/>
        <w:bottom w:val="futureUnknownArt" w:sz="24" w:space="7"/>
      </w:pgBorders></w:sectPr>
    "#;
    let mut doc = craft_docx::read(&docx(body)).unwrap();
    let bytes = craft_docx::write(&doc).unwrap();
    let xml = document_xml(&bytes);
    for (edge, token, size, space) in
        [("top", "stars", 31, 3), ("left", "hearts", 1, 4), ("bottom", "apples", 18, 24), ("right", "zigZagStitch", 12, 5)]
    {
        assert!(xml.contains(&format!(r#"<w:{edge} w:val="{token}" w:space="{space}" w:sz="{size}"/>"#)), "{edge}: {xml}");
    }
    assert!(xml.contains(r#"<w:top w:val="double" w:sz="8" w:space="6" w:color="112233"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:bottom w:val="single" w:sz="24" w:space="7" w:color="auto"/>"#), "{xml}");
    assert!(!xml.contains("futureUnknownArt"), "{xml}");

    let reopened = craft_docx::read(&bytes).unwrap();
    let original_sections = doc.sections();
    let reopened_sections = reopened.sections();
    assert_eq!(original_sections.len(), 2);
    assert_eq!(reopened_sections.len(), 2);
    assert!(original_sections[0].1.page_border_art.is_some());
    assert_eq!(reopened_sections[0].1.page_border_art, original_sections[0].1.page_border_art);
    assert_eq!(reopened_sections[0].1.page_borders, original_sections[0].1.page_borders);
    assert!(reopened_sections[1].1.page_border_art.is_none());

    let first = doc.section_mut(0);
    let mut lines = first.page_borders;
    lines.as_mut().unwrap().bottom.as_mut().unwrap().width = 1.0;
    first.set_page_borders(lines);
    assert!(first.page_border_art.is_none());
    let replaced = document_xml(&craft_docx::write(&doc).unwrap());
    assert!(replaced.contains(r#"<w:bottom w:val="single" w:sz="8" w:space="24" w:color="auto"/>"#), "{replaced}");
    assert!(!replaced.contains(r#"w:val="apples""#), "{replaced}");
    assert!(!replaced.contains(r#"w:val="stars""#), "{replaced}");

    doc.section_mut(0).set_page_borders(None);
    let cleared = document_xml(&craft_docx::write(&doc).unwrap());
    assert_eq!(cleared.matches("<w:pgBorders").count(), 1, "{cleared}");
    assert!(cleared.contains(r#"w:val="double" w:sz="8""#), "{cleared}");

    // Art values added to the built-in list keep their token and size on save.
    let added = craft_docx::read(&docx(
        r#"<w:sectPr><w:pgBorders w:offsetFrom="text"><w:top w:val="shapes1" w:sz="4" w:space="2"/><w:left w:val="earth3" w:sz="4" w:space="2"/><w:bottom w:val="triangleCircle2" w:sz="4" w:space="2"/></w:pgBorders></w:sectPr>"#,
    ))
    .unwrap();
    let added_xml = document_xml(&craft_docx::write(&added).unwrap());
    assert!(added_xml.contains(r#"<w:top w:val="shapes1" w:space="2" w:sz="4"/>"#), "{added_xml}");
    assert!(added_xml.contains(r#"<w:left w:val="earth3" w:space="2" w:sz="4"/>"#), "{added_xml}");
    assert!(added_xml.contains(r#"<w:bottom w:val="triangleCircle2" w:space="2" w:sz="4"/>"#), "{added_xml}");
}

const ART_SECTION: &str = r#"<w:sectPr><w:pgBorders w:offsetFrom="text">
    <w:top w:val="stars" w:sz="31" w:space="3"/>
    <w:bottom w:val="apples" w:sz="18" w:space="24"/>
  </w:pgBorders></w:sectPr>"#;

#[test]
fn page_border_lines_assigned_or_edited_directly_replace_the_art_on_save() {
    let mut doc = craft_docx::read(&docx(ART_SECTION)).unwrap();
    // One edge edited in place: it is written as the new line, the untouched edge keeps its art.
    doc.section_mut(0).page_borders.as_mut().unwrap().bottom.as_mut().unwrap().width = 1.0;
    let edited = document_xml(&craft_docx::write(&doc).unwrap());
    assert!(edited.contains(r#"<w:bottom w:val="single" w:sz="8" w:space="24" w:color="auto"/>"#), "{edited}");
    assert!(!edited.contains(r#"w:val="apples""#), "{edited}");
    assert!(edited.contains(r#"<w:top w:val="stars" w:space="3" w:sz="31"/>"#), "{edited}");

    // The whole value assigned, as an editor command does: no art is written.
    let mut doc = craft_docx::read(&docx(ART_SECTION)).unwrap();
    let mut lines = doc.section_mut(0).page_borders;
    lines.as_mut().unwrap().top.as_mut().unwrap().color = craft_wordmodel::Rgb::parse("010203");
    doc.section_mut(0).page_borders = lines;
    let assigned = document_xml(&craft_docx::write(&doc).unwrap());
    assert!(assigned.contains(r#"<w:top w:val="single" w:sz="31" w:space="3" w:color="010203"/>"#), "{assigned}");
    assert!(!assigned.contains(r#"w:val="stars""#), "{assigned}");
    assert!(assigned.contains(r#"<w:bottom w:val="apples" w:space="24" w:sz="18"/>"#), "{assigned}");
}

#[test]
fn art_edge_with_an_out_of_range_size_keeps_its_line_width_on_save() {
    let body = r#"<w:sectPr><w:pgBorders><w:top w:val="stars" w:sz="32" w:space="3"/></w:pgBorders></w:sectPr>"#;
    let doc = craft_docx::read(&docx(body)).unwrap();
    let width = |d: &craft_wordmodel::Document| d.sections()[0].1.page_borders.unwrap().top.unwrap().width;
    let bytes = craft_docx::write(&doc).unwrap();
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"<w:top w:val="stars" w:space="3" w:sz="32"/>"#), "{xml}");
    assert_eq!(width(&craft_docx::read(&bytes).unwrap()), width(&doc));
}

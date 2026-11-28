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

/// The cell's diagonal borders (`w:tl2br`, `w:tr2bl`) round trip with their style, size and
/// colour; a no-edit save used to drop both (#7122).
#[test]
fn diagonal_cell_borders_are_written_back_as_read() {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders>{}{}</w:tcBorders></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        r#"<w:tl2br w:val="single" w:sz="12" w:space="0" w:color="770088"/>"#, r#"<w:tr2bl w:val="dashed" w:sz="24" w:space="0" w:color="009933"/>"#
    );
    let xml = document_xml(&craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap());
    assert!(xml.contains(r#"<w:tl2br w:val="single" w:sz="12" w:space="0" w:color="770088"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:tr2bl w:val="dashed" w:sz="24" w:space="0" w:color="009933"/>"#), "{xml}");
}

/// Interior and diagonal borders together: `CT_TcBorders`' sequence puts `insideH`/`insideV`
/// before the diagonals, and a mixed cell writes them in that order.
#[test]
fn interior_borders_precede_the_diagonals() {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:tcBorders>{}{}</w:tcBorders></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#, r#"<w:tl2br w:val="single" w:sz="12" w:space="0" w:color="770088"/>"#
    );
    let xml = document_xml(&craft_docx::write(&craft_docx::read(&docx(&body)).unwrap()).unwrap());
    let inside = xml.find(r#"<w:insideH"#).expect("insideH is written");
    let diagonal = xml.find(r#"<w:tl2br"#).expect("tl2br is written");
    assert!(inside < diagonal, "insideH comes before tl2br: {xml}");
}

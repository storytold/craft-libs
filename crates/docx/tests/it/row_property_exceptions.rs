//! Row-level table property exceptions (`w:tblPrEx` in `w:tr`, ECMA-376 Part 1 §17.4.61).
//! Fixtures are hand-written from the spec.

use std::io::{Read, Write};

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

fn row(ex: &str, text: &str) -> String {
    format!(
        r#"<w:tr>{ex}<w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr>"#
    )
}

#[test]
fn row_property_exceptions_round_trip_before_the_row_properties() {
    let ex = r#"<w:tblPrEx><w:tblW w:w="3000" w:type="dxa"/><w:jc w:val="center"/><w:tblInd w:w="240" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPrEx>"#;
    let body = format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}{}</w:tbl><w:p/>"#, row(ex, "A"), row("", "B"));
    let d = craft_docx::read(&docx(&body)).unwrap();
    let out = craft_docx::write(&d).unwrap();
    let xml = document_xml(&out);
    assert_eq!(xml.matches("<w:tblPrEx>").count(), 1, "{xml}");
    assert!(xml.contains(r#"<w:tr><w:tblPrEx><w:tblW w:w="3000" w:type="dxa"/><w:jc w:val="center"/><w:tblInd w:w="240" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPrEx><w:trPr>"#), "{xml}");
    // Reading the output again gives the same exception on the first row only.
    let back = craft_docx::read(&out).unwrap();
    let t = back.body.iter().find_map(|b| b.as_table()).unwrap();
    let x = t.rows[0].props.exceptions.as_ref().expect("first row keeps its exceptions");
    assert_eq!(x.width, Some(150.0));
    assert!(x.fixed);
    assert!(t.rows[1].props.exceptions.is_none());
}

#[test]
fn an_empty_row_exception_element_is_kept() {
    let body = format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}</w:tbl><w:p/>"#, row("<w:tblPrEx/>", "A"));
    let d = craft_docx::read(&docx(&body)).unwrap();
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(xml.contains("<w:tblPrEx></w:tblPrEx>") || xml.contains("<w:tblPrEx/>"), "{xml}");
}

#[test]
fn table_row_and_cell_revisions_survive_docx_and_flat_opc() {
    use craft_wordmodel::RevisionKind::{Delete, Format, Insert};

    let body = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2880"/><w:gridCol w:w="2880"/></w:tblGrid>
      <w:tr>
        <w:tblPrEx><w:tblW w:w="2880" w:type="dxa"/><w:tblPrExChange w:id="1" w:author="Avery"><w:tblPrEx>
          <w:tblW w:w="1440" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="8"/></w:tblBorders>
        </w:tblPrEx></w:tblPrExChange></w:tblPrEx>
        <w:trPr><w:ins w:id="2" w:author="Blair" w:date="2026-01-02T03:04:05"/></w:trPr>
        <w:tc><w:tcPr><w:cellIns w:id="3" w:author="Casey"/></w:tcPr><w:p><w:r><w:t>New cell</w:t></w:r></w:p></w:tc>
        <w:tc><w:tcPr><w:cellDel w:id="4" w:author="Drew"/></w:tcPr><w:p><w:r><w:t>Old cell</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr><w:trPr><w:del w:id="5" w:author="Emery"/></w:trPr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Old row</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>"#;
    let doc = craft_docx::read(&docx(body)).unwrap();
    let package = craft_docx::write(&doc).unwrap();
    let flat = craft_docx::write_flat(&doc).unwrap();
    let xml = document_xml(&package);
    assert!(xml.contains("</w:tblPrExChange></w:tblPrEx><w:trPr><w:ins "), "{xml}");
    for d in [doc, craft_docx::read(&package).unwrap(), craft_docx::read_xml(&flat).unwrap()] {
        let t = d.body.iter().find_map(|b| b.as_table()).unwrap();
        let [new, old] = t.rows.as_slice() else { panic!("row count changed") };
        let ex = new.props.exceptions.as_ref().unwrap();
        let change = ex.fmt_change.as_ref().unwrap();
        assert_eq!((ex.width, change.old.width), (Some(144.0), Some(72.0)));
        assert!(change.old.borders.is_some(), "the previous border must survive for rejection");
        for (index, kind, author) in [
            (Some(change.rev), Format, "Avery"),
            (new.props.ins, Insert, "Blair"),
            (new.cells[0].props.ins, Insert, "Casey"),
            (new.cells[1].props.del, Delete, "Drew"),
            (old.props.del, Delete, "Emery"),
        ] {
            let rev = &d.revisions[index.unwrap() as usize];
            assert_eq!((rev.kind, rev.author.as_str()), (kind, author));
        }
        assert_eq!(d.revisions[new.props.ins.unwrap() as usize].date, "2026-01-02T03:04:05");
        assert_eq!(new.cells[0].blocks[0].as_para().unwrap().text, "New cell");
        assert_eq!(new.cells[1].blocks[0].as_para().unwrap().text, "Old cell");
        assert_eq!(old.cells[0].blocks[0].as_para().unwrap().text, "Old row");
    }
}

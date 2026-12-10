//! Text frames (`w:framePr`, ECMA-376 §17.3.1.11) whose place comes from the paragraph's style.

use std::io::Write;

fn read(styles: &str, body: &str) -> craft_wordmodel::Document {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let rel = |id: &str, kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in [
        ("_rels/.rels", rel("r1", "officeDocument", "word/document.xml")),
        ("word/_rels/document.xml.rels", rel("s1", "styles", "styles.xml")),
        ("word/document.xml", format!("<w:document {ns}><w:body>{body}</w:body></w:document>")),
        ("word/styles.xml", format!("<w:styles {ns}>{styles}</w:styles>")),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    craft_docx::read(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn a_frame_takes_what_it_leaves_out_from_the_style() {
    let style = |id: &str, based: &str, frame: &str| {
        format!(r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{id}"/>{based}<w:pPr><w:framePr {frame}/></w:pPr></w:style>"#)
    };
    // The derived style comes before the one it is based on.
    let styles = style("Narrow", r#"<w:basedOn w:val="Address"/>"#, r#"w:w="2000""#)
        + &style(
            "Address",
            "",
            r#"w:w="4320" w:h="965" w:hSpace="187" w:wrap="around" w:vAnchor="page" w:hAnchor="margin" w:xAlign="right" w:y="966" w:anchorLock="1""#,
        );
    let p = |style: &str, frame: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:framePr {frame}/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
    let body = p("Address", r#"w:wrap="notBeside""#) + &p("Narrow", r#"w:wrap="notBeside""#) + &p("Address", r#"w:x="100" w:yAlign="inline""#);
    let d = read(&styles, &body);
    let frames: Vec<_> = d.body.iter().map(|b| b.as_para().unwrap().props.frame.clone().unwrap()).collect();
    let address = d.styles.get("Address").unwrap().para.frame.clone().unwrap();
    assert_eq!(frames[0], craft_wordmodel::props::TextFrame { wrap: "notBeside".into(), ..address.clone() });
    assert_eq!(frames[1], craft_wordmodel::props::TextFrame { wrap: "notBeside".into(), w: Some(100.0), ..address.clone() });
    // An offset of its own takes the place of the style's alignment.
    assert_eq!((frames[2].x, frames[2].x_align.as_deref(), frames[2].y_align.as_deref()), (5.0, None, Some("inline")));
}

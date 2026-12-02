//! A list level's paragraph properties (`w:lvl/w:pPr`, ECMA-376 §17.9.22) beyond its indents and
//! number tab, such as spacing, are read onto the level and written back.
use craft_wordmodel::props::{LineSpacing, TabAlign, TabLeader, TabStop};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package() -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p></w:body></w:document>"#
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:keepNext/><w:tabs><w:tab w:val="num" w:pos="720"/></w:tabs><w:spacing w:before="240" w:after="60" w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:hanging="360"/><w:contextualSpacing/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%2."/><w:lvlJc w:val="left"/><w:pPr><w:tabs><w:tab w:val="num" w:pos="1080"/><w:tab w:val="right" w:leader="dot" w:pos="2880"/></w:tabs><w:ind w:left="1080" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in [
        ("_rels/.rels", root),
        ("word/document.xml", doc.as_str()),
        ("word/_rels/document.xml.rels", rels),
        ("word/numbering.xml", numbering.as_str()),
    ] {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn check(doc: &craft_wordmodel::Document) {
    let level = &doc.numbering.abstracts[0].levels[0];
    let p = &level.para;
    assert_eq!(p.space_before, Some(12.0));
    assert_eq!(p.space_after, Some(3.0));
    assert_eq!(p.line_spacing, Some(LineSpacing::Multiple(1.5)));
    assert_eq!(p.contextual_spacing, Some(true));
    assert_eq!(p.keep_next, Some(true));
    // Indents and the number's tab stay on the level's own fields.
    assert_eq!((level.indent, level.hanging, level.tab), (36.0, 18.0, Some(36.0)));
    assert_eq!((p.indent_left, p.indent_first, p.tabs.as_ref()), (None, None, None));
    // A level's other tab stops are kept beside its number's tab.
    let level = &doc.numbering.abstracts[0].levels[1];
    assert_eq!(level.tab, Some(54.0));
    assert_eq!(level.para.tabs, Some(vec![TabStop { pos: 144.0, align: TabAlign::Right, leader: TabLeader::Dot }]));
}

#[test]
fn a_levels_paragraph_properties_are_read_and_round_trip() {
    let doc = craft_docx::read(&package()).unwrap();
    check(&doc);
    let again = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    check(&again);
}

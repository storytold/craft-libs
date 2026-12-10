//! List style links (`w:styleLink` and `w:numStyleLink`) in `word/numbering.xml`.
use craft_wordmodel::Document;
use craft_wordmodel::numbering::{AbstractNum, Level, ListKind, Num, levels_for};
use craft_wordmodel::props::{NumRef, ParaProps};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::styles::{Style, StyleKind};
use std::io::{Read, Write};
use std::sync::Arc;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package(styles_xml: &str, numbering_xml: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>item</w:t></w:r></w:p></w:body></w:document>"#
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in [
        ("_rels/.rels", root),
        ("word/document.xml", doc.as_str()),
        ("word/_rels/document.xml.rels", rels),
        ("word/styles.xml", styles_xml),
        ("word/numbering.xml", numbering_xml),
    ] {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn read_numbering_xml(bytes: &[u8]) -> String {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut file = archive.by_name("word/numbering.xml").unwrap();
    let mut out = String::new();
    file.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn list_style_links_round_trip_and_follow_ooxml_order() {
    let mut doc = Document::new();
    let mut def_levels = levels_for(ListKind::Outline);
    def_levels[0] = Level { format: NumFormat::UpperRoman, text: "Section %1.".into(), ..def_levels[0].clone() };

    let numbering = Arc::make_mut(&mut doc.numbering);
    numbering.abstracts.push(AbstractNum {
        id: 0,
        name: Some("SpecList".into()),
        levels: def_levels.clone(),
        style_link: Some("SpecList".into()),
        ..Default::default()
    });
    numbering.nums.push(Num { id: 1, abstract_id: 0, ..Default::default() });
    numbering.abstracts.push(AbstractNum {
        id: 1,
        levels: levels_for(ListKind::Numbered),
        num_style_link: Some("SpecList".into()),
        ..Default::default()
    });
    numbering.nums.push(Num { id: 2, abstract_id: 1, ..Default::default() });

    Arc::make_mut(&mut doc.styles).styles.push(Style {
        id: "SpecList".into(),
        name: "SpecList".into(),
        kind: StyleKind::Numbering,
        para: ParaProps { numbering: Some(NumRef { num: 1, level: 0 }), ..Default::default() },
        ..Default::default()
    });

    let bytes = craft_docx::write(&doc).unwrap();
    let xml = read_numbering_xml(&bytes);

    let name_pos = xml.find(r#"<w:name w:val="SpecList"/>"#).expect("w:name present");
    let style_link_pos = xml.find(r#"<w:styleLink w:val="SpecList"/>"#).expect("w:styleLink present");
    let num_style_link_pos = xml.find(r#"<w:numStyleLink w:val="SpecList"/>"#).expect("w:numStyleLink present");
    let first_lvl_pos = xml.find(r#"<w:lvl w:ilvl="0">"#).expect("w:lvl present");
    assert!(name_pos < style_link_pos && style_link_pos < first_lvl_pos, "CT_AbstractNum order: name < styleLink < lvl");
    assert!(style_link_pos < num_style_link_pos);

    let reopened = craft_docx::read(&bytes).unwrap();
    let def = reopened.numbering.style_definition("SpecList").expect("style_link preserved");
    assert_eq!(def.id, 0);
    assert_eq!(def.style_link.as_deref(), Some("SpecList"));
    assert_eq!(def.num_style_link, None);

    let follower = reopened.numbering.abstract_of(2).expect("linked list present");
    assert_eq!(follower.style_link, None);
    assert_eq!(follower.num_style_link.as_deref(), Some("SpecList"));
    assert_eq!(follower.levels[0].format, NumFormat::UpperRoman);
    assert_eq!(follower.levels[0].text, "Section %1.");
}

#[test]
fn num_style_link_resolves_via_style_link_or_style_num_fallback() {
    // StyleA is linked via w:styleLink only (no w:pPr/w:numPr on the style);
    // StyleB has no w:styleLink on its abstractNum and is found through styles.xml w:numId.
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <w:styles xmlns:w="{W}">
          <w:style w:type="numbering" w:customStyle="1" w:styleId="StyleA">
            <w:name w:val="StyleA"/>
          </w:style>
          <w:style w:type="numbering" w:customStyle="1" w:styleId="StyleB">
            <w:name w:val="StyleB"/>
            <w:pPr><w:numPr><w:numId w:val="10"/></w:numPr></w:pPr>
          </w:style>
        </w:styles>"#
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <w:numbering xmlns:w="{W}">
          <w:abstractNum w:abstractNumId="0">
            <w:styleLink w:val="StyleA"/>
            <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperLetter"/><w:lvlText w:val="%1)"/></w:lvl>
          </w:abstractNum>
          <w:abstractNum w:abstractNumId="1">
            <w:numStyleLink w:val="StyleA"/>
          </w:abstractNum>
          <w:abstractNum w:abstractNumId="2">
            <w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="(%1)"/></w:lvl>
          </w:abstractNum>
          <w:abstractNum w:abstractNumId="3">
            <w:numStyleLink w:val="StyleB"/>
          </w:abstractNum>
          <w:num w:numId="10"><w:abstractNumId w:val="2"/></w:num>
          <w:num w:numId="11"><w:abstractNumId w:val="1"/></w:num>
          <w:num w:numId="12"><w:abstractNumId w:val="3"/></w:num>
        </w:numbering>"#
    );

    let doc = craft_docx::read(&package(&styles, &numbering)).unwrap();

    let a_follower = doc.numbering.abstract_of(11).unwrap();
    assert_eq!(a_follower.num_style_link.as_deref(), Some("StyleA"));
    assert_eq!(a_follower.levels[0].format, NumFormat::UpperLetter);
    assert_eq!(a_follower.levels[0].text, "%1)");
    assert!(doc.numbering.level_is_defined(11, 0));
    assert!(!doc.numbering.level_is_defined(11, 1));

    let b_follower = doc.numbering.abstract_of(12).unwrap();
    assert_eq!(b_follower.num_style_link.as_deref(), Some("StyleB"));
    assert_eq!(b_follower.levels[0].start, 3);
    assert_eq!(b_follower.levels[0].format, NumFormat::LowerRoman);
    assert_eq!(b_follower.levels[0].text, "(%1)");
    assert!(doc.numbering.level_is_defined(12, 0));
    assert!(!doc.numbering.level_is_defined(12, 1));
}

#[test]
fn invalid_style_link_falls_back_to_valid_num_style_link() {
    let mut doc = Document::new();
    Arc::make_mut(&mut doc.styles).styles.push(Style {
        id: "ValidList".into(),
        name: "ValidList".into(),
        kind: StyleKind::Numbering,
        ..Default::default()
    });
    Arc::make_mut(&mut doc.styles).styles.push(Style {
        id: "BodyPara".into(),
        name: "BodyPara".into(),
        kind: StyleKind::Paragraph,
        ..Default::default()
    });

    let numbering = Arc::make_mut(&mut doc.numbering);
    // Invalid style_link (missing style) + valid num_style_link -> should write w:numStyleLink.
    numbering.abstracts.push(AbstractNum {
        id: 0,
        levels: levels_for(ListKind::Numbered),
        style_link: Some("MissingStyle".into()),
        num_style_link: Some("ValidList".into()),
        ..Default::default()
    });
    // Non-numbering style_link (paragraph style) + valid num_style_link -> should write w:numStyleLink.
    numbering.abstracts.push(AbstractNum {
        id: 1,
        levels: levels_for(ListKind::Numbered),
        style_link: Some("BodyPara".into()),
        num_style_link: Some("ValidList".into()),
        ..Default::default()
    });
    // Both links invalid -> neither should be written.
    numbering.abstracts.push(AbstractNum {
        id: 2,
        levels: levels_for(ListKind::Numbered),
        style_link: Some("BodyPara".into()),
        num_style_link: Some("MissingStyle".into()),
        ..Default::default()
    });
    for i in 0..3u32 {
        numbering.nums.push(Num { id: i + 1, abstract_id: i, ..Default::default() });
    }

    let bytes = craft_docx::write(&doc).unwrap();
    let xml = read_numbering_xml(&bytes);
    assert!(!xml.contains("w:styleLink"), "invalid/non-numbering style_link must not be written");
    assert_eq!(xml.matches(r#"<w:numStyleLink w:val="ValidList"/>"#).count(), 2, "valid num_style_link must not be dropped");
    assert!(!xml.contains("MissingStyle"));
    assert!(!xml.contains("BodyPara"));
}

#[test]
fn many_linked_abstracts_resolve_levels() {
    let count = 400u32;
    let mut styles = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}">"#);
    let mut numbering = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}">"#);
    for i in 0..count {
        let def_id = i * 2;
        let use_id = i * 2 + 1;
        let style_id = format!("ListStyle{i}");
        styles.push_str(&format!(r#"<w:style w:type="numbering" w:customStyle="1" w:styleId="{style_id}"><w:name w:val="{style_id}"/></w:style>"#));
        numbering.push_str(&format!(
            r#"<w:abstractNum w:abstractNumId="{def_id}"><w:styleLink w:val="{style_id}"/><w:lvl w:ilvl="0"><w:start w:val="{start}"/><w:numFmt w:val="decimal"/><w:lvlText w:val="S{i}-%1."/></w:lvl></w:abstractNum>"#,
            start = i + 1
        ));
        numbering.push_str(&format!(r#"<w:abstractNum w:abstractNumId="{use_id}"><w:numStyleLink w:val="{style_id}"/></w:abstractNum>"#));
    }
    for i in 0..count {
        let use_id = i * 2 + 1;
        let num_id = i + 1;
        numbering.push_str(&format!(r#"<w:num w:numId="{num_id}"><w:abstractNumId w:val="{use_id}"/></w:num>"#));
    }
    styles.push_str("</w:styles>");
    numbering.push_str("</w:numbering>");

    let doc = craft_docx::read(&package(&styles, &numbering)).unwrap();
    for i in 0..count {
        let num_id = i + 1;
        let lv = doc.numbering.level(num_id, 0).unwrap();
        assert_eq!(lv.start, i + 1);
        assert_eq!(lv.text, format!("S{i}-%1."));
    }
}

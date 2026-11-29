//! Original synthetic custom XML stores, written from the public OOXML package contract.
use craft_wordmodel::{Path, StoryRef};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const DATA: &str =
    "<?xml version=\"1.0\"?><c:customer xmlns:c=\"urn:original:customer\"><c:name>Atlas Studios</c:name><c:ref>CASE-17</c:ref></c:customer>";
const PROPS: &str = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{22222222-2222-2222-2222-222222222222}"><ds:schemaRefs><ds:schemaRef ds:uri="urn:original:customer"/></ds:schemaRefs></ds:datastoreItem>"#;

fn rels(rows: &[(&str, &str, &str, bool)]) -> String {
    let mut out = format!(r#"<Relationships xmlns="{REL_NS}">"#);
    for (id, kind, target, external) in rows {
        let mode = if *external { r#" TargetMode="External""# } else { "" };
        out.push_str(&format!(r#"<Relationship Id="{id}" Type="{RT}{kind}" Target="{target}"{mode}/>"#));
    }
    out + "</Relationships>"
}

fn fixture() -> BTreeMap<String, Vec<u8>> {
    let doc = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Independent edit.</w:t></w:r></w:p><w:p><w:sdt><w:sdtPr><w:id w:val="42"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p></w:body></w:document>"#;
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/customXml/itemProps1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/></Types>"#;
    [
        ("[Content_Types].xml", types.to_string()),
        ("_rels/.rels", rels(&[("office", "officeDocument", "word/document.xml", false)])),
        ("word/document.xml", doc.to_string()),
        ("word/_rels/document.xml.rels", rels(&[("data", "customXml", "../customXml/item1.xml", false)])),
        ("customXml/item1.xml", DATA.to_string()),
        ("customXml/itemProps1.xml", PROPS.to_string()),
        ("customXml/_rels/item1.xml.rels", rels(&[("properties", "customXmlProps", "itemProps1.xml", false)])),
    ]
    .into_iter()
    .map(|(p, s)| (p.into(), s.into_bytes()))
    .collect()
}

fn zip(parts: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        assert!(parts.insert(name, bytes).is_none(), "duplicate ZIP entry");
    }
    parts
}

fn text(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(parts[name].clone()).unwrap()
}

fn edited_cycles(input: &BTreeMap<String, Vec<u8>>, check: impl Fn(&BTreeMap<String, Vec<u8>>)) {
    let mut doc = craft_docx::read(&zip(input)).unwrap();
    for _ in 0..2 {
        doc.para_mut(StoryRef::Body, &Path::top(0)).unwrap().insert_text(0, "Unrelated edit. ", &Default::default()).unwrap();
        let bytes = craft_docx::write(&doc).unwrap();
        check(&unzip(&bytes));
        doc = craft_docx::read(&bytes).unwrap();
    }
}

#[test]
fn bound_store_bytes_properties_and_relationships_survive_two_edited_saves() {
    edited_cycles(&fixture(), |p| {
        let document = text(p, "word/document.xml");
        assert!(document.contains("<w:dataBinding"), "the control keeps its store binding");
        assert!(document.contains(r#"w:storeItemID="{22222222-2222-2222-2222-222222222222}""#));
        assert!(document.contains(r#"w:xpath="/c:customer/c:name""#));
        assert_eq!(p.get("customXml/item1.xml").map(Vec::as_slice), Some(DATA.as_bytes()));
        assert_eq!(p.get("customXml/itemProps1.xml").map(Vec::as_slice), Some(PROPS.as_bytes()));
        assert!(text(p, "word/_rels/document.xml.rels").contains(r#"Target="../customXml/item1.xml""#));
        assert!(text(p, "customXml/_rels/item1.xml.rels").contains(r#"Id="properties""#));
        assert!(text(p, "customXml/_rels/item1.xml.rels").contains(r#"Target="itemProps1.xml""#));
        assert!(text(p, "[Content_Types].xml").contains("application/vnd.openxmlformats-officedocument.customXmlProperties+xml"));
    });
}

#[test]
fn package_and_document_roots_share_parts_and_keep_multiple_stores() {
    let mut p = fixture();
    p.insert(
        "_rels/.rels".into(),
        rels(&[("office", "officeDocument", "word/document.xml", false), ("data", "customXml", "customXml/item1.xml", false)]).into_bytes(),
    );
    p.insert(
        "word/_rels/document.xml.rels".into(),
        rels(&[("one", "customXml", "../customXml/item1.xml", false), ("two", "customXml", "../customXml/other.xml", false)]).into_bytes(),
    );
    p.insert("customXml/other.xml".into(), b"<other>Independent store</other>".to_vec());
    p.insert("customXml/_rels/other.xml.rels".into(), rels(&[("shared", "customXmlProps", "itemProps1.xml", false)]).into_bytes());
    // A cycle must not cause repeated parts, and an external schema stays external.
    p.insert(
        "customXml/_rels/itemProps1.xml.rels".into(),
        rels(&[("cycle", "customXml", "item1.xml", false), ("schema", "schema", "https://example.invalid/schema", true)]).into_bytes(),
    );
    edited_cycles(&p, |out| {
        assert_eq!(out.get("customXml/item1.xml").map(Vec::as_slice), Some(DATA.as_bytes()));
        assert_eq!(out.get("customXml/other.xml"), p.get("customXml/other.xml"));
        assert!(text(out, "_rels/.rels").contains(r#"Target="customXml/item1.xml""#));
        assert!(text(out, "word/_rels/document.xml.rels").contains(r#"Target="../customXml/other.xml""#));
        assert!(text(out, "customXml/_rels/itemProps1.xml.rels").contains(r#"TargetMode="External""#));
        assert!(text(out, "customXml/_rels/other.xml.rels").contains(r#"Target="itemProps1.xml""#));
    });
}

#[test]
fn absent_and_external_stores_are_not_fetched_or_written() {
    let mut p = fixture();
    p.insert(
        "word/_rels/document.xml.rels".into(),
        rels(&[
            ("missing", "customXml", "../customXml/missing.xml", false),
            ("external", "customXml", "https://example.invalid/store.xml", true),
            ("valid", "customXml", "../customXml/item1.xml", false),
        ])
        .into_bytes(),
    );
    p.insert("customXml/_rels/item1.xml.rels".into(), rels(&[("missing", "customXmlProps", "missing.xml", false)]).into_bytes());
    edited_cycles(&p, |out| {
        assert_eq!(out.get("customXml/item1.xml").map(Vec::as_slice), Some(DATA.as_bytes()));
        let roots = text(out, "word/_rels/document.xml.rels");
        assert!(!roots.contains("missing.xml"));
        assert!(!roots.contains("example.invalid"));
        assert!(!out.contains_key("customXml/_rels/item1.xml.rels"));
    });
}

#[test]
fn custom_stores_do_not_shadow_reserved_bibliography_names() {
    let mut doc = craft_docx::read(&zip(&fixture())).unwrap();
    doc.sources.push(craft_wordmodel::Source { tag: "OriginalSource".into(), title: "Original synthetic reference".into(), ..Default::default() });
    let out = unzip(&craft_docx::write(&doc).unwrap());
    assert_eq!(out.get("customXml/item1_2.xml").map(Vec::as_slice), Some(DATA.as_bytes()));
    assert_eq!(out.get("customXml/itemProps1_2.xml").map(Vec::as_slice), Some(PROPS.as_bytes()));
    assert!(text(&out, "word/_rels/document.xml.rels").contains(r#"Target="../customXml/item1_2.xml""#));
    assert!(text(&out, "customXml/_rels/item1_2.xml.rels").contains(r#"Target="itemProps1_2.xml""#));
}

#[test]
fn opaque_non_utf8_data_and_strict_relationship_types_are_preserved() {
    let mut p = fixture();
    let data: Vec<u8> =
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?><customer>Atlas Studios</customer>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(data);
    p.insert("customXml/item1.xml".into(), bytes.clone());
    let strict =
        rels(&[("strict", "customXml", "../customXml/item1.xml", false)]).replace(RT, "http://purl.oclc.org/ooxml/officeDocument/relationships/");
    p.insert("word/_rels/document.xml.rels".into(), strict.into_bytes());
    edited_cycles(&p, |out| {
        assert_eq!(out.get("customXml/item1.xml"), Some(&bytes));
        assert!(text(out, "word/_rels/document.xml.rels").contains("http://purl.oclc.org/ooxml/officeDocument/relationships/customXml"));
    });
}

#[test]
fn reserved_part_targets_are_renamed_instead_of_shadowing_or_looping() {
    let mut p = fixture();
    p.insert("word/_rels/document.xml.rels".into(), rels(&[("hostile", "customXml", "../docProps/foreign.xml", false)]).into_bytes());
    p.insert("docProps/foreign.xml".into(), DATA.as_bytes().to_vec());
    edited_cycles(&p, |out| {
        assert!(out.values().any(|b| b == DATA.as_bytes()));
        assert!(!out.contains_key("docProps/foreign.xml"));
        assert!(text(out, "word/_rels/document.xml.rels").contains(r#"Target="embeddings/part.xml""#));
        assert!(text(out, "docProps/core.xml").contains("coreProperties"));
    });
}

fn bound_pkg(doc_body: &str, item_xml: &str) -> BTreeMap<String, Vec<u8>> {
    let doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>{doc_body}</w:body></w:document>"#
    );
    let mut p = fixture();
    p.insert("word/document.xml".into(), doc.into_bytes());
    p.insert("customXml/item1.xml".into(), item_xml.as_bytes().to_vec());
    p
}

fn replace_control_text(doc: &mut craft_wordmodel::Document, idx: usize, new_text: &str) {
    let r = doc.control_ranges(StoryRef::Body).into_iter().nth(idx).unwrap();
    let start = r.content_start();
    doc.delete_range(&start, &r.end).unwrap();
    if !new_text.is_empty() {
        doc.insert_text(&start, new_text, &Default::default()).unwrap();
    }
    if let Some(c) = doc.control_mut(&r.start) {
        c.showing_placeholder = new_text.is_empty();
    }
}

#[test]
fn edited_xml_bound_plain_text_updates_store_in_docx_and_flat_opc() {
    let body = r#"<w:p><w:r><w:t>Keep me.</w:t></w:r></w:p><w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Bound sample</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let item = r#"<?xml version="1.0"?><c:customer xmlns:c="urn:original:customer"><c:name>Bound sample</c:name><c:ref>CASE-17</c:ref></c:customer>"#;
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();

    replace_control_text(&mut doc, 0, "Bound updated");

    // DOCX round trip updates customXml/item1.xml while preserving sibling nodes.
    let docx_bytes = craft_docx::write(&doc).unwrap();
    let out_parts = unzip(&docx_bytes);
    let item_out = text(&out_parts, "customXml/item1.xml");
    assert!(item_out.contains("<c:name>Bound updated</c:name>"), "got {item_out}");
    assert!(item_out.contains("<c:ref>CASE-17</c:ref>"));
    let reopened = craft_docx::read(&docx_bytes).unwrap();
    let r = &reopened.control_ranges(StoryRef::Body)[0];
    assert_eq!(reopened.control_text(r), "Bound updated");

    // Flat OPC round trip also updates customXml/item1.xml and preserves on reopen.
    let flat_bytes = craft_docx::write_flat(&doc).unwrap();
    let flat_str = String::from_utf8(flat_bytes.clone()).unwrap();
    assert!(flat_str.contains("<c:name>Bound updated</c:name>"));
    let flat_reopened = craft_docx::read_xml(&flat_bytes).unwrap();
    let r2 = &flat_reopened.control_ranges(StoryRef::Body)[0];
    assert_eq!(flat_reopened.control_text(r2), "Bound updated");
}

#[test]
fn opening_syncs_stale_or_placeholder_bound_controls_from_custom_xml() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Stale cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:showingPlcHdr/><w:dataBinding w:xpath="/c:customer/c:ref" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Type here.</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let doc = craft_docx::read(&zip(&bound_pkg(body, DATA))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    assert_eq!(doc.control_text(&ranges[0]), "Atlas Studios");
    assert!(!ranges[0].control.showing_placeholder);
    assert_eq!(doc.control_text(&ranges[1]), "CASE-17");
    assert!(!ranges[1].control.showing_placeholder);
}

#[test]
fn checkbox_dropdown_date_attribute_and_predicate_bindings_round_trip() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/root/items/item[2]/label/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Second</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/root/@code" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>A1</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/root/agree" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w14:checkbox><w14:checked w14:val="0"/><w14:checkedState w14:val="2612"/><w14:uncheckedState w14:val="2610"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:t>☐</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="4"/><w:dataBinding w:xpath="/*[local-name()='root']/*[local-name()='choice']" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:dropDownList w:lastValue="a"><w:listItem w:displayText="Alpha" w:value="a"/><w:listItem w:displayText="Beta" w:value="b"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>Alpha</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:dataBinding w:xpath="/root/when" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>2026-10-11</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let item = r#"<root code="A1"><items><item><label>First</label></item><item><label>Second</label></item></items><agree>false</agree><choice>a</choice><when/></root>"#;
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();

    // Edit each control in memory.
    replace_control_text(&mut doc, 0, "Second & <Updated>");
    replace_control_text(&mut doc, 1, "B2\"");
    let cb = doc.control_ranges(StoryRef::Body)[2].clone();
    if let craft_wordmodel::control::ControlKind::CheckBox { checked, .. } = &mut doc.control_mut(&cb.start).unwrap().kind {
        *checked = true;
    }
    replace_control_text(&mut doc, 3, "Beta");
    let dt = doc.control_ranges(StoryRef::Body)[4].clone();
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &mut doc.control_mut(&dt.start).unwrap().kind {
        *full_date = "2026-11-29T00:00:00Z".into();
    }

    let bytes = craft_docx::write(&doc).unwrap();
    let out = unzip(&bytes);
    let xml = text(&out, "customXml/item1.xml");
    assert!(xml.contains("<label>First</label>"), "{xml}");
    assert!(xml.contains("<label>Second &amp; &lt;Updated&gt;</label>"), "{xml}");
    assert!(xml.contains(r#"code="B2&quot;""#), "{xml}");
    assert!(xml.contains("<agree>true</agree>"), "{xml}");
    assert!(xml.contains("<choice>b</choice>"), "{xml}");
    assert!(xml.contains("<when>2026-11-29</when>"), "{xml}");

    // Reopen and verify all synced values survive.
    let back = craft_docx::read(&bytes).unwrap();
    let ranges = back.control_ranges(StoryRef::Body);
    assert_eq!(back.control_text(&ranges[0]), "Second & <Updated>");
    assert_eq!(back.control_text(&ranges[1]), "B2\"");
    assert!(matches!(ranges[2].control.kind, craft_wordmodel::control::ControlKind::CheckBox { checked: true, .. }));
    assert_eq!(back.control_text(&ranges[3]), "Beta");
    assert!(matches!(&ranges[4].control.kind, craft_wordmodel::control::ControlKind::Date { full_date, .. } if full_date == "2026-11-29T00:00:00Z"));
}

#[test]
fn predicate_order_attribute_quoting_comment_safety_and_ambiguous_list_values() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/root/*[1][local-name()='a']" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Unchanged1</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/root/b[local-name()='a']" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Unchanged2</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/root/c/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="4"/><w:dataBinding w:xpath="/root/@code" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:dataBinding w:xpath="/root/choice" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:dropDownList w:lastValue="b"><w:listItem w:displayText="Same" w:value="a"/><w:listItem w:displayText="Same" w:value="b"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>Same</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="6"/><w:dataBinding w:xpath="/root/when" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="dateTime"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="7"/><w:dataBinding w:xpath="/root/flag" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w14:checkbox><w14:checked w14:val="1"/><w14:checkedState w14:val="2612"/><w14:uncheckedState w14:val="2610"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:t>☐</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let item = r#"<root code='old' other = 'keep' ><b/><a>second</a><c>one<!-- keep -->two</c><choice>b</choice><when>2026-10-12T00:00:00Z</when><flag> 1 </flag></root>"#;
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    // Neither /root/*[1][local-name()='a'] nor /root/b[local-name()='a'] matched <a>.
    assert_eq!(doc.control_text(&ranges[0]), "Unchanged1");
    assert_eq!(doc.control_text(&ranges[1]), "Unchanged2");
    // Stale date text was refreshed along with full_date, and checkbox glyph refreshed to ☑.
    assert_eq!(doc.control_text(&ranges[5]), "10/12/2026");
    assert_eq!(doc.control_text(&ranges[6]), "\u{2612}");

    replace_control_text(&mut doc, 0, "Edit1");
    replace_control_text(&mut doc, 1, "Edit2");
    replace_control_text(&mut doc, 2, "Edit3");
    replace_control_text(&mut doc, 3, "new'val");

    let saved = craft_docx::write(&doc).unwrap();
    let xml = text(&unzip(&saved), "customXml/item1.xml");
    assert!(xml.contains("<a>second</a>"), "{xml}");
    assert!(xml.contains("<c>one<!-- keep -->two</c>"), "{xml}");
    assert!(xml.contains("<root code='new&apos;val' other = 'keep' >"), "{xml}");
    assert!(xml.contains("<choice>b</choice>"), "{xml}");
    assert!(xml.contains("<flag> 1 </flag>"), "{xml}");
}

#[test]
fn oversized_xpath_and_suppressed_legacy_extra_binding() {
    let long_xpath = format!("/c:customer/c:name{}[2]", " ".repeat(16_500));
    let body = format!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="{long_xpath}" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Kept</w:t></w:r></w:sdtContent></w:sdt></w:p>"#
    );
    let mut doc = craft_docx::read(&zip(&bound_pkg(&body, DATA))).unwrap();
    let r = &doc.control_ranges(StoryRef::Body)[0];
    assert!(r.control.data_binding.is_none());
    assert_eq!(doc.control_text(r), "Kept");

    // If a caller replaces data_binding while an old <w:dataBinding> remains in extra, only the typed binding is emitted.
    let ctl = doc.control_mut(&r.start.clone()).unwrap();
    ctl.extra.push(r#"<w:dataBinding w:xpath="/stale"/>"#.into());
    ctl.data_binding = Some(craft_wordmodel::control::DataBinding {
        xpath: "/c:customer/c:name".into(),
        store_item_id: "{22222222-2222-2222-2222-222222222222}".into(),
        prefix_mappings: "xmlns:c='urn:original:customer'".into(),
    });
    let doc_xml = text(&unzip(&craft_docx::write(&doc).unwrap()), "word/document.xml");
    assert!(!doc_xml.contains("/stale"), "{doc_xml}");
    assert!(doc_xml.contains("/c:customer/c:name"));
}

#[test]
fn sibling_bound_controls_and_utf16_store_sync_cleanly() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/customer/name" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/customer/name" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let mut p = bound_pkg(body, "");
    let utf16: Vec<u8> = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><customer><name>Atlas Studios</name></customer>"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(utf16);
    p.insert("customXml/item1.xml".into(), bytes);

    let mut doc = craft_docx::read(&zip(&p)).unwrap();
    // Edit only the first sibling; the unedited second sibling must not clobber the edit.
    replace_control_text(&mut doc, 0, "Updated Name");
    let saved = craft_docx::write(&doc).unwrap();
    let out = unzip(&saved);
    let raw = &out["customXml/item1.xml"];
    assert_eq!(&raw[..2], &[0xff, 0xfe]);
    let reopened = craft_docx::read(&saved).unwrap();
    let ranges = reopened.control_ranges(StoryRef::Body);
    assert_eq!(reopened.control_text(&ranges[0]), "Updated Name");
    assert_eq!(reopened.control_text(&ranges[1]), "Updated Name");
}

#[test]
fn unsupported_xpath_and_clearing_bound_control_are_safe() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="//name" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, DATA))).unwrap();
    replace_control_text(&mut doc, 0, "Ignored");
    // Clearing control 2 sets its bound element to empty string instead of leaving stale text.
    replace_control_text(&mut doc, 1, "");
    let saved = craft_docx::write(&doc).unwrap();
    let item_out = text(&unzip(&saved), "customXml/item1.xml");
    assert!(item_out.contains("<c:name></c:name>"), "{item_out}");
    assert!(item_out.contains("<c:ref>CASE-17</c:ref>"));
}

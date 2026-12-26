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
    let mut input = fixture();
    let types = text(&input, "[Content_Types].xml").replace(
        "</Types>",
        r#"<Override PartName="/customXml/item1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXml+xml"/></Types>"#,
    );
    input.insert("[Content_Types].xml".into(), types.into_bytes());
    let mut doc = craft_docx::read(&zip(&input)).unwrap();
    doc.sources.push(craft_wordmodel::Source { tag: "OriginalSource".into(), title: "Original synthetic reference".into(), ..Default::default() });
    for _ in 0..2 {
        let bytes = craft_docx::write(&doc).unwrap();
        let out = unzip(&bytes);
        assert_eq!(out.get("customXml/item1_2.xml").map(Vec::as_slice), Some(DATA.as_bytes()));
        assert_eq!(out.get("customXml/itemProps1_2.xml").map(Vec::as_slice), Some(PROPS.as_bytes()));
        assert!(text(&out, "word/_rels/document.xml.rels").contains(r#"Target="../customXml/item1_2.xml""#));
        assert!(text(&out, "customXml/_rels/item1_2.xml.rels").contains(r#"Target="itemProps1_2.xml""#));
        assert!(text(&out, "word/document.xml").contains(r#"w:storeItemID="{22222222-2222-2222-2222-222222222222}""#));
        let types = text(&out, "[Content_Types].xml");
        assert!(!types.contains(r#"PartName="/customXml/item1.xml""#), "{types}");
        assert!(
            types.contains(r#"PartName="/customXml/item1_2.xml" ContentType="application/vnd.openxmlformats-officedocument.customXml+xml""#),
            "{types}"
        );
        doc = craft_docx::read(&bytes).unwrap();
        assert_eq!(doc.sources.len(), 1);
        assert_eq!(doc.sources[0].tag, "OriginalSource");
    }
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
    let dt_ctl = doc.control_mut(&dt.start).unwrap();
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &mut dt_ctl.kind {
        *full_date = "2026-11-29T00:00:00Z".into();
    }
    dt_ctl.showing_placeholder = false;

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

    // If a caller replaces data_binding while an old <w:dataBinding\n...> remains in extra, only the typed binding is emitted.
    let ctl = doc.control_mut(&r.start.clone()).unwrap();
    ctl.extra.push("<w:dataBinding\nw:xpath=\"/stale\"/>".into());
    ctl.data_binding = Some(craft_wordmodel::control::DataBinding {
        xpath: "/c:customer/c:name".into(),
        store_item_id: "{22222222-2222-2222-2222-222222222222}".into(),
        prefix_mappings: "xmlns:c='urn:original:customer'".into(),
    });
    let doc_xml = text(&unzip(&craft_docx::write(&doc).unwrap()), "word/document.xml");
    let tree = craft_xml::parse(doc_xml.as_bytes()).unwrap();
    let sdt_pr = tree.children("w:body").next().and_then(|b| b.child("w:p")).and_then(|p| p.child("w:sdt")).and_then(|s| s.child("w:sdtPr")).unwrap();
    let bindings: Vec<_> = sdt_pr.children("w:dataBinding").collect();
    assert_eq!(bindings.len(), 1, "{doc_xml}");
    assert_eq!(bindings[0].attr("w:xpath"), Some("/c:customer/c:name"));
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
fn unsupported_xpath_keeps_store_untouched_and_clearing_works() {
    let body_unsupported = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="//name" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let unnamespaced = "<root><name>Original</name></root>";
    let mut doc_unsupported = craft_docx::read(&zip(&bound_pkg(body_unsupported, unnamespaced))).unwrap();
    assert_eq!(doc_unsupported.control_text(&doc_unsupported.control_ranges(StoryRef::Body)[0]), "Old");
    replace_control_text(&mut doc_unsupported, 0, "Ignored");
    let saved_unsupported = craft_docx::write(&doc_unsupported).unwrap();
    assert_eq!(unzip(&saved_unsupported)["customXml/item1.xml"], unnamespaced.as_bytes());

    let body_clear = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let mut doc_clear = craft_docx::read(&zip(&bound_pkg(body_clear, DATA))).unwrap();
    replace_control_text(&mut doc_clear, 0, "");
    let saved_clear = craft_docx::write(&doc_clear).unwrap();
    let item_out = text(&unzip(&saved_clear), "customXml/item1.xml");
    assert!(item_out.contains("<c:name></c:name>"), "{item_out}");
    assert!(item_out.contains("<c:ref>CASE-17</c:ref>"));
}

#[test]
fn terminal_nodes_attr_whitespace_and_element_comment_preservation() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/root/a/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/root/b/@k" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>CachedAttr</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/root/c" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let item = r#"<root><a/><a></a><a>second</a><b other="1"/><b k="v1"/><c>old<!-- keep --></c></root>"#;
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    assert_eq!(doc.control_text(&ranges[0]), "second");
    assert_eq!(doc.control_text(&ranges[1]), "v1");

    replace_control_text(&mut doc, 0, "updated");
    replace_control_text(&mut doc, 1, "A\tB\nC");
    replace_control_text(&mut doc, 2, "clobber");
    let saved = craft_docx::write(&doc).unwrap();
    let xml = text(&unzip(&saved), "customXml/item1.xml");
    assert!(xml.contains("<a/><a></a><a>updated</a>"), "{xml}");
    assert!(xml.contains(r#"<b other="1"/><b k="A&#9;B&#10;C"/>"#), "{xml}");
    assert!(xml.contains("<c>old<!-- keep --></c>"), "{xml}");

    let reopened = craft_docx::read(&saved).unwrap();
    let rr = reopened.control_ranges(StoryRef::Body);
    assert_eq!(reopened.control_text(&rr[1]), "A\tB\nC");
}

#[test]
fn overflow_unresolved_ref_excess_prefix_map_and_projection_baselines() {
    let over_prefixes: String = (0..256).map(|n| format!("xmlns:p{n}='urn:dummy:{n}'")).collect::<Vec<_>>().join(" ") + " xmlns:p='urn:wanted'";
    let big = "x".repeat(1024 * 1024);
    let body = format!(
        concat!(
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/p:target" w:prefixMappings="{over_prefixes}" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Safe</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/r/big" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Keep</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/r/shared" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="4"/><w:dataBinding w:xpath="/r/shared" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:dataBinding w:xpath="/r/flag" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w14:checkbox><w14:checked w14:val="0"/><w14:checkedState w14:val="2612"/><w14:uncheckedState w14:val="2610"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:t>☐</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        ),
        over_prefixes = over_prefixes
    );
    let item = format!(r#"<r xmlns:p="urn:other"><p:target>Wrong</p:target><big>{big}&unknown;</big><shared>A&#127;</shared><flag>yes</flag></r>"#);
    let mut doc = craft_docx::read(&zip(&bound_pkg(&body, &item))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    assert_eq!(doc.control_text(&ranges[0]), "Safe");
    assert_eq!(doc.control_text(&ranges[1]), "Keep");
    assert_eq!(doc.control_text(&ranges[2]), "A");
    assert_eq!(doc.control_text(&ranges[3]), "A");

    // Save with no edits preserves A&#127; and <flag>yes</flag> untouched.
    let unedited_xml = text(&unzip(&craft_docx::write(&doc).unwrap()), "customXml/item1.xml");
    assert!(unedited_xml.contains("<shared>A&#127;</shared>"), "{unedited_xml}");
    assert!(unedited_xml.contains("<flag>yes</flag>"));

    // Edit only the first shared sibling; untouched sibling must not overwrite with A,
    // and oversized/prefix-overflow controls cannot write back.
    replace_control_text(&mut doc, 0, "OverwriteWrong");
    replace_control_text(&mut doc, 1, "Short");
    replace_control_text(&mut doc, 2, "B");
    let edited_xml = text(&unzip(&craft_docx::write(&doc).unwrap()), "customXml/item1.xml");
    assert!(edited_xml.contains("<p:target>Wrong</p:target>"));
    assert!(edited_xml.contains("&unknown;"));
    assert!(edited_xml.contains("<shared>B</shared>"), "{edited_xml}");
    assert!(edited_xml.contains("<flag>yes</flag>"));
}

#[test]
fn dropdown_value_precedence_and_date_locale_validation() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/root/choice" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:dropDownList w:lastValue="a"><w:listItem w:displayText="b" w:value="a"/><w:listItem w:displayText="Beta" w:value="b"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>b</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/root/frDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="d MMMM yyyy"/><w:lid w:val="fr-FR"/><w:storeMappedDataAs w:val="dateTime"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>11 octobre 2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/root/jaDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="d MMMM yyyy"/><w:lid w:val="ja-JP"/><w:storeMappedDataAs w:val="dateTime"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>2026年10月11日</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="4"/><w:dataBinding w:xpath="/root/badDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:dataBinding w:xpath="/root/tzDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="6"/><w:dataBinding w:xpath="/root/staleText" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-12T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="dateTime"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let item = concat!(
        "<root>",
        "<choice>b</choice>",
        "<frDate>2026-10-12T00:00:00Z</frDate>",
        "<jaDate>2026-10-12T00:00:00Z</jaDate>",
        "<badDate>not-a-date</badDate>",
        "<tzDate>2026-10-12+02:00</tzDate>",
        "<staleText>2026-10-12T00:00:00Z</staleText>",
        "</root>"
    );
    let doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    assert_eq!(doc.control_text(&ranges[0]), "Beta");
    assert_eq!(doc.control_text(&ranges[1]), "12 octobre 2026");
    // Unsupported locale for month names must not overwrite cached text with English.
    assert_eq!(doc.control_text(&ranges[2]), "2026年10月11日");
    // Invalid stored date must preserve existing metadata and cached display.
    assert_eq!(doc.control_text(&ranges[3]), "10/11/2026");
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &ranges[3].control.kind {
        assert_eq!(full_date, "2026-10-11T00:00:00Z");
    } else {
        panic!("expected date control");
    }
    // Offset date becomes a valid dateTime with time component, and stale display when fullDate matched refreshes.
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &ranges[4].control.kind {
        assert_eq!(full_date, "2026-10-12T00:00:00+02:00");
    }
    assert_eq!(doc.control_text(&ranges[5]), "10/12/2026");

    let saved = craft_docx::write(&doc).unwrap();
    assert_eq!(unzip(&saved)["customXml/item1.xml"], item.as_bytes());
}

#[test]
fn unemitted_deleted_footnote_control_does_not_write_shared_store() {
    let body = r#"<w:p><w:r><w:t>Ref</w:t><w:footnoteReference w:id="1"/></w:r></w:p><w:p><w:sdt><w:sdtPr><w:id w:val="10"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let footnotes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:sdt><w:sdtPr><w:id w:val="20"/><w:dataBinding w:xpath="/c:customer/c:name" w:prefixMappings="xmlns:c='urn:original:customer'" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Atlas Studios</w:t></w:r></w:sdtContent></w:sdt></w:p></w:footnote></w:footnotes>"#;
    let mut pkg = bound_pkg(body, DATA);
    pkg.insert(
        "word/_rels/document.xml.rels".into(),
        rels(&[("data", "customXml", "../customXml/item1.xml", false), ("fn", "footnotes", "footnotes.xml", false)]).into_bytes(),
    );
    pkg.insert("word/footnotes.xml".into(), footnotes.as_bytes().to_vec());
    let mut types = String::from_utf8(pkg["[Content_Types].xml"].clone()).unwrap();
    types = types.replace(
        "</Types>",
        r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
    );
    pkg.insert("[Content_Types].xml".into(), types.into_bytes());

    let mut doc = craft_docx::read(&zip(&pkg)).unwrap();
    let fn_id = *doc.parts.iter().find(|(_, p)| p.kind == craft_wordmodel::PartKind::Footnote).unwrap().0;
    let fn_range = doc.control_ranges(StoryRef::Part(fn_id)).into_iter().next().unwrap();
    let fn_start = fn_range.content_start();
    doc.delete_range(&fn_start, &fn_range.end).unwrap();
    doc.insert_text(&fn_start, "ZombieNoteEdit", &Default::default()).unwrap();

    // Remove the only reference from body while leaving the orphaned footnote Part in doc.parts.
    doc.delete_range(
        &craft_wordmodel::Pos { story: StoryRef::Body, path: Path(vec![0]), off: 3 },
        &craft_wordmodel::Pos { story: StoryRef::Body, path: Path(vec![0]), off: 3 + craft_wordmodel::para::OBJ.len_utf8() },
    )
    .unwrap();

    let saved = craft_docx::write(&doc).unwrap();
    let reopened = craft_docx::read(&saved).unwrap();
    let body_ctl = &reopened.control_ranges(StoryRef::Body)[0];
    assert_eq!(reopened.control_text(body_ctl), "Atlas Studios");
}

#[test]
fn undecodable_attr_empty_cdata_tz_validation_and_empty_date_policy() {
    let body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/a/@k" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>CachedAttr</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/r/b/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>CachedB</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="3"/><w:dataBinding w:xpath="/r/badTz" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="dateTime"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="4"/><w:dataBinding w:xpath="/r/labelChoice" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:dropDownList w:lastValue="a"><w:listItem w:displayText="Alpha" w:value="a"/><w:listItem w:displayText="Beta" w:value="b"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>Old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:dataBinding w:xpath="/r/emptyDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="6"/><w:dataBinding w:xpath="/r/clearDate" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>10/11/2026</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let item = concat!(
        r#"<!DOCTYPE r [<!ENTITY local "ok">]>"#,
        r#"<r>"#,
        r#"<a k="&local;"/><a k="second"/>"#,
        r#"<b><![CDATA[]]></b><b>secondB</b>"#,
        r#"<badTz>2026-10-12T00:00:00++1:00</badTz>"#,
        r#"<labelChoice>Alpha</labelChoice>"#,
        r#"<emptyDate/>"#,
        r#"<clearDate>2026-10-11</clearDate>"#,
        r#"</r>"#,
    );
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, item))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    // Undecodable &local; on first <a> stops lookup without falling through to second <a>.
    assert_eq!(doc.control_text(&ranges[0]), "CachedAttr");
    // Empty CDATA does not count as a text() node, so <b>secondB</b> is selected.
    assert_eq!(doc.control_text(&ranges[1]), "secondB");
    // Signed offset `++1:00` is rejected and cached date preserved.
    assert_eq!(doc.control_text(&ranges[2]), "10/11/2026");
    // DropDown matched by display text displays Alpha; untouched save keeps Alpha in store.
    assert_eq!(doc.control_text(&ranges[3]), "Alpha");
    // Empty date store clears cached full_date and sets showing_placeholder on import.
    assert!(ranges[4].control.showing_placeholder);
    assert!(matches!(&ranges[4].control.kind, craft_wordmodel::control::ControlKind::Date { full_date, .. } if full_date.is_empty()));

    // Unedited save leaves the store untouched (no Alpha->a rewrite, no emptyDate repopulation, no <a k="second"/> touch).
    let untouched_saved = craft_docx::write(&doc).unwrap();
    assert_eq!(text(&unzip(&untouched_saved), "customXml/item1.xml"), item);

    // Edit: update /r/b/text(), pick Beta in dropdown, pick date on emptyDate, clear clearDate.
    replace_control_text(&mut doc, 1, "editedB");
    replace_control_text(&mut doc, 3, "Beta");
    let empty_start = ranges[4].start.clone();
    let empty_ctl = doc.control_mut(&empty_start).unwrap();
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &mut empty_ctl.kind {
        *full_date = "2026-12-01T00:00:00Z".into();
    }
    empty_ctl.showing_placeholder = false;
    replace_control_text(&mut doc, 5, "");
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &mut doc.control_mut(&ranges[5].start.clone()).unwrap().kind {
        full_date.clear();
    }

    let edited_saved = craft_docx::write(&doc).unwrap();
    let out_xml = text(&unzip(&edited_saved), "customXml/item1.xml");
    assert!(out_xml.contains(r#"<a k="&local;"/><a k="second"/>"#), "{out_xml}");
    assert!(out_xml.contains("<b><![CDATA[]]></b><b>editedB</b>"), "{out_xml}");
    assert!(out_xml.contains("<badTz>2026-10-12T00:00:00++1:00</badTz>"), "{out_xml}");
    assert!(out_xml.contains("<labelChoice>b</labelChoice>"), "{out_xml}");
    assert!(out_xml.contains("<emptyDate>2026-12-01</emptyDate>"), "{out_xml}");
    assert!(out_xml.contains("<clearDate></clearDate>"), "{out_xml}");
}

#[test]
fn text_clear_redirect_prevention_and_same_node_conflict_isolation() {
    // Clearing /r/a/text() when a sibling <a> exists must not redirect reopened binding to the sibling.
    let redirect_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/a/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>first</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let items_xml = r#"<r><a>first</a><a>second</a></r>"#;
    let mut doc1 = craft_docx::read(&zip(&bound_pkg(redirect_body, items_xml))).unwrap();
    replace_control_text(&mut doc1, 0, "");
    let saved1 = craft_docx::write(&doc1).unwrap();
    assert_eq!(text(&unzip(&saved1), "customXml/item1.xml"), items_xml);

    // Two controls selecting the same original node with conflicting edits must not fall through to sibling <a>second</a>.
    let conflict_body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/a[1]/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>first</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/r/a/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>first</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let mut doc2 = craft_docx::read(&zip(&bound_pkg(conflict_body, items_xml))).unwrap();
    replace_control_text(&mut doc2, 0, "");
    replace_control_text(&mut doc2, 1, "NEW");
    let saved2 = craft_docx::write(&doc2).unwrap();
    assert_eq!(text(&unzip(&saved2), "customXml/item1.xml"), items_xml);

    // Non-conflicting multi-control edits (element clear on [1] + edit on [2]) resolve against original XML and apply together.
    let parallel_body = concat!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/a[1]" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>first</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:dataBinding w:xpath="/r/a[2]/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>second</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    );
    let mut doc3 = craft_docx::read(&zip(&bound_pkg(parallel_body, items_xml))).unwrap();
    replace_control_text(&mut doc3, 0, "");
    replace_control_text(&mut doc3, 1, "NEW2");
    let saved3 = craft_docx::write(&doc3).unwrap();
    assert_eq!(text(&unzip(&saved3), "customXml/item1.xml"), "<r><a></a><a>NEW2</a></r>");

    // Clearing a sole /r/a/text() node must not leave <a></a> unwritable on reopen.
    let sole_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/a/text()" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>first</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let sole_xml = r#"<r><a>first</a></r>"#;
    let mut doc4 = craft_docx::read(&zip(&bound_pkg(sole_body, sole_xml))).unwrap();
    replace_control_text(&mut doc4, 0, "");
    let saved4 = craft_docx::write(&doc4).unwrap();
    assert_eq!(text(&unzip(&saved4), "customXml/item1.xml"), sole_xml);

    // Date control with empty fullDate and non-ISO display text must not write display text into xsd:date store.
    let date_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:showingPlcHdr/><w:dataBinding w:xpath="/r/when" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>Pick a date</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let empty_date_xml = r#"<r><when/></r>"#;
    let mut doc5 = craft_docx::read(&zip(&bound_pkg(date_body, empty_date_xml))).unwrap();
    let r5 = doc5.control_ranges(StoryRef::Body)[0].clone();
    doc5.control_mut(&r5.start).unwrap().showing_placeholder = false;
    replace_control_text(&mut doc5, 0, "11/29/2026");
    let saved5 = craft_docx::write(&doc5).unwrap();
    assert_eq!(text(&unzip(&saved5), "customXml/item1.xml"), empty_date_xml);
}

#[test]
fn date_control_preserves_timezone_on_writeback() {
    let date_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:showingPlcHdr/><w:dataBinding w:xpath="/r/when" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>Pick a date</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;

    // 1. Empty xsd:date store receives a timezone-qualified date when full_date is empty.
    let empty_xml = r#"<r><when/></r>"#;
    let mut doc1 = craft_docx::read(&zip(&bound_pkg(date_body, empty_xml))).unwrap();
    let r1 = doc1.control_ranges(StoryRef::Body)[0].clone();
    doc1.control_mut(&r1.start).unwrap().showing_placeholder = false;
    replace_control_text(&mut doc1, 0, " 2026-11-29+02:00 ");
    let saved1 = craft_docx::write(&doc1).unwrap();
    assert_eq!(text(&unzip(&saved1), "customXml/item1.xml"), "<r><when>2026-11-29+02:00</when></r>");

    // 2. Existing timezone-free xsd:date store receives a timezone-only edit when full_date is empty.
    let no_tz_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/when" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:date><w:storeMappedDataAs w:val="date"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>2026-11-29</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let no_tz_xml = r#"<r><when>2026-11-29</when></r>"#;
    let mut doc2 = craft_docx::read(&zip(&bound_pkg(no_tz_body, no_tz_xml))).unwrap();
    let r2 = doc2.control_ranges(StoryRef::Body)[0].clone();
    if let craft_wordmodel::control::ControlKind::Date { full_date, .. } = &mut doc2.control_mut(&r2.start).unwrap().kind {
        full_date.clear();
    }
    replace_control_text(&mut doc2, 0, "2026-11-29+02:00");
    let saved2 = craft_docx::write(&doc2).unwrap();
    assert_eq!(text(&unzip(&saved2), "customXml/item1.xml"), "<r><when>2026-11-29+02:00</when></r>");

    // 3. Timezone-free dates remain supported.
    let mut doc3 = craft_docx::read(&zip(&bound_pkg(date_body, empty_xml))).unwrap();
    let r3 = doc3.control_ranges(StoryRef::Body)[0].clone();
    doc3.control_mut(&r3.start).unwrap().showing_placeholder = false;
    replace_control_text(&mut doc3, 0, "2026-11-29");
    let saved3 = craft_docx::write(&doc3).unwrap();
    assert_eq!(text(&unzip(&saved3), "customXml/item1.xml"), "<r><when>2026-11-29</when></r>");
}

#[test]
fn tracked_revisions_are_preserved_on_read_and_excluded_on_writeback() {
    // 1. Read: a bound control holding tracked w:del + w:ins must not be wiped on open.
    let body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/title" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t xml:space="preserve">Bound </w:t></w:r><w:del w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>sample</w:delText></w:r></w:del><w:ins w:id="2" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:t>updated</w:t></w:r></w:ins></w:sdtContent></w:sdt></w:p>"#;
    let xml = r#"<r><title>Bound updated</title></r>"#;
    let doc = craft_docx::read(&zip(&bound_pkg(body, xml))).unwrap();
    let ranges = doc.control_ranges(StoryRef::Body);
    assert_eq!(ranges.len(), 1);
    let p = doc.para(StoryRef::Body, &ranges[0].start.path).unwrap();
    assert!(p.runs.iter().any(|r| r.props.del.is_some()), "deleted run must be preserved on read");
    assert!(p.runs.iter().any(|r| r.props.ins.is_some()), "inserted run must be preserved on read");

    // 2. Write: saving must write only visible text (skipping del runs), not "Bound sampleupdated".
    let saved = craft_docx::write(&doc).unwrap();
    assert_eq!(text(&unzip(&saved), "customXml/item1.xml"), xml);

    // 3. The store changed elsewhere and the control (holding tracked changes, so not refreshed
    // on open) was not edited: saving keeps the store's newer value.
    let xml_newer = r#"<r><title>Newer value</title></r>"#;
    let mut doc_unedited = craft_docx::read(&zip(&bound_pkg(body, xml_newer))).unwrap();
    doc_unedited.para_mut(StoryRef::Body, &Path::top(0)).unwrap().insert_text(0, "Unrelated edit. ", &Default::default()).unwrap();
    let saved_unedited = craft_docx::write(&doc_unedited).unwrap();
    assert_eq!(text(&unzip(&saved_unedited), "customXml/item1.xml"), xml_newer);
}

#[test]
fn many_controls_bound_to_one_large_value_stay_within_the_inserted_text_cap() {
    // One ~900 KiB node bound to many empty controls must not be copied into each of them.
    let value = "x".repeat(900 * 1024);
    let n = 16;
    let body: String = (0..n)
        .map(|i| {
            format!(
                r#"<w:p><w:sdt><w:sdtPr><w:id w:val="{id}"/><w:dataBinding w:xpath="/r/big" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
                id = i + 1
            )
        })
        .collect();
    let xml = format!("<r><big>{value}</big></r>");
    let doc = craft_docx::read(&zip(&bound_pkg(&body, &xml))).unwrap();
    let texts: Vec<String> = doc.control_ranges(StoryRef::Body).iter().map(|r| doc.control_text(r)).collect();
    assert_eq!(texts.len(), n);
    let total: usize = texts.iter().map(String::len).sum();
    assert!(total < n * value.len(), "inserted text is capped across controls, got {total} bytes");
    assert!(texts.contains(&value), "controls are refreshed while the budget lasts");
    assert!(texts.iter().any(|t| t == "cached"), "controls past the budget keep their cached text");
    assert!(texts.iter().all(|t| t == "cached" || *t == value), "a control gets the whole value or none of it");
}

#[test]
fn edit_around_a_comment_or_bookmark_marker_is_written_to_the_store() {
    let body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/title" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:bookmarkStart w:id="7" w:name="mark"/><w:r><w:t>old</w:t></w:r><w:bookmarkEnd w:id="7"/></w:sdtContent></w:sdt></w:p>"#;
    let xml = r#"<r><title>old</title></r>"#;
    let mut doc = craft_docx::read(&zip(&bound_pkg(body, xml))).unwrap();
    let r = doc.control_ranges(StoryRef::Body)[0].clone();
    let end = r.end.clone();
    // Type after the existing text, inside the control, keeping the bookmark markers.
    let at = craft_wordmodel::Pos { off: end.off - craft_wordmodel::para::OBJ.len_utf8(), ..end };
    doc.insert_text(&at, " new", &Default::default()).unwrap();
    let saved = craft_docx::write(&doc).unwrap();
    assert_eq!(text(&unzip(&saved), "customXml/item1.xml"), "<r><title>old new</title></r>");
}

#[test]
fn review_hardening_richtext_prefix_predicates_and_latin1() {
    // 1. RichText with w:dataBinding is skipped on read and write.
    let rt_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/rt" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/></w:sdtPr><w:sdtContent><w:r><w:t>cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let rt_xml = r#"<r><rt>&lt;w:document/&gt;</rt></r>"#;
    let doc_rt = craft_docx::read(&zip(&bound_pkg(rt_body, rt_xml))).unwrap();
    let r_rt = &doc_rt.control_ranges(StoryRef::Body)[0];
    assert_eq!(doc_rt.control_text(r_rt), "cached");
    let saved_rt = craft_docx::write(&doc_rt).unwrap();
    assert_eq!(text(&unzip(&saved_rt), "customXml/item1.xml"), rt_xml);

    // 2. Missing prefix in w:prefixMappings does not fall back to the store's xmlns declarations.
    let ns_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/n:r/n:v" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let ns_xml = r#"<n:r xmlns:n="urn:example:ns"><n:v>from-store</n:v></n:r>"#;
    let doc_ns = craft_docx::read(&zip(&bound_pkg(ns_body, ns_xml))).unwrap();
    assert_eq!(doc_ns.control_text(&doc_ns.control_ranges(StoryRef::Body)[0]), "cached");

    // 3. Over-long predicate chain (> 16 predicates on a step) is rejected cleanly.
    let preds = "[local-name()='v']".repeat(17);
    let pred_body = format!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/v{preds}" w:storeItemID="{{22222222-2222-2222-2222-222222222222}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>cached</w:t></w:r></w:sdtContent></w:sdt></w:p>"#
    );
    let doc_pred = craft_docx::read(&zip(&bound_pkg(&pred_body, r#"<r><v>store</v></r>"#))).unwrap();
    assert_eq!(doc_pred.control_text(&doc_pred.control_ranges(StoryRef::Body)[0]), "cached");

    // 4. ISO-8859-1 declared encoding preserves Latin-1 bytes on writeback.
    let l1_body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="1"/><w:dataBinding w:xpath="/r/name" w:storeItemID="{22222222-2222-2222-2222-222222222222}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>old</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let mut pkg = bound_pkg(l1_body, "");
    pkg.insert("customXml/item1.xml".to_string(), b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><r><name>old</name></r>".to_vec());
    let mut doc_l1 = craft_docx::read(&zip(&pkg)).unwrap();
    replace_control_text(&mut doc_l1, 0, "café");
    let saved_l1 = craft_docx::write(&doc_l1).unwrap();
    let files = unzip(&saved_l1);
    let out_bytes = files.get("customXml/item1.xml").unwrap().clone();
    assert_eq!(out_bytes, b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><r><name>caf\xe9</name></r>");
}

const STORE: &str = r#"w:storeItemID="{22222222-2222-2222-2222-222222222222}""#;

/// A bound control; `content` is what goes inside `w:sdtContent`.
fn bound_control(xpath: &str, kind: &str, content: &str) -> String {
    format!(r#"<w:p><w:sdt><w:sdtPr><w:dataBinding w:xpath="{xpath}" {STORE}/>{kind}</w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt></w:p>"#)
}

fn run_text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

/// Bookmark markers around the text: a control holding them is not refreshed on open.
fn marked_text(text: &str) -> String {
    format!(r#"<w:bookmarkStart w:id="7" w:name="mark"/>{}<w:bookmarkEnd w:id="7"/>"#, run_text(text))
}

const CHECKBOX: &str =
    r#"<w14:checkbox><w14:checked w14:val="0"/><w14:checkedState w14:val="2612"/><w14:uncheckedState w14:val="2610"/></w14:checkbox>"#;

fn typed_date(store_as: &str) -> String {
    format!(r#"<w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="M/d/yyyy"/><w:storeMappedDataAs w:val="{store_as}"/></w:date>"#)
}

const LIST: &str = r#"<w:dropDownList w:lastValue="a"><w:listItem w:displayText="Alpha entry" w:value="a"/><w:listItem w:displayText="Gamma entry" w:value="g"/></w:dropDownList>"#;

fn saved_after_unrelated_edit(mut doc: craft_wordmodel::Document) -> String {
    doc.para_mut(StoryRef::Body, &Path::top(0)).unwrap().insert_text(0, "Unrelated edit. ", &Default::default()).unwrap();
    text(&unzip(&craft_docx::write(&doc).unwrap()), "customXml/item1.xml")
}

#[test]
fn switching_between_entries_with_the_same_label_updates_the_store() {
    use craft_wordmodel::control::ControlKind;
    let list = r#"<w:dropDownList w:lastValue="b"><w:listItem w:displayText="Same" w:value="a"/><w:listItem w:displayText="Same" w:value="b"/></w:dropDownList>"#;
    let body = bound_control("/root/choice", list, &run_text("Same"));
    let mut doc = craft_docx::read(&zip(&bound_pkg(&body, "<root><choice>b</choice></root>"))).unwrap();
    for chosen in ["a", "b"] {
        let start = doc.control_ranges(StoryRef::Body)[0].start.clone();
        if let ControlKind::DropDown { last_value, .. } = &mut doc.control_mut(&start).unwrap().kind {
            *last_value = chosen.into();
        }
        let saved = craft_docx::write(&doc).unwrap();
        assert_eq!(text(&unzip(&saved), "customXml/item1.xml"), format!("<root><choice>{chosen}</choice></root>"));
        doc = craft_docx::read(&saved).unwrap();
        let r = &doc.control_ranges(StoryRef::Body)[0];
        assert!(matches!(&r.control.kind, ControlKind::DropDown { last_value, .. } if last_value == chosen));
        assert_eq!(doc.control_text(r), "Same");
    }
}

#[test]
fn stale_checkbox_left_unrefreshed_is_not_written_over_the_store() {
    let body = bound_control("/root/agree", CHECKBOX, &marked_text("\u{2610}"));
    let xml = "<root><agree>true</agree></root>";
    let doc = craft_docx::read(&zip(&bound_pkg(&body, xml))).unwrap();
    assert_eq!(doc.control_text(&doc.control_ranges(StoryRef::Body)[0]), "\u{2610}", "the refresh is skipped");
    assert_eq!(saved_after_unrelated_edit(doc), xml);
}

#[test]
fn stale_typed_date_left_unrefreshed_is_not_written_over_the_store() {
    for (store_as, stored) in [("date", "2026-10-12"), ("dateTime", "2026-10-12T00:00:00Z")] {
        let body = bound_control("/root/when", &typed_date(store_as), &marked_text("10/11/2026"));
        let xml = format!("<root><when>{stored}</when></root>");
        let doc = craft_docx::read(&zip(&bound_pkg(&body, &xml))).unwrap();
        assert_eq!(doc.control_text(&doc.control_ranges(StoryRef::Body)[0]), "10/11/2026", "the refresh is skipped");
        assert_eq!(saved_after_unrelated_edit(doc), xml);
    }
}

/// The control's stored value and text are still the cached ones.
fn assert_not_refreshed(doc: &craft_wordmodel::Document, shown: &str) {
    use craft_wordmodel::control::ControlKind;
    let r = &doc.control_ranges(StoryRef::Body)[0];
    assert_eq!(doc.control_text(r), shown);
    match &r.control.kind {
        ControlKind::DropDown { last_value, .. } => assert_eq!(last_value, "a"),
        ControlKind::Date { full_date, .. } => assert_eq!(full_date, "2026-10-11T00:00:00Z"),
        other => panic!("unexpected control {other:?}"),
    }
}

#[test]
fn metadata_is_kept_when_the_text_replacement_cannot_run() {
    for (kind, shown, stored) in [(LIST.to_string(), "Alpha entry", "g"), (typed_date("date"), "10/11/2026", "2026-10-12")] {
        let body = bound_control("/root/v", &kind, &marked_text(shown));
        let xml = format!("<root><v>{stored}</v></root>");
        let doc = craft_docx::read(&zip(&bound_pkg(&body, &xml))).unwrap();
        assert_not_refreshed(&doc, shown);
        assert_eq!(saved_after_unrelated_edit(doc), xml);
    }
}

#[test]
fn metadata_is_kept_when_the_text_replacement_hits_the_insertion_cap() {
    // Controls are refreshed last to first: eight large ones leave 8 bytes of the 8 MiB cap,
    // too few for either replacement in the first control.
    let big = "x".repeat(1024 * 1024 - 1);
    let filler = bound_control("/root/big", "<w:text/>", &run_text("cached")).repeat(8);
    for (kind, shown, stored) in [(LIST.to_string(), "Alpha entry", "g"), (typed_date("date"), "10/11/2026", "2026-10-12")] {
        let body = bound_control("/root/v", &kind, &run_text(shown)) + &filler;
        let xml = format!("<root><v>{stored}</v><big>{big}</big></root>");
        let doc = craft_docx::read(&zip(&bound_pkg(&body, &xml))).unwrap();
        assert_eq!(doc.control_text(&doc.control_ranges(StoryRef::Body)[1]), big, "the large controls are refreshed");
        assert_not_refreshed(&doc, shown);
        assert!(saved_after_unrelated_edit(doc) == xml, "the store is unchanged");
    }
}

/// The model saved as JSON and loaded again, as an app's native format does.
fn reload(doc: &craft_wordmodel::Document) -> craft_wordmodel::Document {
    serde_json::from_str(&serde_json::to_string(doc).unwrap()).unwrap()
}

#[test]
fn stale_values_are_not_written_over_the_store_after_the_model_is_reloaded() {
    for (kind, shown, stored) in
        [(CHECKBOX.to_string(), "\u{2610}", "true"), (typed_date("date"), "10/11/2026", "2026-10-12"), (LIST.to_string(), "Alpha entry", "g")]
    {
        let body = bound_control("/root/v", &kind, &marked_text(shown));
        let xml = format!("<root><v>{stored}</v></root>");
        let doc = craft_docx::read(&zip(&bound_pkg(&body, &xml))).unwrap();
        assert_eq!(saved_after_unrelated_edit(reload(&doc)), xml);
    }
}

#[test]
fn an_edit_made_after_the_model_is_reloaded_is_written() {
    use craft_wordmodel::control::ControlKind;
    let body = bound_control("/root/agree", CHECKBOX, &marked_text("\u{2610}"));
    let doc = craft_docx::read(&zip(&bound_pkg(&body, "<root><agree>false</agree></root>"))).unwrap();
    let mut doc = reload(&doc);
    let start = doc.control_ranges(StoryRef::Body)[0].start.clone();
    if let ControlKind::CheckBox { checked, .. } = &mut doc.control_mut(&start).unwrap().kind {
        *checked = true;
    }
    assert_eq!(saved_after_unrelated_edit(doc), "<root><agree>true</agree></root>");
}

#[test]
fn date_that_cannot_be_displayed_keeps_its_full_date_and_leaves_the_store_alone() {
    use craft_wordmodel::control::ControlKind;
    let kind = r#"<w:date w:fullDate="2026-10-11T00:00:00Z"><w:dateFormat w:val="d MMMM yyyy"/><w:lid w:val="ja-JP"/><w:storeMappedDataAs w:val="date"/></w:date>"#;
    let body = bound_control("/root/when", kind, &run_text("11 X 2026"));
    let xml = "<root><when>2026-10-12</when></root>";
    let doc = craft_docx::read(&zip(&bound_pkg(&body, xml))).unwrap();
    let r = &doc.control_ranges(StoryRef::Body)[0];
    assert_eq!(doc.control_text(r), "11 X 2026");
    assert!(matches!(&r.control.kind, ControlKind::Date { full_date, .. } if full_date == "2026-10-11T00:00:00Z"));
    assert_eq!(saved_after_unrelated_edit(doc), xml);
}

#[test]
fn a_rebound_control_writes_its_value_to_the_new_node() {
    let body = bound_control("/root/a", "<w:text/>", &run_text("Keep me"));
    let mut doc = craft_docx::read(&zip(&bound_pkg(&body, "<root><a>Keep me</a><b/></root>"))).unwrap();
    let start = doc.control_ranges(StoryRef::Body)[0].start.clone();
    doc.control_mut(&start).unwrap().data_binding.as_mut().unwrap().xpath = "/root/b".into();
    for doc in [reload(&doc), doc] {
        let saved = craft_docx::write(&doc).unwrap();
        assert_eq!(text(&unzip(&saved), "customXml/item1.xml"), "<root><a>Keep me</a><b>Keep me</b></root>");
        let back = craft_docx::read(&saved).unwrap();
        assert_eq!(back.control_text(&back.control_ranges(StoryRef::Body)[0]), "Keep me");
    }
}

#[test]
fn model_json_without_a_baseline_loads_and_writes_the_control_value() {
    fn strip(v: &mut serde_json::Value) -> usize {
        match v {
            serde_json::Value::Object(map) => usize::from(map.remove("opened").is_some()) + map.values_mut().map(strip).sum::<usize>(),
            serde_json::Value::Array(items) => items.iter_mut().map(strip).sum(),
            _ => 0,
        }
    }
    let body = bound_control("/root/v", "<w:text/>", &marked_text("cached"));
    let doc = craft_docx::read(&zip(&bound_pkg(&body, "<root><v>stored</v></root>"))).unwrap();
    let mut json = serde_json::to_value(&doc).unwrap();
    assert_eq!(strip(&mut json), 1);
    let doc: craft_wordmodel::Document = serde_json::from_value(json).unwrap();
    assert!(doc.control_ranges(StoryRef::Body)[0].control.opened.0.is_none());
    assert_eq!(saved_after_unrelated_edit(doc), "<root><v>cached</v></root>");
}

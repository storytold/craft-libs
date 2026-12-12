//! Empty CDATA sections do not leave a text node behind (cdata off).

use craft_xml::parse;

#[test]
fn empty_cdata_leaves_no_child_and_round_trips() {
    let root = parse(b"<p><![CDATA[]]></p>").unwrap();
    assert!(root.children.is_empty(), "an empty CDATA section should add no child, got {:?}", root.children);
    let xml = root.to_xml();
    let reparsed = parse(xml.as_bytes()).unwrap();
    assert_eq!(root, reparsed, "parsing and re-parsing must agree");
}

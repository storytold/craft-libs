//! Original synthetic RDF packets, based on the public XMP language-alternative model.

use craft_metadata::{XmpAltStep, edit_xmp_default_text, xmp_default_text};

const EXT: &str = "http://iptc.org/std/Iptc4xmpExt/2008-02-29/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const EVENT: &[XmpAltStep<'_>] = &[XmpAltStep::Field { namespace: EXT, local: "Event" }];

fn packet(properties: &str) -> String {
    format!(
        "<?xpacket begin=''?><r:RDF xmlns:r='{RDF}'><r:Description xmlns:e='{EXT}' xmlns:q='urn:original:qualifier'>{properties}</r:Description></r:RDF><?xpacket end='w'?>  "
    )
}

#[test]
fn updating_default_preserves_languages_qualifiers_and_every_other_byte() {
    let before = packet(
        "<!--keep--><e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Resource'><r:value>Old &amp; title</r:value><q:source>author</q:source></r:li><r:li xml:lang='de-AT'>Wien</r:li><r:li xml:lang='fr'>Vienne</r:li></r:Alt></e:Event><q:Event>foreign</q:Event>",
    );
    assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old & title"));
    let after = edit_xmp_default_text(&before, EVENT, Some("New <title>\r\n東京")).unwrap();
    assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some("New <title>\r\n東京"));
    assert_eq!(after, before.replace("Old &amp; title", "New &lt;title&gt;&#13;\n東京"));
    assert_eq!(edit_xmp_default_text(&after, EVENT, Some("New <title>\r\n東京")).unwrap(), after);
}

#[test]
fn absent_default_is_not_a_translation_and_insertion_is_first_with_local_binding() {
    let before = packet("<e:Event><r:Alt xmlns:rdf='urn:foreign'><r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>");
    assert_eq!(xmp_default_text(&before, EVENT).unwrap(), None);
    assert_eq!(edit_xmp_default_text(&before, EVENT, None).unwrap(), before);
    let after = edit_xmp_default_text(&before, EVENT, Some("Vienna")).unwrap();
    assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some("Vienna"));
    assert!(after.contains("<r:Alt xmlns:rdf='urn:foreign'><rdf:li xmlns:rdf="));
    assert!(after.contains("<r:li xml:lang='de'>Wien</r:li>"));
    let cleared = edit_xmp_default_text(&after, EVENT, None).unwrap();
    assert_eq!(cleared, before);
}

#[test]
fn empty_container_and_empty_default_are_distinct() {
    let before = packet("<e:Event><r:Alt /></e:Event>");
    let after = edit_xmp_default_text(&before, EVENT, Some("")).unwrap();
    assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some(""));
    assert!(after.contains("<r:Alt >"));
    assert_eq!(xmp_default_text(&edit_xmp_default_text(&after, EVENT, None).unwrap(), EVENT).unwrap(), None);
    let empty_item = packet("<e:Event><r:Alt><r:li xml:lang='x-default'/></r:Alt></e:Event>");
    let changed = edit_xmp_default_text(&empty_item, EVENT, Some("text")).unwrap();
    assert_eq!(changed, empty_item.replace("xml:lang='x-default'/>", "xml:lang='x-default'>text</r:li>"));
}

#[test]
fn nested_artwork_path_edits_only_the_selected_item_and_supports_description_structs() {
    let before = packet(
        "<e:ArtworkOrObject><r:Bag><r:li r:parseType='Resource'><e:AOTitle><r:Alt><r:li xml:lang='x-default'>First</r:li></r:Alt></e:AOTitle></r:li><r:li><r:Description><e:AOTitle><r:Alt><r:li xml:lang='de'>Zweite</r:li><r:li xml:lang='x-default' r:parseType='Resource'><r:value>Second</r:value><q:note>keep</q:note></r:li></r:Alt></e:AOTitle><q:AOTitle>foreign</q:AOTitle></r:Description></r:li></r:Bag></e:ArtworkOrObject>",
    );
    let path =
        [XmpAltStep::Field { namespace: EXT, local: "ArtworkOrObject" }, XmpAltStep::Item(1), XmpAltStep::Field { namespace: EXT, local: "AOTitle" }];
    let after = edit_xmp_default_text(&before, &path, Some("Changed")).unwrap();
    assert_eq!(after, before.replace(">Second</r:value>", ">Changed</r:value>"));
    assert_eq!(xmp_default_text(&after, &path).unwrap().as_deref(), Some("Changed"));
}

#[test]
fn qualified_default_keeps_qualifier_structure_and_cdata_no_op() {
    let before = packet(
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Resource'><r:value><![CDATA[Old <title>]]></r:value><q:source r:resource='urn:source'/></r:li><r:li xml:lang='de'>Alt</r:li></r:Alt></e:Event>",
    );
    assert_eq!(edit_xmp_default_text(&before, EVENT, Some("Old <title>")).unwrap(), before);
    let after = edit_xmp_default_text(&before, EVENT, Some("Changed")).unwrap();
    assert_eq!(after, before.replace("<![CDATA[Old <title>]]>", "Changed"));
    let on_value = before.replace("xml:lang='x-default' ", "").replace("<r:value>", "<r:value xml:lang='x-default'>");
    assert_eq!(xmp_default_text(&on_value, EVENT).unwrap().as_deref(), Some("Old <title>"));
    let after = edit_xmp_default_text(&on_value, EVENT, Some("  padded\r\ntext  ")).unwrap();
    assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some("  padded\r\ntext  "));
    assert_eq!(after, on_value.replace("<![CDATA[Old <title>]]>", "  padded&#13;\ntext  "));
}

#[test]
fn invalid_or_ambiguous_targets_fail_atomically() {
    for properties in [
        "<e:Event><r:Alt><r:li xml:lang='x-default'>A</r:li><r:li xml:lang='X-DEFAULT'>B</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='de'>A</r:li><r:li xml:lang='DE'>B</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li>A</r:li></r:Alt></e:Event>",
        "<e:Event><r:Bag><r:li xml:lang='x-default'>A</r:li></r:Bag></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default'><q:compound/></r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' q:note='keep'/></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' q:note='keep'></r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' q:note='keep'>literal</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:value='Old'>New</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:resource='urn:other'>A</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Resource'/></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Literal'>A</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='unknown'>A</r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Resource'><r:value r:parseType='Resource'/></r:li></r:Alt></e:Event>",
        "<e:Event r:resource='urn:other'><r:Alt/></e:Event>",
        "<e:Event r:datatype='urn:type'><r:Alt/></e:Event>",
        "<e:Event r:parseType='Literal'><r:Alt/></e:Event>",
        "<e:Event r:parseType='Resource'><r:Alt/></e:Event>",
        "<e:Event><r:Alt r:resource='urn:other'/></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default' r:parseType='Resource'><r:value xml:lang='de'>A</r:value></r:li></r:Alt></e:Event>",
        "<e:Event><r:Alt/></e:Event><e:Event><r:Alt/></e:Event>",
        "<e:Event><r:Alt/><r:Alt/></e:Event>",
        "<e:Event><r:Alt><r:li xml:lang='x-default'>&unknown;</r:li></r:Alt></e:Event>",
        "<e:Event xmlns:e='urn:foreign'><r:Alt/></e:Event>",
        "<e:Event><r:Alt></e:Event>",
    ] {
        let before = packet(properties);
        assert!(xmp_default_text(&before, EVENT).is_err(), "{properties}");
        assert!(edit_xmp_default_text(&before, EVENT, Some("Changed")).is_err(), "{properties}");
    }
    let before = packet("<e:Event><r:Alt/></e:Event>");
    assert!(edit_xmp_default_text(&before, EVENT, Some("bad\0text")).is_err());
    assert!(edit_xmp_default_text(&before, EVENT, Some(&"x".repeat(1024 * 1024 + 1))).is_err());
    assert!(edit_xmp_default_text(&before, &[], Some("text")).is_err());
    assert!(edit_xmp_default_text(&before, &[XmpAltStep::Item(usize::MAX)], Some("text")).is_err());
    let nested = packet(
        "<e:ArtworkOrObject><r:Bag><r:li r:parseType='Resource'><e:AOTitle><r:Alt/></e:AOTitle><e:AOTitle><r:Alt/></e:AOTitle></r:li></r:Bag></e:ArtworkOrObject>",
    );
    let path =
        [XmpAltStep::Field { namespace: EXT, local: "ArtworkOrObject" }, XmpAltStep::Item(0), XmpAltStep::Field { namespace: EXT, local: "AOTitle" }];
    assert!(edit_xmp_default_text(&nested, &path, Some("text")).is_err());
    let out_of_range = [XmpAltStep::Field { namespace: EXT, local: "ArtworkOrObject" }, XmpAltStep::Item(usize::MAX)];
    assert!(edit_xmp_default_text(&nested, &out_of_range, Some("text")).is_err());
    let title = "<e:AOTitle><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:AOTitle>";
    for malformed in [
        format!("<e:ArtworkOrObject r:resource='urn:other'><r:Bag><r:li r:parseType='Resource'>{title}</r:li></r:Bag></e:ArtworkOrObject>"),
        format!("<e:ArtworkOrObject><r:Bag r:parseType='unknown'><r:li r:parseType='Resource'>{title}</r:li></r:Bag></e:ArtworkOrObject>"),
        format!("<e:ArtworkOrObject><r:Bag><r:li r:parseType='unknown'>{title}</r:li></r:Bag></e:ArtworkOrObject>"),
        format!("<e:ArtworkOrObject><r:Bag><r:li><r:Description r:datatype='urn:type'>{title}</r:Description></r:li></r:Bag></e:ArtworkOrObject>"),
    ] {
        assert!(edit_xmp_default_text(&packet(&malformed), &path, Some("Changed")).is_err(), "{malformed}");
    }
    let over_depth = format!("{}{}", "<n>".repeat(65), "</n>".repeat(65));
    assert!(edit_xmp_default_text(&over_depth, EVENT, Some("text")).is_err());
    assert!(edit_xmp_default_text(&" ".repeat(8 * 1024 * 1024 + 1), EVENT, Some("text")).is_err());
}

#[test]
fn attribute_defaults_keep_their_spelling_qualifiers_and_quoted_span() {
    for quote in ['\'', '"'] {
        let before = packet(&format!(
            "<e:Event><r:Alt><r:li xml:lang='x-default' r:value={quote}Old &amp; title{quote} q:source='author'/><r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>"
        ));
        assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old & title"));
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("Old & title")).unwrap(), before);
        let after = edit_xmp_default_text(&before, EVENT, Some(" New '\"&\n\t\r")).unwrap();
        assert_eq!(after, before.replace("Old &amp; title", " New &apos;&quot;&amp;&#10;&#9;&#13;"));
        assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some(" New '\"&\n\t\r"));
        let cleared = edit_xmp_default_text(&after, EVENT, None).unwrap();
        assert_eq!(xmp_default_text(&cleared, EVENT).unwrap(), None);
        assert!(cleared.contains("<r:li xml:lang='de'>Wien</r:li>"));
    }
    let before = packet("<e:Event><r:Alt><r:li xml:lang='x-default' r:value='Old\nname'/></r:Alt></e:Event>");
    assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old name"));
    assert_eq!(
        edit_xmp_default_text(&before, EVENT, Some("Old name")).unwrap(),
        before,
        "XML attribute normalization does not rewrite a semantic no-op"
    );
    let empty = packet("<e:Event><r:Alt><r:li xml:lang='x-default' r:value='' q:source='keep'/></r:Alt></e:Event>");
    assert_eq!(xmp_default_text(&empty, EVENT).unwrap().as_deref(), Some(""));
    assert_eq!(edit_xmp_default_text(&empty, EVENT, Some("New")).unwrap(), empty.replace("r:value=''", "r:value='New'"));
}

#[test]
fn nested_description_qualified_defaults_preserve_every_other_byte() {
    for item in [
        "<r:li xml:lang='x-default'><r:Description><r:value>Old</r:value><q:source r:resource='urn:author'/></r:Description></r:li>",
        "<r:li><r:Description><r:value xml:lang='x-default'>Old</r:value><q:source>author</q:source></r:Description></r:li>",
        "<r:li xml:lang='x-default'><r:Description r:value='Old' q:source='author'/></r:li>",
    ] {
        let before = packet(&format!("<e:Event><r:Alt>{item}<r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>"));
        assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old"));
        let after = edit_xmp_default_text(&before, EVENT, Some("New & title")).unwrap();
        assert_eq!(after, before.replace("Old", "New &amp; title"));
        assert_eq!(xmp_default_text(&after, EVENT).unwrap().as_deref(), Some("New & title"));
    }
}

#[test]
fn reserved_namespace_bindings_are_refused_without_confusing_valid_aliases() {
    let property = "<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>";
    for declaration in [
        "xmlns:l='http://www.w3.org/XML/1998/namespace'",
        "xmlns='http://www.w3.org/XML/1998/namespace'",
        "xmlns:l='http://www.w3.org/2000/xmlns/'",
        "xmlns:xmlns='urn:other'",
        "xmlns:xml='urn:other'",
        "xmlns:l=''",
    ] {
        let before = packet(property).replace("xmlns:q='urn:original:qualifier'", declaration);
        assert!(xmp_default_text(&before, EVENT).is_err(), "{declaration}");
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err(), "{declaration}");
    }
    let before = packet(property).replace("xmlns:q='urn:original:qualifier'", "xmlns:xml='http://www.w3.org/XML/1998/namespace'");
    assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
}

#[test]
fn one_root_and_valid_comments_keep_packet_instructions_and_padding() {
    let before = format!(
        "\u{feff}<?xml version='1.0'?>\n{}\n<!--trailing comment-->\t",
        packet("<!--valid comment--><e:Event><r:Alt><r:li xml:lang='x-default' r:value='Old'/></r:Alt></e:Event>")
    );
    assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
    for malformed in [
        format!("{before}<extra/>"),
        format!("<extra/>{before}"),
        before.replace("<!--valid comment-->", "<!--a--b-->"),
        format!("{before}outside"),
        format!("{before}<![CDATA[ ]]>"),
        format!("{before}&#32;"),
    ] {
        assert!(xmp_default_text(&malformed, EVENT).is_err());
        assert!(edit_xmp_default_text(&malformed, EVENT, Some("New")).is_err());
    }
}

#[test]
fn attribute_and_element_fields_never_choose_an_ambiguous_target() {
    let event = "<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>";
    for before in [
        packet(event).replace("xmlns:q='urn:original:qualifier'", "xmlns:q='urn:original:qualifier' e:Event='attribute'"),
        packet(event)
            .replace("xmlns:q='urn:original:qualifier'", &format!("xmlns:q='urn:original:qualifier' xmlns:alias='{EXT}' alias:Event='attribute'")),
        packet(event).replace("</r:RDF>", &format!("<r:Description xmlns:e='{EXT}' e:Event='attribute'/></r:RDF>")),
    ] {
        assert!(xmp_default_text(&before, EVENT).is_err());
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err());
    }
    let foreign = packet(event).replace("xmlns:q='urn:original:qualifier'", "xmlns:q='urn:original:qualifier' q:Event='foreign'");
    assert_eq!(edit_xmp_default_text(&foreign, EVENT, Some("New")).unwrap(), foreign.replace("Old", "New"));
    let path =
        [XmpAltStep::Field { namespace: EXT, local: "ArtworkOrObject" }, XmpAltStep::Item(0), XmpAltStep::Field { namespace: EXT, local: "AOTitle" }];
    for entry in [
        "<r:li r:parseType='Resource' e:AOTitle='attribute'><e:AOTitle><r:Alt/></e:AOTitle></r:li>",
        "<r:li><r:Description e:AOTitle='attribute'><e:AOTitle><r:Alt/></e:AOTitle></r:Description></r:li>",
    ] {
        let before = packet(&format!("<e:ArtworkOrObject><r:Bag>{entry}</r:Bag></e:ArtworkOrObject>"));
        assert!(xmp_default_text(&before, &path).is_err());
        assert!(edit_xmp_default_text(&before, &path, Some("New")).is_err());
    }
}

#[test]
fn bom_element_spans_preserve_the_original_packet_when_reading_replacing_inserting_and_removing() {
    let repeated = format!("\u{feff}\u{feff}{}", packet("<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>"));
    assert!(xmp_default_text(&repeated, EVENT).is_err());
    assert!(edit_xmp_default_text(&repeated, EVENT, Some("New")).is_err());
    for item in [
        "<r:li xml:lang='x-default'>Old</r:li>",
        "<r:li xml:lang='x-default' r:parseType='Resource'><r:value>Old</r:value><q:source>keep</q:source></r:li>",
        "<r:li xml:lang='x-default'><r:Description r:value='Old' q:source='keep'/></r:li>",
    ] {
        let before =
            format!("\u{feff}<?xml version='1.0'?>{}", packet(&format!("<e:Event><r:Alt>{item}<r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>")));
        assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old"));
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("Old")).unwrap(), before);
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
        let removed = edit_xmp_default_text(&before, EVENT, None).unwrap();
        assert_eq!(removed, before.replace(item, ""));
        let inserted = edit_xmp_default_text(&removed, EVENT, Some("Inserted")).unwrap();
        assert!(inserted.starts_with('\u{feff}'));
        assert_eq!(xmp_default_text(&inserted, EVENT).unwrap().as_deref(), Some("Inserted"));
        assert!(inserted.contains("<r:li xml:lang='de'>Wien</r:li>"));
    }
    let empty = format!("\u{feff}{}", packet("<e:Event><r:Alt><r:li xml:lang='x-default'/></r:Alt></e:Event>"));
    assert_eq!(
        edit_xmp_default_text(&empty, EVENT, Some("New")).unwrap(),
        empty.replace("<r:li xml:lang='x-default'/>", "<r:li xml:lang='x-default'>New</r:li>")
    );
}

#[test]
fn declarations_validate_every_field_and_order_without_rewriting_valid_bytes() {
    let body = packet("<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>");
    for declaration in [
        "<?xml version='1.0'?>",
        "<?xml version = \"1.0\" standalone='yes' ?>",
        "<?xml version='1.0' encoding='UTF-8' standalone='no'?>",
        "<?xml version='1.0' encoding='utf-8'?>",
        "<?xml version='1.0' encoding='US-ASCII'?>",
        "<?xml version='1.0' encoding='ISO-8859-1' standalone='yes'?>",
    ] {
        let before = format!("{declaration}{body}");
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
    }
    for declaration in [
        "<?xml version='1.0' standalone='maybe'?>",
        "<?xml version='1.0' standalone='YES'?>",
        "<?xml version='1.0' standalone='yes' encoding='UTF-8'?>",
        "<?xml encoding='UTF-8' version='1.0'?>",
        "<?xml version='1.0' extra='value'?>",
        "<?xml version='1.0' version='1.0'?>",
        "<?xml version='1.0' encoding='8UTF'?>",
        "<?xml version='1.0' encoding='UTF 8'?>",
        "<?xml version='1.0' encoding=''?>",
        "<?xml version='1.0' standalone='yes' standalone='no'?>",
        "<?xml version='1.0' encoding='UTF-8'encoding='UTF-8'?>",
        "<?xml version='1.0' standalone='y&#101;s'?>",
    ] {
        let before = format!("{declaration}{body}");
        assert!(xmp_default_text(&before, EVENT).is_err(), "{declaration}");
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err(), "{declaration}");
    }
}

#[test]
fn alternative_properties_refuse_competing_value_attributes_but_descriptions_keep_ordinary_properties() {
    let body = "<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>";
    for attribute in ["r:value='Other'", "q:source='Other'", "r:nodeID='other'"] {
        let before = packet(&body.replace("<e:Event>", &format!("<e:Event {attribute}>")));
        assert!(xmp_default_text(&before, EVENT).is_err(), "{attribute}");
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err(), "{attribute}");
    }
    let before = packet(body).replace("xmlns:q='urn:original:qualifier'", "xmlns:q='urn:original:qualifier' q:source='keep' r:nodeID='description'");
    assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
}

#[test]
fn a_blank_node_reference_is_not_an_empty_default_but_an_empty_literal_remains_valid() {
    for item in [
        "<r:li xml:lang='x-default' r:nodeID='shared'/>",
        "<r:li xml:lang='x-default' r:nodeID='shared' r:value='Old'/>",
        "<r:li xml:lang='x-default' r:nodeID='shared'><r:Description><r:value>Old</r:value></r:Description></r:li>",
    ] {
        let before = packet(&format!("<e:Event><r:Alt>{item}</r:Alt></e:Event>"));
        assert!(xmp_default_text(&before, EVENT).is_err());
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err());
        assert!(edit_xmp_default_text(&before, EVENT, None).is_err());
    }
    let empty = packet("<e:Event><r:Alt><r:li xml:lang='x-default'/></r:Alt></e:Event>");
    assert_eq!(xmp_default_text(&empty, EVENT).unwrap().as_deref(), Some(""));
    assert_eq!(
        edit_xmp_default_text(&empty, EVENT, Some("New")).unwrap(),
        empty.replace("<r:li xml:lang='x-default'/>", "<r:li xml:lang='x-default'>New</r:li>")
    );
}

#[test]
fn a_nested_description_cannot_compete_with_outer_value_or_property_attributes() {
    for attribute in ["r:value='Outer'", "q:source='Outer'"] {
        let before = packet(&format!(
            "<e:Event><r:Alt><r:li xml:lang='x-default' {attribute}><r:Description><r:value>Old</r:value><q:source>keep</q:source></r:Description></r:li></r:Alt></e:Event>"
        ));
        assert!(xmp_default_text(&before, EVENT).is_err());
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err());
    }
}

#[test]
fn attribute_values_allow_qualifier_children_without_accepting_a_competing_value_element() {
    let item = "<r:li xml:lang='x-default'><r:Description r:nodeID='description' r:value='Old'><q:source r:resource='urn:author'/><q:unknown>keep</q:unknown></r:Description></r:li>";
    let before = packet(&format!("<e:Event><r:Alt>{item}<r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>"));
    assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("Old"));
    assert_eq!(edit_xmp_default_text(&before, EVENT, Some("New")).unwrap(), before.replace("Old", "New"));
    for child in ["<r:value>Other</r:value>", "<r:value/>"] {
        let malformed = before.replace("<q:unknown>", &format!("{child}<q:unknown>"));
        assert!(xmp_default_text(&malformed, EVENT).is_err());
        assert!(edit_xmp_default_text(&malformed, EVENT, Some("New")).is_err());
    }
}

#[test]
fn literal_fragment_boms_are_text_and_do_not_turn_a_changed_value_into_a_noop() {
    for text in ["\u{feff}Old", "\u{feff}\u{feff}Old", "\u{feff}"] {
        let before = packet(&format!("<e:Event><r:Alt><r:li xml:lang='x-default'>{text}</r:li><r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>"));
        assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some(text));
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some(text)).unwrap(), before);
        let output = edit_xmp_default_text(&before, EVENT, Some("Old")).unwrap();
        let original = format!(">{text}</r:li>");
        assert_eq!(output, before.replace(original.as_str(), ">Old</r:li>"));
        assert_eq!(xmp_default_text(&output, EVENT).unwrap().as_deref(), Some("Old"));
    }
    for content in ["&#65279;Old", "<![CDATA[\u{feff}Old]]>", "<!--prefix-->\u{feff}Old"] {
        let before = packet(&format!("<e:Event><r:Alt><r:li xml:lang='x-default'>{content}</r:li></r:Alt></e:Event>"));
        assert_eq!(xmp_default_text(&before, EVENT).unwrap().as_deref(), Some("\u{feff}Old"));
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("\u{feff}Old")).unwrap(), before);
    }
}

#[test]
fn declared_ascii_compatible_packets_keep_unicode_replacements_in_character_references() {
    for encoding in ["US-ASCII", "ISO-8859-1"] {
        for item in ["<r:li xml:lang='x-default'>Old</r:li>", "<r:li xml:lang='x-default' r:value='Old' q:source='keep'/>"] {
            let before = format!(
                "<?xml version='1.0' encoding='{encoding}'?>{}",
                packet(&format!("<e:Event><r:Alt>{item}<r:li xml:lang='de'>Wien</r:li></r:Alt></e:Event>"))
            );
            let output = edit_xmp_default_text(&before, EVENT, Some("\u{e9}\u{6771} & '")).unwrap();
            assert!(output.is_ascii(), "every byte remains compatible with the preserved declaration");
            assert_eq!(output, before.replace("Old", "&#233;&#26481; &amp; &apos;"));
            assert_eq!(xmp_default_text(&output, EVENT).unwrap().as_deref(), Some("\u{e9}\u{6771} & '"));
            assert_eq!(edit_xmp_default_text(&output, EVENT, Some("\u{e9}\u{6771} & '")).unwrap(), output);
            let removed = edit_xmp_default_text(&output, EVENT, None).unwrap();
            let inserted = edit_xmp_default_text(&removed, EVENT, Some("\u{e9}")).unwrap();
            assert!(inserted.is_ascii());
            assert_eq!(xmp_default_text(&inserted, EVENT).unwrap().as_deref(), Some("\u{e9}"));
            assert!(inserted.contains("<r:li xml:lang='de'>Wien</r:li>"));
        }
    }
    for encoding in ["UTF-16", "UTF-16LE", "UTF-32", "X-UNKNOWN"] {
        let before = format!(
            "<?xml version='1.0' encoding='{encoding}'?>{}",
            packet("<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>")
        );
        assert!(edit_xmp_default_text(&before, EVENT, Some("New")).is_err(), "{encoding}");
        assert!(edit_xmp_default_text(&before, EVENT, None).is_err(), "{encoding}");
        assert_eq!(edit_xmp_default_text(&before, EVENT, Some("Old")).unwrap(), before, "a byte-identical no-op does not serialize new content");
    }
    let original_non_ascii = format!(
        "<?xml version='1.0' encoding='ISO-8859-1'?>{}",
        packet("<e:Event><r:Alt><r:li xml:lang='x-default'>\u{e9}</r:li></r:Alt></e:Event>")
    );
    assert!(edit_xmp_default_text(&original_non_ascii, EVENT, Some("New")).is_err());
    let utf8 = format!("<?xml version='1.0' encoding='UTF-8'?>{}", packet("<e:Event><r:Alt><r:li xml:lang='x-default'>Old</r:li></r:Alt></e:Event>"));
    assert_eq!(edit_xmp_default_text(&utf8, EVENT, Some("\u{e9}")).unwrap(), utf8.replace("Old", "\u{e9}"));
}

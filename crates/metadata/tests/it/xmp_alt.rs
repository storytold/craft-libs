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
        "<!--keep--><e:Event><r:Alt><r:li xml:lang='x-default' q:source='author'>Old &amp; title</r:li><r:li xml:lang='de-AT' q:note='keep'>Wien</r:li><r:li xml:lang='fr'>Vienne</r:li></r:Alt></e:Event><q:Event>foreign</q:Event>",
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
    let empty_item = packet("<e:Event><r:Alt><r:li xml:lang='x-default' q:note='keep'/></r:Alt></e:Event>");
    let changed = edit_xmp_default_text(&empty_item, EVENT, Some("text")).unwrap();
    assert_eq!(changed, empty_item.replace("q:note='keep'/>", "q:note='keep'>text</r:li>"));
}

#[test]
fn nested_artwork_path_edits_only_the_selected_item_and_supports_description_structs() {
    let before = packet(
        "<e:ArtworkOrObject><r:Bag><r:li r:parseType='Resource'><e:AOTitle><r:Alt><r:li xml:lang='x-default'>First</r:li></r:Alt></e:AOTitle></r:li><r:li><r:Description><e:AOTitle><r:Alt><r:li xml:lang='de'>Zweite</r:li><r:li xml:lang='x-default' q:note='keep'>Second</r:li></r:Alt></e:AOTitle><q:AOTitle>foreign</q:AOTitle></r:Description></r:li></r:Bag></e:ArtworkOrObject>",
    );
    let path =
        [XmpAltStep::Field { namespace: EXT, local: "ArtworkOrObject" }, XmpAltStep::Item(1), XmpAltStep::Field { namespace: EXT, local: "AOTitle" }];
    let after = edit_xmp_default_text(&before, &path, Some("Changed")).unwrap();
    assert_eq!(after, before.replace(">Second</r:li>", ">Changed</r:li>"));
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

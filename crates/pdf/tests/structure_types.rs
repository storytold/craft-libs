//! Application-defined structure types and their role-map entries.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use backend::configure::PdfVersion;
use backend::page::PageSettings;
use backend::tagging::{ContentTag, SpanTag, TagGroup, TagKind, TagTree};
use craft_pdf::write::{Metadata, Writer, backend};

/// One tagged paragraph whose element is the custom type `Story` standing for `Sect`.
fn tagged_document(version: Option<PdfVersion>) -> String {
    let configuration = version.map(|v| craft_pdf::write::configuration(v, None).unwrap());
    let mut settings = backend::SerializeSettings { compress_content_streams: false, enable_tagging: true, ..Default::default() };
    if let Some(configuration) = configuration {
        settings.configuration = configuration;
    }
    let mut writer = Writer::new(settings, Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(100.0, 100.0).unwrap());
    let mut surface = page.surface();
    let id = surface.start_tagged(ContentTag::Span(SpanTag::empty()));
    surface.end_tagged();
    surface.finish();
    page.finish();
    let story = TagKind::custom("Story", TagKind::Section(backend::tagging::Tag::Section)).unwrap();
    let mut tree = TagTree::new();
    tree.push(TagGroup::with_children(story, vec![id.into()]));
    writer.document_mut().set_tag_tree(tree);
    String::from_utf8_lossy(&writer.finish().unwrap()).into_owned()
}

#[test]
fn a_custom_type_is_written_with_a_role_map_entry_to_its_standard_type() {
    let pdf = tagged_document(None);
    assert!(pdf.contains("/S/Story"), "the element carries the custom type");
    assert!(pdf.contains("/RoleMap"), "{pdf}");
    let map = &pdf[pdf.find("/RoleMap").unwrap()..];
    assert!(map[..map.find(">>").unwrap()].contains("/Story/Sect"), "Story maps to Sect");
}

#[test]
fn pdf_2_0_maps_a_custom_type_in_the_krilla_namespace() {
    let pdf = tagged_document(Some(PdfVersion::Pdf20));
    assert!(pdf.contains("/S/Story"));
    let map = &pdf[pdf.find("/RoleMapNS").unwrap()..];
    assert!(map[..map.find(">>").unwrap()].contains("/Story[/Sect "), "Story maps to Sect in the namespace role map");
    assert!(pdf.contains("/S/Story/NS "), "the element names its namespace");
}

#[test]
fn a_custom_type_cannot_take_over_a_standard_name_or_an_unmappable_role() {
    use backend::tagging::CustomTagError;
    let section = || TagKind::Section(backend::tagging::Tag::Section);
    assert_eq!(TagKind::custom("P", section()), Err(CustomTagError::ReservedName));
    assert_eq!(TagKind::custom("H3", section()), Err(CustomTagError::ReservedName));
    assert_eq!(TagKind::custom("", section()), Err(CustomTagError::InvalidName));
    let article = TagKind::Article(backend::tagging::Tag::Article);
    assert_eq!(TagKind::custom("Body", article), Err(CustomTagError::UnsupportedRole));
    let story = TagKind::custom("Story", section()).unwrap();
    assert_eq!(TagKind::custom("Again", story), Err(CustomTagError::UnsupportedRole));
}

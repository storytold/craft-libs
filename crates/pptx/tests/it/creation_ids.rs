//! The creation ids of slides, layouts, masters and shapes stay through a save.

use std::sync::Arc;

use craft_pptx::{Master, Presentation, Shape, ShapeId, ShapeKind};

use super::common::{assert_prefixes_bound, bytes_of, deck, export, import, part, rewrite};

const SLIDE: &str = "ppt/slides/slide1.xml";
const BOX: &str = "{5B2A9C1E-0B7D-4E57-9E0B-3D1F6A7C8E90}";
const LINE: &str = "{0D4C8F3A-6E21-4B95-A7F4-91C2E5B8D306}";

/// A deck whose first slide holds a box, and a group with a line, each with its creation id.
fn deck_with_ids() -> Presentation {
    let shape = |id: u32, name: &str, guid: &str| Shape { id: ShapeId(id), name: name.into(), creation_id: Some(guid.into()), ..Default::default() };
    let line = Shape { kind: ShapeKind::Connector { start: None, end: None }, ..shape(12, "Line", LINE) };
    let kind = ShapeKind::Group { children: vec![line], child: Default::default() };
    let group = Shape { id: ShapeId(11), name: "Group".into(), kind, ..Default::default() };
    let mut p = deck();
    let slide = Arc::make_mut(&mut p.slides[0]);
    slide.shapes = vec![Shape { decorative: true, ..shape(10, "Box", BOX) }, group];
    slide.creation_id = Some(4_109_201_566);
    let master = Arc::make_mut(&mut p.masters[0]);
    master.creation_id = Some(17);
    master.layouts[0].creation_id = Some(18);
    p.notes_master = Some(Arc::new(Master { creation_id: Some(19), ..Default::default() }));
    p.handout_master = Some(Arc::new(Master { creation_id: Some(20), ..Default::default() }));
    p
}

fn shape_ids(shapes: &[Shape]) -> Vec<Option<&str>> {
    shapes.iter().flat_map(|s| std::iter::once(s.creation_id.as_deref()).chain(shape_ids(s.children()))).collect()
}

#[test]
fn creation_ids_survive_two_saves() {
    let mut p = deck_with_ids();
    for _ in 0..2 {
        let saved = export(&p);
        assert_prefixes_bound(SLIDE, &bytes_of(&saved, SLIDE));
        p = import(&saved);
        assert_eq!(p.slides[0].creation_id, Some(4_109_201_566));
        assert_eq!((p.masters[0].creation_id, p.masters[0].layouts[0].creation_id), (Some(17), Some(18)));
        assert_eq!([&p.notes_master, &p.handout_master].map(|m| m.as_ref().and_then(|m| m.creation_id)), [Some(19), Some(20)]);
        assert_eq!(shape_ids(&p.slides[0].shapes), [Some(BOX), None, Some(LINE)]);
        assert!(p.slides[0].shapes[0].decorative, "beside the other extension");
    }
}

#[test]
fn a_copied_shape_is_written_without_the_creation_id_of_its_original() {
    let mut p = deck_with_ids();
    let slide = Arc::make_mut(&mut p.slides[0]);
    let copy = Shape { id: ShapeId(20), ..slide.shapes[0].clone() };
    slide.shapes.push(copy);

    let back = import(&export(&p));
    assert_eq!(shape_ids(&back.slides[0].shapes), [Some(BOX), None, Some(LINE), None]);
}

#[test]
fn kept_xml_and_a_shape_do_not_share_a_creation_id() {
    let kept = |id: u32| {
        let ext = format!(
            r#"<a:ext uri="{{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}}"><a16:creationId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" id="{BOX}"/></a:ext>"#
        );
        let xml = format!(
            r#"<p:graphicFrame xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Kept"><a:extLst>{ext}</a:extLst></p:cNvPr><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="9" cy="9"/></p:xfrm><a:graphic><a:graphicData uri="urn:test"><x:ext xmlns:x="urn:x"><x:creationId id="{BOX}"/></x:ext></a:graphicData></a:graphic></p:graphicFrame>"#
        );
        let kind = ShapeKind::Opaque { xml, label: "Kept".into(), preview: None, parts: vec![] };
        Shape { id: ShapeId(id), name: "Kept".into(), kind, creation_id: Some(BOX.into()), ..Default::default() }
    };
    let ids_with = |at: usize| {
        let mut p = deck_with_ids();
        let shapes = &mut Arc::make_mut(&mut p.slides[0]).shapes;
        shapes.insert(at, kept(30));
        shapes.push(kept(31));
        let xml = part(&export(&p), SLIDE);
        assert_eq!(xml.matches(&format!(r#"main" id="{BOX}""#)).count(), 1);
        assert_eq!(xml.matches(&format!(r#"<x:creationId id="{BOX}""#)).count(), 2, "not a shape's id");
        assert_eq!(xml.matches(r#"uri="urn:test""#).count(), 2);
        xml.find(BOX) < xml.find(r#"name="Kept""#)
    };
    assert!(!ids_with(0), "the kept XML comes first");
    assert!(ids_with(1), "the box comes first");
}

#[test]
fn a_malformed_creation_id_is_not_written() {
    let mut p = deck_with_ids();
    Arc::make_mut(&mut p.slides[0]).shapes[0].creation_id = Some("x".into());
    assert!(!part(&export(&p), SLIDE).contains(r#"id="x""#));
}

#[test]
fn a_malformed_creation_id_is_not_kept() {
    let bytes = export(&deck_with_ids());
    let xml = part(&bytes, SLIDE).replace(BOX, "{not-a-guid}").replace("4109201566", "-1");
    let bytes = rewrite(&bytes, |name, data| Some(if name == SLIDE { xml.clone().into_bytes() } else { data.to_vec() }), &[]);
    let back = import(&bytes);
    assert_eq!(shape_ids(&back.slides[0].shapes), [None, None, Some(LINE)]);
    assert_eq!(back.slides[0].creation_id, None);
}

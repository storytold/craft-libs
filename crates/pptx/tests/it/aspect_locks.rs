use std::sync::Arc;

use craft_pptx::{AspectLock, Presentation, Shape, ShapeId, ShapeKind};
use craft_xml::{El, Local};

use super::common;

const FIXTURE: &[u8] = include_bytes!("../fixtures/aspect-locks.pptx");
const SLIDE: &str = "ppt/slides/slide1.xml";

fn locking<'a>(slide: &'a El, name: &str) -> Option<&'a El> {
    let tree = slide.path(&[Local("cSld"), Local("spTree")]).unwrap();
    let nv = tree
        .elements()
        .filter_map(|shape| match shape.local() {
            "sp" => shape.child(Local("nvSpPr")),
            "pic" => shape.child(Local("nvPicPr")),
            _ => None,
        })
        .find(|nv| nv.child(Local("cNvPr")).and_then(|pr| pr.attr_local("name")) == Some(name))
        .unwrap_or_else(|| panic!("missing shape {name}"));
    if nv.local() == "nvPicPr" { nv.path(&[Local("cNvPicPr"), Local("picLocks")]) } else { nv.path(&[Local("cNvSpPr"), Local("spLocks")]) }
}

fn assert_two_saves(bytes: &[u8], free_rectangle: Option<&str>, free_picture: Option<&str>) {
    let original = common::import(bytes);
    let mut doc = original.clone();
    for _ in 0..2 {
        let saved = common::export(&doc);
        let xml = common::bytes_of(&saved, SLIDE);
        common::assert_prefixes_bound(SLIDE, &xml);
        let root = craft_xml::Options::default().strict().parse(&xml).unwrap();
        for (name, aspect) in [("Aspect rectangle", Some("1")), ("Free rectangle", free_rectangle), ("Free picture", free_picture)] {
            let locks = locking(&root, name);
            assert_eq!(locks.and_then(|l| l.attr_local("noChangeAspect")), aspect, "{name}");
            assert_eq!(locks.and_then(|l| l.attr_local("noResize")), None, "{name} stays resizable");
            assert_eq!(locks.and_then(|l| l.attr_local("noMove")), None, "{name} stays movable");
        }
        let full = locking(&root, "Locked picture").unwrap();
        for attr in [
            "noChangeAspect",
            "noGrp",
            "noRot",
            "noMove",
            "noResize",
            "noEditPoints",
            "noAdjustHandles",
            "noChangeArrowheads",
            "noChangeShapeType",
            "noCrop",
        ] {
            assert_eq!(full.attr_local(attr), Some("1"), "full Lock retains {attr}");
        }

        doc = common::import(&saved);
        let shapes = &doc.slides[0].shapes;
        assert_eq!(shapes.len(), original.slides[0].shapes.len());
        assert_eq!(shapes.iter().map(|s| s.locked).collect::<Vec<_>>(), [false, false, false, true]);
        for (after, before) in shapes.iter().zip(&original.slides[0].shapes) {
            assert_eq!((&after.name, &after.title, &after.descr, after.xfrm), (&before.name, &before.title, &before.descr, before.xfrm));
            assert_eq!(after.geom, before.geom);
            assert_eq!(after.aspect_lock, before.aspect_lock);
            match (&after.kind, &before.kind) {
                (ShapeKind::Shape, ShapeKind::Shape) => {}
                (ShapeKind::Picture { fill: after }, ShapeKind::Picture { fill: before }) => {
                    assert_eq!(after.crop, before.crop);
                    assert_eq!(doc.media(after.media).unwrap().data, original.media(before.media).unwrap().data);
                }
                _ => panic!("shape kind changed"),
            }
        }
    }
}

#[test]
fn imported_aspect_locks_survive_two_pptx_saves() {
    assert_two_saves(FIXTURE, None, Some("0"));

    let changed = common::rewrite(
        FIXTURE,
        |name, data| {
            if name != SLIDE {
                return Some(data.to_vec());
            }
            let xml = std::str::from_utf8(data).unwrap();
            let changed = xml
                .replacen("<p:cNvSpPr />", r#"<p:cNvSpPr><a:spLocks noChangeAspect="0" /></p:cNvSpPr>"#, 1)
                .replacen(r#"<p:cNvPicPr><a:picLocks noChangeAspect="0" /></p:cNvPicPr>"#, "<p:cNvPicPr />", 1)
                .replacen("<a:stretch>", r#"<a:srcRect l="12000" t="5000" r="2000" b="10000" /><a:stretch>"#, 1);
            Some(changed.into_bytes())
        },
        &[],
    );
    let doc = common::import(&changed);
    let picture = &doc.slides[0].shapes[2];
    assert_eq!(picture.aspect_lock, Some(AspectLock::Omitted));
    let persisted: Shape = serde_json::from_value(serde_json::to_value(picture).unwrap()).unwrap();
    assert_eq!(persisted.aspect_lock, Some(AspectLock::Omitted));
    let ShapeKind::Picture { fill } = &picture.kind else { panic!("not a picture") };
    assert_eq!(fill.crop, [0.12, 0.05, 0.02, 0.1]);
    assert_two_saves(&changed, Some("0"), None);
}

fn add_picture(doc: &mut Presentation, mut shape: Shape) {
    shape.id = ShapeId(doc.alloc_id().unwrap());
    Arc::make_mut(&mut doc.slides[0]).shapes.push(shape);
}

#[test]
fn new_pictures_and_pictures_from_older_native_data_keep_the_default() {
    let mut doc = common::import(FIXTURE);
    let source = &doc.slides[0].shapes[2];
    assert_eq!(source.aspect_lock, Some(AspectLock::Explicit(false)));
    let new = Shape { name: "New picture".into(), kind: source.kind.clone(), xfrm: source.xfrm, ..Default::default() };
    let mut legacy = serde_json::to_value(source).unwrap();
    assert!(legacy.as_object_mut().unwrap().remove("aspectLock").is_some());
    let mut legacy: Shape = serde_json::from_value(legacy).unwrap();
    legacy.name = "Legacy native picture".into();
    assert_eq!(legacy.aspect_lock, None);

    add_picture(&mut doc, new);
    add_picture(&mut doc, legacy);
    let saved = common::export(&doc);
    let xml = common::bytes_of(&saved, SLIDE);
    let root = craft_xml::Options::default().strict().parse(&xml).unwrap();
    for name in ["New picture", "Legacy native picture"] {
        assert_eq!(locking(&root, name).unwrap().attr_local("noChangeAspect"), Some("1"));
    }
    assert_eq!(locking(&root, "Free picture").unwrap().attr_local("noChangeAspect"), Some("0"));
}

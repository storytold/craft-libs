//! Comment threads through PPTX: the modern part keeps replies and resolved state, the legacy
//! part stays readable, and a package with both imports every thread once.

use super::common;

use std::sync::Arc;

use common::{add_slide, export, import, part, rewrite};
use craft_pptx::{Comment, CommentExport, MediaClip, MediaId, Plain, Presentation, Shape, ShapeId, ShapeKind, Xfrm, export_as_with_comments};

fn deck() -> Presentation {
    let mut p = common::deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.comments = vec![
        Comment {
            author: "Ada".into(),
            initials: "AL".into(),
            text: "Top thread\nsecond line".into(),
            date: "2025-03-04T05:06:07Z".into(),
            x: 90.0,
            y: 45.0,
            resolved: true,
            replies: vec![
                Comment { author: "Bob".into(), text: "A <reply> & more".into(), date: "2025-03-04T06:00:00Z".into(), ..Default::default() },
                Comment {
                    author: "Ada".into(),
                    text: "Another reply".into(),
                    date: "2025-03-04T06:30:00Z".into(),
                    resolved: true,
                    ..Default::default()
                },
            ],
            shape: None,
        },
        Comment {
            author: "Bob".into(),
            initials: "BC".into(),
            text: "Open thread".into(),
            date: "2025-03-05T01:02:03Z".into(),
            x: 120.0,
            y: 60.0,
            resolved: false,
            replies: vec![],
            shape: None,
        },
    ];
    p
}

#[test]
fn threads_and_resolved_round_trip() {
    let p = deck();
    let bytes = export(&p);
    let q = import(&bytes);
    let (a, b) = (&p.slides[0].comments, &q.slides[0].comments);
    assert_eq!(b.len(), a.len(), "comments duplicated: {b:?}");
    assert_eq!(b[0].author, "Ada");
    assert_eq!(b[0].initials, "AL");
    assert_eq!(b[0].text, "Top thread\nsecond line");
    assert_eq!(b[0].date, "2025-03-04T05:06:07Z");
    assert!(b[0].resolved);
    assert_eq!((b[0].x, b[0].y), (90.0, 45.0));
    assert_eq!(b[0].replies.len(), 2);
    assert_eq!(b[0].replies[0].author, "Bob");
    assert_eq!(b[0].replies[0].text, "A <reply> & more");
    assert_eq!(b[0].replies[0].date, "2025-03-04T06:00:00Z");
    assert_eq!(b[0].replies[1].text, "Another reply");
    assert!(!b[0].replies[0].resolved);
    assert!(b[0].replies[1].resolved);
    assert_eq!(b[1].author, "Bob");
    assert!(!b[1].resolved);
    assert_eq!(b[1].text, "Open thread");
}

#[test]
fn package_carries_both_parts_and_the_slide_anchor() {
    let bytes = export(&deck());
    let modern = part(&bytes, "ppt/comments/modernComment1.xml");
    assert!(modern.contains("p188:cmLst"), "{modern}");
    // The thread and the second reply are resolved; the first reply is not.
    assert_eq!(modern.matches(r#"status="resolved""#).count(), 2, "{modern}");
    assert!(modern.contains("p188:replyLst") && modern.contains("A &lt;reply&gt; &amp; more"), "{modern}");
    assert!(modern.contains(r#"<a:t>second line</a:t>"#), "{modern}");
    let legacy = part(&bytes, "ppt/comments/comment1.xml");
    assert!(legacy.contains("<p:cm ") && legacy.contains("Top thread"), "{legacy}");
    let authors = part(&bytes, "ppt/authors.xml");
    assert!(authors.contains("p188:authorLst") && authors.contains("Ada"), "{authors}");
    assert!(part(&bytes, "ppt/commentAuthors.xml").contains("p:cmAuthorLst"));
    assert_modern_comment_anchor(&bytes);
    let ct = part(&bytes, "[Content_Types].xml");
    assert!(ct.contains("application/vnd.ms-powerpoint.comments+xml") && ct.contains("application/vnd.ms-powerpoint.authors+xml"), "{ct}");
}

fn assert_modern_comment_anchor(bytes: &[u8]) {
    let rels = part(bytes, "ppt/slides/_rels/slide1.xml.rels");
    // The slide's commentRel anchor names the relationship that points at THIS modern part —
    // the wiring PowerPoint needs and the reader does not check.
    let slide = part(bytes, "ppt/slides/slide1.xml");
    assert!(slide.contains("commentRel") && slide.contains("{6950BFC3-D8DA-4A85-94F7-54DA5524770B}"), "{slide}");
    let anchor_at = slide.find("commentRel").expect("anchor");
    let rid = slide[anchor_at..].split(r#"r:id=""#).nth(1).and_then(|s| s.split('"').next()).expect("anchor r:id");
    let rel = rels.split("<Relationship ").find(|r| r.contains(&format!(r#"Id="{rid}""#))).expect("anchor rel");
    assert!(rel.contains("2018/10/relationships/comments") && rel.contains("../comments/modernComment1.xml"), "{rel}");
}

#[test]
fn modern_only_export_keeps_threads_without_legacy_duplicates() {
    let p = deck();
    let dual = export(&p);
    let bytes = export_as_with_comments(&p, &Plain, "pptx", CommentExport::ModernOnly).unwrap();
    let pkg = craft_opc::Package::open(&bytes, &craft_pptx::LIMITS).unwrap();
    let content_types = part(&bytes, "[Content_Types].xml");
    for name in ["ppt/comments/comment1.xml", "ppt/commentAuthors.xml"] {
        assert!(pkg.get(name).is_none(), "unexpected legacy part {name}");
        assert!(!content_types.contains(&format!(r#"PartName="/{name}""#)), "unexpected legacy content type for {name}");
    }
    let slide_rels = pkg.rels("ppt/slides/slide1.xml");
    let comment_targets: Vec<_> = slide_rels.all("comments").map(|r| r.target.as_str()).collect();
    assert_eq!(comment_targets, ["ppt/comments/modernComment1.xml"]);
    let pres_rels = pkg.rels("ppt/presentation.xml");
    assert!(pres_rels.first("commentAuthors").is_none());
    assert_eq!(pres_rels.first("authors").map(|r| r.target.as_str()), Some("ppt/authors.xml"));
    assert_modern_comment_anchor(&bytes);

    for name in ["ppt/comments/modernComment1.xml", "ppt/authors.xml"] {
        assert_eq!(part(&bytes, name), part(&dual, name), "modern content and IDs should stay stable");
    }
    let reopened = import(&bytes);
    assert_eq!(reopened.slides[0].comments, import(&dual).slides[0].comments);
}

#[test]
fn modern_only_export_leaves_comment_free_packages_without_comment_metadata() {
    let bytes = export_as_with_comments(&common::deck(), &Plain, "pptx", CommentExport::ModernOnly).unwrap();
    let pkg = craft_opc::Package::open(&bytes, &craft_pptx::LIMITS).unwrap();
    assert!(pkg.names().all(|name| !name.starts_with("ppt/comments/") && name != "ppt/commentAuthors.xml" && name != "ppt/authors.xml"));
    assert!(pkg.rels("ppt/slides/slide1.xml").first("comments").is_none());
    let pres_rels = pkg.rels("ppt/presentation.xml");
    assert!(pres_rels.first("commentAuthors").is_none() && pres_rels.first("authors").is_none());
    assert!(!part(&bytes, "ppt/slides/slide1.xml").contains("commentRel"));
}

/// Comments on several slides: every comment slide gets its own numbered pair of parts and its
/// own anchor; comment-free slides get none.
#[test]
fn comments_on_several_slides_round_trip() {
    let mut p = deck();
    while p.slides.len() < 3 {
        add_slide(&mut p);
    }
    let s = Arc::make_mut(&mut p.slides[2]);
    s.comments = vec![Comment { author: "Cara".into(), text: "Slide three".into(), date: "2025-03-06T00:00:00Z".into(), ..Default::default() }];
    let bytes = export(&p);
    assert!(part(&bytes, "ppt/comments/modernComment1.xml").contains("Top thread"));
    // The parts are numbered by comment slide: the comment-free middle slide is skipped.
    assert!(part(&bytes, "ppt/comments/comment2.xml").contains("Slide three"));
    assert!(part(&bytes, "ppt/comments/modernComment2.xml").contains("Slide three"));
    let rels2 = part(&bytes, "ppt/slides/_rels/slide2.xml.rels");
    assert!(!rels2.contains("relationships/comments"), "{rels2}");
    let q = import(&bytes);
    assert_eq!(q.slides[0].comments.len(), 2);
    assert!(q.slides[1].comments.is_empty());
    assert_eq!(q.slides[2].comments.len(), 1);
    assert_eq!(q.slides[2].comments[0].text, "Slide three");
}

/// A slide that names a modern part another slide already owns, plus its own legacy part, must
/// not import the legacy copy: modern precedence holds even when the modern part is not re-read.
#[test]
fn owned_modern_part_still_suppresses_later_legacy() {
    let mut p = deck();
    add_slide(&mut p);
    Arc::make_mut(&mut p.slides[1]).comments = vec![Comment { author: "Cara".into(), text: "Slide two".into(), ..Default::default() }];
    let bytes = export(&p);
    let rels2 = part(&bytes, "ppt/slides/_rels/slide2.xml.rels").replace("modernComment2.xml", "modernComment1.xml");
    let q = import(&rewrite(
        &bytes,
        |name, data| Some(if name == "ppt/slides/_rels/slide2.xml.rels" { rels2.clone().into_bytes() } else { data.to_vec() }),
        &[],
    ));
    assert_eq!(q.slides[0].comments.len(), 2);
    assert!(q.slides[1].comments.is_empty(), "{:?}", q.slides[1].comments);
}

/// A legacy-only package (what older tools read and write) still imports: 1/8 pt positions,
/// flattened replies.
#[test]
fn legacy_only_package_imports() {
    let bytes = export(&deck());
    let drop = ["ppt/comments/modernComment1.xml", "ppt/authors.xml", "ppt/slides/_rels/slide1.xml.rels"];
    // The slide's rels again without the modern-comments relationship, and the slide without the
    // anchor extension.
    let legacy_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments/comment1.xml"/></Relationships>"#;
    let legacy_pkg = rewrite(
        &bytes,
        |name, data| {
            if drop.contains(&name) {
                return None;
            }
            let mut xml = String::from_utf8_lossy(data).into_owned();
            if name == "ppt/slides/slide1.xml"
                && let Some(start) = xml.find("<p:extLst>")
            {
                let end = xml.find("</p:extLst>").map(|e| e + "</p:extLst>".len()).unwrap_or(xml.len());
                xml.replace_range(start..end, "");
                return Some(xml.into_bytes());
            }
            Some(data.to_vec())
        },
        &[("ppt/slides/_rels/slide1.xml.rels", legacy_rels)],
    );

    let q = import(&legacy_pkg);
    let b = &q.slides[0].comments;
    // The legacy part flattened the two replies into siblings: four top-level comments.
    assert_eq!(b.len(), 4, "{b:?}");
    assert_eq!(b[0].text, "Top thread\nsecond line");
    // The legacy format has no resolved state — exactly what the modern part adds.
    assert!(!b[0].resolved);
    assert_eq!((b[0].x, b[0].y), (90.0, 45.0), "legacy positions are 1/8 pt");
    assert!(b.iter().all(|c| c.replies.is_empty()));
}

/// A modern-only package (no legacy part) imports threads and EMU positions.
#[test]
fn modern_only_package_imports() {
    let bytes = export(&deck());
    let trimmed = rewrite(&bytes, |name, data| (name != "ppt/comments/comment1.xml").then(|| data.to_vec()), &[]);
    let q = import(&trimmed);
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 2, "{b:?}");
    assert_eq!(b[0].replies.len(), 2);
    assert!(b[0].resolved);
    assert_eq!((b[0].x, b[0].y), (90.0, 45.0), "modern positions are EMU");
}

/// A comment attached to a shape comes back attached to that shape, and an unattached one stays
/// unattached: the shape anchor is written with the shape's own id, not as an unknown anchor.
#[test]
fn comment_on_a_shape_round_trips_to_that_shape() {
    let mut p = deck();
    Arc::make_mut(&mut p.slides[0]).shapes = vec![
        Shape { id: ShapeId(4), name: "Title".into(), ..Default::default() },
        Shape { id: ShapeId(9), name: "Box".into(), ..Default::default() },
    ];
    Arc::make_mut(&mut p.slides[0]).comments = vec![
        Comment { author: "Ada".into(), text: "On the box".into(), shape: Some(ShapeId(9)), ..Default::default() },
        Comment { author: "Bob".into(), text: "Loose".into(), shape: None, ..Default::default() },
    ];
    let bytes = export(&p);
    let q = import(&bytes);
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 2, "{b:?}");
    assert_eq!(b[0].shape, Some(ShapeId(9)));
    assert_eq!(b[1].shape, None);
    // Only the unattached comment still carries the unknown anchor.
    let xml = part(&bytes, "ppt/comments/modernComment1.xml");
    assert_eq!(xml.matches("p188:unknownAnchor").count(), 1);
    // The normative flat chain: the document and slide monikers (sldId is the slide's written id,
    // 256 for the first slide), then the drawing element.
    assert!(xml.contains(r#"<ac:deMkLst><pc:docMk/><pc:sldMk sldId="256"/><ac:spMk id="#), "{xml}");
}

const AC: &str = "http://schemas.microsoft.com/office/drawing/2013/main/command";
const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";
const MODERN: &str = "ppt/comments/modernComment1.xml";

/// A slide with a title (model id 4) and a box (model id 9), and a comment on the box.
fn titled_and_boxed() -> Presentation {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.shapes = vec![
        Shape { id: ShapeId(4), name: "Title".into(), ..Default::default() },
        Shape { id: ShapeId(9), name: "Box".into(), ..Default::default() },
    ];
    s.comments = vec![Comment { author: "Ada".into(), text: "On the box".into(), shape: Some(ShapeId(9)), ..Default::default() }];
    p
}

/// The file id (`cNvPr id`) the first slide gives the shape called `name`.
fn file_id(bytes: &[u8], name: &str) -> u32 {
    let slide = craft_xml::Options::default().strict().parse(&common::bytes_of(bytes, "ppt/slides/slide1.xml")).unwrap();
    slide
        .descendants()
        .find(|e| e.local() == "cNvPr" && e.attr("name") == Some(name))
        .and_then(|e| e.attr("id"))
        .and_then(|id| id.parse().ok())
        .expect("a shape id")
}

/// The package with its one modern comment replaced by a hand-written comment whose `ac:deMkLst`
/// holds `anchor`. The XML is written here, not by this crate's writer.
fn with_hand_anchor(bytes: &[u8], anchor: &str) -> Vec<u8> {
    let xml = format!(
        r#"<p188:cmLst xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:ac="{AC}" xmlns:pc="{PC}"><p188:cm id="{{6F1C2E3A-0000-4000-8000-000000000001}}" authorId="{{6F1C2E3A-0000-4000-8000-0000000000AA}}" created="2025-03-04T05:06:07.000"><ac:deMkLst>{anchor}</ac:deMkLst><p188:pos x="0" y="0"/><p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Hand written</a:t></a:r></a:p></p188:txBody></p188:cm></p188:cmLst>"#
    );
    rewrite(bytes, |name, data| Some(if name == MODERN { xml.as_bytes().to_vec() } else { data.to_vec() }), &[])
}

/// The target is the drawing-element moniker that ends the chain. The `pc:` monikers carry an
/// `id` that collides with another shape's file id, and the reader must not take it.
#[test]
fn the_drawing_moniker_that_ends_the_chain_is_the_target() {
    let bytes = export(&titled_and_boxed());
    let (title, boxed) = (file_id(&bytes, "Title"), file_id(&bytes, "Box"));
    assert_ne!(title, boxed);
    let anchor = format!(r#"<pc:docMk/><pc:sldMk sldId="256" id="{title}"/><ac:spMk id="{boxed}"/>"#);
    let q = import(&with_hand_anchor(&bytes, &anchor));
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].shape, Some(ShapeId(9)));
}

/// Only an `ac:` drawing-element moniker names a shape: a moniker in another namespace, one
/// that redeclares `ac:` to something else, or a `pc:` moniker, does not.
#[test]
fn only_an_ac_drawing_moniker_names_a_shape() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    let chain = r#"<pc:docMk/><pc:sldMk sldId="256"/>"#;
    let targets = [
        format!(r#"<x:spMk xmlns:x="urn:not-office" id="{boxed}"/>"#),
        format!(r#"<ac:spMk xmlns:ac="urn:not-office" id="{boxed}"/>"#),
        format!(r#"<pc:sldMk sldId="256" id="{boxed}"/>"#),
    ];
    for target in targets {
        let q = import(&with_hand_anchor(&bytes, &format!("{chain}{target}")));
        assert_eq!(q.slides[0].comments[0].shape, None, "{target}");
    }
}

/// An anchor with no drawing-element moniker, one naming an id the slide lacks, or no moniker at
/// all leaves the comment in place and unattached.
#[test]
fn an_anchor_without_a_known_drawing_moniker_stays_unattached() {
    let bytes = export(&titled_and_boxed());
    for anchor in [r#"<pc:docMk/><pc:sldMk sldId="256"/>"#, r#"<pc:docMk/><pc:sldMk sldId="256"/><ac:spMk id="999999"/>"#, ""] {
        let q = import(&with_hand_anchor(&bytes, anchor));
        let b = &q.slides[0].comments;
        assert_eq!(b.len(), 1, "{anchor}");
        assert_eq!(b[0].text, "Hand written");
        assert_eq!(b[0].shape, None, "{anchor}");
    }
}

/// Two slides, each with a box of model id 9, and a comment on the second slide's box.
fn two_boxed_slides() -> Presentation {
    let mut p = common::deck();
    Arc::make_mut(&mut p.slides[0]).shapes = vec![Shape { id: ShapeId(9), name: "Box".into(), ..Default::default() }];
    let second = add_slide(&mut p);
    second.shapes = vec![Shape { id: ShapeId(9), name: "Box".into(), ..Default::default() }];
    second.comments = vec![Comment { author: "Ada".into(), text: "On the second box".into(), shape: Some(ShapeId(9)), ..Default::default() }];
    p
}

/// An anchor names a shape only through the slide the comment is on. The comment on slide 2 is
/// re-pointed at slide 1's `sldId` (256): its shape id matches a shape on slide 2, but the anchor
/// names slide 1, so it stays unattached. Unchanged, the same comment attaches to slide 2's box.
#[test]
fn an_anchor_through_another_slides_id_does_not_attach() {
    let bytes = export(&two_boxed_slides());
    let own = import(&bytes);
    assert_eq!(own.slides[1].comments[0].shape, Some(own.slides[1].shapes[0].id));

    let cross = rewrite(
        &bytes,
        |_, data| {
            let text = String::from_utf8_lossy(data);
            Some(if text.contains("ac:deMkLst") { text.replace(r#"sldId="257""#, r#"sldId="256""#).into_bytes() } else { data.to_vec() })
        },
        &[],
    );
    let q = import(&cross);
    assert_eq!(q.slides[1].comments.len(), 1);
    assert_eq!(q.slides[1].comments[0].shape, None);
}

/// The target is the last child of the anchor and nothing else. A malformed, unrecognised or
/// foreign last moniker leaves the comment unattached, even though an earlier moniker names a
/// shape the slide has.
#[test]
fn a_malformed_last_moniker_is_not_replaced_by_an_earlier_one() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    let chain = format!(r#"<pc:docMk/><pc:sldMk sldId="256"/><ac:spMk id="{boxed}"/>"#);
    let trailing = [
        format!(r#"<ac:unknownMk id="{boxed}"/>"#),
        format!(r#"<x:spMk xmlns:x="urn:not-office" id="{boxed}"/>"#),
        format!(r#"<pc:sldMk sldId="256" id="{boxed}"/>"#),
    ];
    for last in trailing {
        let q = import(&with_hand_anchor(&bytes, &format!("{chain}{last}")));
        assert_eq!(q.slides[0].comments[0].shape, None, "{last}");
    }
}

/// The target's shape id is the unqualified `id` attribute. Directly after the slide moniker, a
/// terminal `ac:spMk` whose id is `ac:id` names no shape, while the same chain with an
/// unqualified `id` attaches (the positive control).
#[test]
fn a_qualified_id_does_not_name_a_shape() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    let chain = r#"<pc:docMk/><pc:sldMk sldId="256"/>"#;
    let control = import(&with_hand_anchor(&bytes, &format!(r#"{chain}<ac:spMk id="{boxed}"/>"#)));
    assert_eq!(control.slides[0].comments[0].shape, Some(ShapeId(9)));
    let q = import(&with_hand_anchor(&bytes, &format!(r#"{chain}<ac:spMk ac:id="{boxed}"/>"#)));
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].text, "Hand written");
    assert_eq!(b[0].shape, None);
}

/// Two slides whose `p:sldId`s both hold 256, and a comment on the second slide anchored to 256.
/// No single slide owns 256, so the anchor names no slide and the comment stays unattached. The
/// unchanged package is the positive control: the same comment attaches to the second box.
#[test]
fn a_duplicated_slide_id_leaves_the_anchor_unattached() {
    let bytes = export(&two_boxed_slides());
    assert!(import(&bytes).slides[1].comments[0].shape.is_some());

    let dup = rewrite(
        &bytes,
        |name, data| {
            let text = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/presentation.xml" => text.replace(r#"<p:sldId id="257""#, r#"<p:sldId id="256""#).into_bytes(),
                _ if text.contains("ac:deMkLst") => text.replace(r#"sldId="257""#, r#"sldId="256""#).into_bytes(),
                _ => data.to_vec(),
            })
        },
        &[],
    );
    let q = import(&dup);
    assert_eq!(q.slides[1].comments.len(), 1);
    assert_eq!(q.slides[1].comments[0].text, "On the second box");
    assert_eq!(q.slides[1].comments[0].shape, None);
}

/// Two shapes on the slide carry the box's file id: the title is renumbered to it. The reader
/// cannot tell which shape the anchor means, so the comment on the box stays unattached. The
/// unchanged package is the positive control.
#[test]
fn a_shape_id_two_shapes_share_leaves_the_anchor_unattached() {
    let bytes = export(&titled_and_boxed());
    assert_eq!(import(&bytes).slides[0].comments[0].shape, Some(ShapeId(9)));

    let boxed = file_id(&bytes, "Box");
    let title = file_id(&bytes, "Title");
    let from = format!(r#"<p:cNvPr id="{title}" name="Title""#);
    let to = format!(r#"<p:cNvPr id="{boxed}" name="Title""#);
    let dup = rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let text = String::from_utf8_lossy(data);
            assert!(text.contains(&from), "the title's cNvPr is found");
            Some(text.replace(&from, &to).into_bytes())
        },
        &[],
    );
    let q = import(&dup);
    assert_eq!(q.slides[0].comments.len(), 1);
    assert_eq!(q.slides[0].comments[0].shape, None);
}

/// A content part the reader skips (its relationship is missing, so it is not a 3-D model it can
/// read) still holds its file id on the slide. Added after the box, it shares the box's id, so the
/// id names no single shape and the comment on the box stays unattached. The unchanged package is
/// the positive control.
#[test]
fn a_skipped_content_part_sharing_a_shape_id_leaves_the_anchor_unattached() {
    let bytes = export(&titled_and_boxed());
    assert_eq!(import(&bytes).slides[0].comments[0].shape, Some(ShapeId(9)));

    let boxed = file_id(&bytes, "Box");
    let part = format!(
        r#"<p:contentPart r:id="rIdMissing"><p:nvContentPartPr><p:cNvPr id="{boxed}" name="Part"/><p:cNvContentPartPr/><p:nvPr/></p:nvContentPartPr></p:contentPart></p:spTree>"#
    );
    let dup = rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let text = String::from_utf8_lossy(data);
            assert_eq!(text.matches("</p:spTree>").count(), 1, "the tree closes once");
            Some(text.replace("</p:spTree>", &part).into_bytes())
        },
        &[],
    );
    let q = import(&dup);
    assert_eq!(q.slides[0].comments.len(), 1);
    assert_eq!(q.slides[0].comments[0].shape, None);
}

/// The slide's `p:sldId` has no `id`, so the reader reads its file id as 0. An anchor naming
/// `sldId="0"` must not attach to that slide. The unchanged package (file id 256) is the positive
/// control.
#[test]
fn a_slide_without_a_file_id_owns_no_anchor() {
    let bytes = export(&titled_and_boxed());
    assert_eq!(import(&bytes).slides[0].comments[0].shape, Some(ShapeId(9)));

    let no_id = rewrite(
        &bytes,
        |name, data| {
            let text = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/presentation.xml" => {
                    assert!(text.contains(r#"<p:sldId id="256""#), "the slide id is found");
                    text.replace(r#"<p:sldId id="256""#, "<p:sldId").into_bytes()
                }
                _ if text.contains("ac:deMkLst") => text.replace(r#"sldId="256""#, r#"sldId="0""#).into_bytes(),
                _ => data.to_vec(),
            })
        },
        &[],
    );
    let q = import(&no_id);
    assert_eq!(q.slides[0].comments.len(), 1);
    assert_eq!(q.slides[0].comments[0].shape, None);
}

/// A malformed slide owner may still render, but a comment cannot point to its truncated or
/// clamped numeric id. The unchanged package is the positive control.
#[test]
fn a_malformed_slide_owner_id_does_not_attach() {
    let bytes = export(&titled_and_boxed());
    assert!(import(&bytes).slides[0].comments[0].shape.is_some());
    let boxed = file_id(&bytes, "Box");
    for (raw, target) in [("256.5", 256), ("4294967296", u32::MAX)] {
        let malformed = rewrite(
            &bytes,
            |name, data| {
                let text = String::from_utf8_lossy(data);
                Some(if name == "ppt/presentation.xml" {
                    assert!(text.contains(r#"<p:sldId id="256""#));
                    text.replace(r#"<p:sldId id="256""#, &format!(r#"<p:sldId id="{raw}""#)).into_bytes()
                } else {
                    data.to_vec()
                })
            },
            &[],
        );
        let anchor = format!(r#"<pc:docMk/><pc:sldMk sldId="{target}"/><ac:spMk id="{boxed}"/>"#);
        let q = import(&with_hand_anchor(&malformed, &anchor));
        assert_eq!(q.slides.len(), 1, "{raw}");
        assert!(q.slides[0].shapes.iter().any(|s| s.name == "Box"), "{raw}");
        assert_eq!(q.slides[0].comments.len(), 1, "{raw}");
        assert_eq!(q.slides[0].comments[0].shape, None, "{raw}");
    }
}

/// A malformed shape owner remains visible, but its truncated or clamped id cannot name it
/// in a comment anchor. The unchanged package is the positive control.
#[test]
fn a_malformed_shape_owner_id_does_not_attach() {
    let bytes = export(&titled_and_boxed());
    assert!(import(&bytes).slides[0].comments[0].shape.is_some());
    let boxed = file_id(&bytes, "Box");
    let old = format!(r#"<p:cNvPr id="{boxed}" name="Box""#);
    for (raw, target) in [(format!("{boxed}.5"), boxed), ("4294967296".to_string(), u32::MAX)] {
        let malformed = rewrite(
            &bytes,
            |name, data| {
                let text = String::from_utf8_lossy(data);
                Some(if name == "ppt/slides/slide1.xml" {
                    assert!(text.contains(&old));
                    text.replace(&old, &format!(r#"<p:cNvPr id="{raw}" name="Box""#)).into_bytes()
                } else {
                    data.to_vec()
                })
            },
            &[],
        );
        let anchor = format!(r#"<pc:docMk/><pc:sldMk sldId="256"/><ac:spMk id="{target}"/>"#);
        let q = import(&with_hand_anchor(&malformed, &anchor));
        assert!(q.slides[0].shapes.iter().any(|s| s.name == "Box"), "{raw}");
        assert_eq!(q.slides[0].comments.len(), 1, "{raw}");
        assert_eq!(q.slides[0].comments[0].shape, None, "{raw}");
    }
}

/// A drawing-element moniker needs its slide moniker right before it. Without one, or with the
/// slide moniker further back, the anchor names no shape of this slide.
#[test]
fn a_drawing_moniker_needs_its_slide_moniker_before_it() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    for anchor in [
        format!(r#"<ac:spMk id="{boxed}"/>"#),
        format!(r#"<pc:docMk/><ac:spMk id="{boxed}"/>"#),
        format!(r#"<pc:sldMk sldId="256"/><pc:docMk/><ac:spMk id="{boxed}"/>"#),
    ] {
        let q = import(&with_hand_anchor(&bytes, &anchor));
        assert_eq!(q.slides[0].comments[0].shape, None, "{anchor}");
    }
}

/// The terminal moniker names the kind the slide wrote the shape as. The box is a plain shape, so
/// a picture, group, connector, frame or ink moniker names no shape, while `ac:spMk` (the positive
/// control) attaches to it.
#[test]
fn a_wrong_kind_moniker_leaves_the_anchor_unattached() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    let chain = r#"<pc:docMk/><pc:sldMk sldId="256"/>"#;
    let control = import(&with_hand_anchor(&bytes, &format!(r#"{chain}<ac:spMk id="{boxed}"/>"#)));
    assert_eq!(control.slides[0].comments[0].shape, Some(ShapeId(9)));
    for kind in ["picMk", "grpSpMk", "cxnSpMk", "graphicFrameMk", "inkMk"] {
        let q = import(&with_hand_anchor(&bytes, &format!(r#"{chain}<ac:{kind} id="{boxed}"/>"#)));
        let b = &q.slides[0].comments;
        assert_eq!(b.len(), 1, "{kind}");
        assert_eq!(b[0].text, "Hand written");
        assert_eq!(b[0].shape, None, "{kind}");
    }
}

/// The anchor is exactly `pc:docMk`, `pc:sldMk`, then one drawing moniker. An extra, missing,
/// reordered or foreign-namespace chain child leaves the comment unattached, even though the
/// target names the box. The exact chain is the positive control.
#[test]
fn an_extra_or_reordered_chain_child_leaves_the_anchor_unattached() {
    let bytes = export(&titled_and_boxed());
    let boxed = file_id(&bytes, "Box");
    let target = format!(r#"<ac:spMk id="{boxed}"/>"#);
    let control = import(&with_hand_anchor(&bytes, &format!(r#"<pc:docMk/><pc:sldMk sldId="256"/>{target}"#)));
    assert_eq!(control.slides[0].comments[0].shape, Some(ShapeId(9)));
    let anchors = [
        format!(r#"<pc:docMk/><pc:docMk/><pc:sldMk sldId="256"/>{target}"#),
        format!(r#"<pc:docMk/><pc:sldMk sldId="256"/><pc:sldMk sldId="256"/>{target}"#),
        format!(r#"<pc:docMk/><pc:sldMk sldId="256"/>{target}<ac:spMk id="{boxed}"/>"#),
        format!(r#"<pc:sldMk sldId="256"/><pc:docMk/>{target}"#),
        format!(r#"<pc:docMk/>{target}"#),
        format!(r#"<x:docMk xmlns:x="urn:not-office"/><pc:sldMk sldId="256"/>{target}"#),
    ];
    for anchor in anchors {
        let q = import(&with_hand_anchor(&bytes, &anchor));
        let b = &q.slides[0].comments;
        assert_eq!(b.len(), 1, "{anchor}");
        assert_eq!(b[0].text, "Hand written");
        assert_eq!(b[0].shape, None, "{anchor}");
    }
}

/// A group and a media clip (written as a picture) each anchor with their own moniker and come
/// back on the shape they name.
#[test]
fn group_and_picture_anchors_name_their_own_moniker() {
    let mut p = deck();
    let video = p.add_media("clip.mp4", "video/mp4", b"video".to_vec()).unwrap();
    let xfrm = Xfrm::new(0.0, 0.0, 10.0, 10.0);
    let group = Shape {
        id: ShapeId(p.alloc_id().unwrap()),
        name: "Group".into(),
        kind: ShapeKind::Group { children: vec![], child: xfrm },
        xfrm: Some(xfrm),
        ..Default::default()
    };
    let clip = Shape {
        id: ShapeId(p.alloc_id().unwrap()),
        name: "Clip".into(),
        kind: ShapeKind::Media(MediaClip { media: video, video: true, ..Default::default() }),
        xfrm: Some(xfrm),
        ..Default::default()
    };
    let (g, c) = (group.id, clip.id);
    let s = Arc::make_mut(&mut p.slides[0]);
    s.shapes = vec![group, clip];
    s.comments = vec![
        Comment { author: "Ada".into(), text: "On the group".into(), shape: Some(g), ..Default::default() },
        Comment { author: "Bob".into(), text: "On the clip".into(), shape: Some(c), ..Default::default() },
    ];
    let bytes = export(&p);
    let xml = part(&bytes, MODERN);
    assert!(xml.contains("<ac:grpSpMk id=") && xml.contains("<ac:picMk id="), "{xml}");
    let q = import(&bytes);
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 2, "{b:?}");
    assert_eq!(b[0].shape, Some(g));
    assert_eq!(b[1].shape, Some(c));
}

/// A comment on a shape the slide does not write (a 3-D model whose media is missing, so nothing
/// is written for it) has no drawing element to name: it is written unattached, not against a
/// cNvPr id that is not on the slide.
#[test]
fn comment_on_an_unwritten_shape_is_unattached() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.shapes =
        vec![Shape { id: ShapeId(9), name: "Model".into(), kind: ShapeKind::Model3d { media: MediaId(999), poster: None }, ..Default::default() }];
    s.comments = vec![Comment { author: "Ada".into(), text: "On the model".into(), shape: Some(ShapeId(9)), ..Default::default() }];
    let bytes = export(&p);
    let xml = part(&bytes, MODERN);
    assert!(!xml.contains("<ac:deMkLst"), "{xml}");
    assert_eq!(xml.matches("p188:unknownAnchor").count(), 1, "{xml}");
    let q = import(&bytes);
    assert_eq!(q.slides[0].comments[0].shape, None);
}

/// An anchor to a shape the slide does not have stays unattached rather than naming a dangling
/// shape, and the comment itself is kept.
#[test]
fn comment_on_a_missing_shape_stays_unattached() {
    let mut p = deck();
    Arc::make_mut(&mut p.slides[0]).comments =
        vec![Comment { author: "Ada".into(), text: "Gone".into(), shape: Some(ShapeId(77)), ..Default::default() }];
    let q = import(&export(&p));
    let b = &q.slides[0].comments;
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].text, "Gone");
    assert_eq!(b[0].shape, None);
}

/// Every prefix an exported part uses is bound: PowerPoint refuses a package whose part is not
/// namespace-well-formed (the modern comments part once used `a:` without declaring it).
#[test]
fn every_written_xml_part_binds_its_prefixes() {
    let bytes = export(&deck());
    let pkg = craft_opc::Package::open(&bytes, &craft_pptx::LIMITS).unwrap();
    let mut modern = 0;
    for name in pkg.names().filter(|n| n.ends_with(".xml") || n.ends_with(".rels")) {
        modern += usize::from(name.contains("modernComment"));
        common::assert_prefixes_bound(name, pkg.get(name).unwrap());
    }
    assert!(modern > 0, "the deck should write a modern comments part");
}

#[test]
#[should_panic(expected = "unbound prefix on <a:t>")]
fn the_prefix_check_catches_an_unbound_prefix() {
    common::assert_prefixes_bound("x.xml", br#"<p:cmLst xmlns:p="urn:p"><p:cm><a:t/></p:cm></p:cmLst>"#);
}

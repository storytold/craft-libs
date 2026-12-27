//! Comment threads through PPTX: the modern part keeps replies and resolved state, the legacy
//! part stays readable, and a package with both imports every thread once.

use super::common;

use std::sync::Arc;

use common::{add_slide, export, import, part, rewrite};
use craft_pptx::{Comment, CommentExport, Plain, Presentation, Shape, ShapeId, export_as_with_comments};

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
    assert!(xml.contains("<ac:deMkLst><ac:spMkLst><ac:spMk id="), "{xml}");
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

//! Comments anchored inside footnotes and endnotes keep their ranges on read. All markup here is
//! synthetic, written from ECMA-376 §17.13.4 and §17.11.

use craft_wordmodel::para::{NoteKind, OBJ};
use craft_wordmodel::{Document, InlineObject};

use crate::fixtures::zip;

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const DOC_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="endnotes.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#;

fn note(tag: &str, mark: &str, comment: u32, text: &str) -> String {
    format!(
        r#"<w:{tag} w:id="1"><w:p><w:r><w:{mark}/></w:r><w:commentRangeStart w:id="{comment}"/><w:r><w:t xml:space="preserve"> {text}</w:t></w:r><w:commentRangeEnd w:id="{comment}"/><w:r><w:commentReference w:id="{comment}"/></w:r></w:p></w:{tag}>"#
    )
}

fn read_doc() -> Document {
    read_doc_with_note_relationships(true)
}

fn read_doc_with_note_relationships(with_note_relationships: bool) -> Document {
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p></w:body></w:document>"#
    );
    let footnotes = format!(r#"<w:footnotes {W_NS}>{}</w:footnotes>"#, note("footnote", "footnoteRef", 7, "Foot."));
    let endnotes = format!(r#"<w:endnotes {W_NS}>{}</w:endnotes>"#, note("endnote", "endnoteRef", 8, "End."));
    let comments = format!(
        r#"<w:comments {W_NS}><w:comment w:id="7" w:author="Ann" w:initials="A"><w:p><w:r><w:t>On the footnote</w:t></w:r></w:p></w:comment><w:comment w:id="8" w:author="Bob" w:initials="B"><w:p><w:r><w:t>On the endnote</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let doc_rels = if with_note_relationships {
        DOC_RELS
    } else {
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#
    };
    let bytes = zip(&[
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/footnotes.xml", footnotes.as_bytes()),
        ("word/endnotes.xml", endnotes.as_bytes()),
        ("word/comments.xml", comments.as_bytes()),
    ]);
    craft_docx::read(&bytes).unwrap()
}

#[test]
fn conventional_note_parts_are_read_without_relationships() {
    let d = read_doc_with_note_relationships(false);
    let body = d.body[0].as_para().unwrap();
    let refs: Vec<(NoteKind, u32)> = body
        .objects
        .iter()
        .filter_map(|o| match o {
            InlineObject::NoteRef { kind, id, .. } => Some((*kind, *id)),
            _ => None,
        })
        .collect();
    assert_eq!(refs.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(), [NoteKind::Footnote, NoteKind::Endnote]);
    for ((kind, id), wanted) in refs.into_iter().zip(["Foot.", "End."]) {
        let part = d.parts.get(&id).unwrap_or_else(|| panic!("missing {kind:?} part {id}"));
        let text = part.blocks[0].as_para().unwrap().plain_text();
        assert!(text.contains(wanted), "{kind:?}: {text:?}");
    }
}

/// comments.xml has to be read before the notes: a note's `w:commentRangeStart` resolves its id
/// against the comments already read, and was dropped when the notes came first.
#[test]
fn comment_ranges_inside_notes_are_kept() {
    let d = read_doc();
    let body = d.body[0].as_para().unwrap();
    let refs: Vec<(NoteKind, u32)> = body
        .objects
        .iter()
        .filter_map(|o| match o {
            InlineObject::NoteRef { kind, id, .. } => Some((*kind, *id)),
            _ => None,
        })
        .collect();
    assert_eq!(refs.len(), 2, "{:?}", body.objects);
    for ((kind, id), (author, text)) in refs.into_iter().zip([("Ann", " Foot."), ("Bob", " End.")]) {
        let p = d.parts.get(&id).unwrap().blocks[0].as_para().unwrap();
        let comment = match &p.objects[..] {
            [InlineObject::NoteRef { kind: k, id: n, .. }, InlineObject::CommentStart { id: c }, InlineObject::CommentEnd { id: e }]
                if *k == kind && *n == id && c == e =>
            {
                *c
            }
            o => panic!("{kind:?} {id}: {o:?}"),
        };
        assert_eq!(d.comments.get(&comment).unwrap().author, author);
        assert_eq!(p.text.chars().filter(|c| *c == OBJ).count(), 3);
        assert_eq!(p.plain_text(), text);
    }
}

#[test]
fn unanchored_comment_replies_get_parent_body_anchors() {
    use craft_wordmodel::{Block, CharProps, Comment, Paragraph, PartKind};
    let para_block = |p| std::sync::Arc::new(Block::Para(p));

    let mut d = Document::new();
    let c0 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Parent", CharProps::default()))]);
    let c1 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Reply", CharProps::default()))]);
    let c2 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Nested reply", CharProps::default()))]);
    d.comments.insert(0, Comment { author: "Ann".into(), part: c0, ..Default::default() });
    d.comments.insert(1, Comment { author: "Ben".into(), parent: Some(0), part: c1, ..Default::default() });
    d.comments.insert(2, Comment { author: "Cat".into(), parent: Some(1), part: c2, ..Default::default() });

    let mut p = Paragraph::with_text("Hello world.", CharProps::default());
    let start = p.text.find("world").unwrap();
    let end = start + "world".len();
    p.insert_object(end, InlineObject::CommentEnd { id: 0 }, &CharProps::default()).unwrap();
    p.insert_object(start, InlineObject::CommentStart { id: 0 }, &CharProps::default()).unwrap();
    d.body = vec![para_block(p)];

    let bytes = craft_docx::write(&d).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut doc_xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut doc_xml).unwrap();

    for id in [0, 1, 2] {
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 1, "start {id} in {doc_xml}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1, "end {id} in {doc_xml}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1, "ref {id} in {doc_xml}");
    }

    let r = craft_docx::read(&bytes).unwrap();
    let objs = &r.body[0].as_para().unwrap().objects;
    assert_eq!(
        objs,
        &[
            InlineObject::CommentStart { id: 0 },
            InlineObject::CommentStart { id: 1 },
            InlineObject::CommentStart { id: 2 },
            InlineObject::CommentEnd { id: 0 },
            InlineObject::CommentEnd { id: 1 },
            InlineObject::CommentEnd { id: 2 },
        ]
    );

    // Saving the already-anchored document again must not duplicate reply anchors.
    let bytes2 = craft_docx::write(&r).unwrap();
    let mut archive2 = zip::ZipArchive::new(std::io::Cursor::new(&bytes2)).unwrap();
    let mut doc_xml2 = String::new();
    std::io::Read::read_to_string(&mut archive2.by_name("word/document.xml").unwrap(), &mut doc_xml2).unwrap();
    for id in [0, 1, 2] {
        assert_eq!(doc_xml2.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 1);
        assert_eq!(doc_xml2.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1);
        assert_eq!(doc_xml2.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1);
    }
}

#[test]
fn unanchored_comment_replies_in_footnotes_get_anchors() {
    use craft_wordmodel::{Block, CharProps, Comment, Paragraph, PartKind};
    let para_block = |p| std::sync::Arc::new(Block::Para(p));

    let mut d = read_doc();
    let reply_part = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Footnote reply", CharProps::default()))]);
    d.comments.insert(9, Comment { author: "Cat".into(), parent: Some(7), part: reply_part, ..Default::default() });

    let bytes = craft_docx::write(&d).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut fn_xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/footnotes.xml").unwrap(), &mut fn_xml).unwrap();
    for id in [7, 9] {
        assert_eq!(fn_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 1, "start {id} in {fn_xml}");
        assert_eq!(fn_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1, "end {id} in {fn_xml}");
        assert_eq!(fn_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1, "ref {id} in {fn_xml}");
    }
}

#[test]
fn point_anchored_reply_stays_point_anchored_and_cycles_terminate() {
    use craft_wordmodel::{Block, CharProps, Comment, Paragraph, PartKind};
    let para_block = |p| std::sync::Arc::new(Block::Para(p));

    let mut d = Document::new();
    let c0 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Parent", CharProps::default()))]);
    let c1 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Point reply", CharProps::default()))]);
    let c2 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Child of point", CharProps::default()))]);
    let c3 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Cycle A", CharProps::default()))]);
    let c4 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Cycle B", CharProps::default()))]);
    d.comments.insert(0, Comment { author: "Ann".into(), part: c0, ..Default::default() });
    d.comments.insert(1, Comment { author: "Ben".into(), parent: Some(0), part: c1, ..Default::default() });
    d.comments.insert(2, Comment { author: "Cat".into(), parent: Some(1), part: c2, ..Default::default() });
    d.comments.insert(3, Comment { author: "Dan".into(), parent: Some(4), part: c3, ..Default::default() });
    d.comments.insert(4, Comment { author: "Eva".into(), parent: Some(3), part: c4, ..Default::default() });

    let mut p = Paragraph::with_text("Hello world.", CharProps::default());
    let start = p.text.find("world").unwrap();
    let end = start + "world".len();
    // Comment 1 is point-anchored at the end only (CommentEnd without CommentStart).
    p.insert_object(end, InlineObject::CommentEnd { id: 1 }, &CharProps::default()).unwrap();
    p.insert_object(end, InlineObject::CommentEnd { id: 0 }, &CharProps::default()).unwrap();
    p.insert_object(start, InlineObject::CommentStart { id: 0 }, &CharProps::default()).unwrap();
    d.body = vec![para_block(p)];

    let bytes = craft_docx::write(&d).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut doc_xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut doc_xml).unwrap();

    // Parent 0 keeps start + end; point-anchored 1 and its unanchored child 2 must not get a range start.
    assert_eq!(doc_xml.matches(r#"<w:commentRangeStart w:id="0"/>"#).count(), 1);
    assert_eq!(doc_xml.matches(r#"<w:commentRangeStart w:id="1"/>"#).count(), 0);
    assert_eq!(doc_xml.matches(r#"<w:commentRangeStart w:id="2"/>"#).count(), 0);
    for id in [0, 1, 2] {
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1, "end {id}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1, "ref {id}");
    }
    // Cyclic unanchored comments (3 <-> 4) emit no anchors.
    for id in [3, 4] {
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 0);
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 0);
    }
}

#[test]
fn orphaned_header_reply_inherits_body_anchor_while_exported_header_and_point_controls_keep_theirs() {
    use craft_wordmodel::{Block, CharProps, Comment, Paragraph, PartKind};
    let para_block = |p| std::sync::Arc::new(Block::Para(p));

    let mut d = Document::new();
    let c0 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Body parent", CharProps::default()))]);
    let c1 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Orphaned header reply", CharProps::default()))]);
    let c2 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Exported header reply", CharProps::default()))]);
    let c3 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Point reply in header", CharProps::default()))]);
    let c4 = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Unanchored child of point", CharProps::default()))]);
    d.comments.insert(0, Comment { author: "Ann".into(), part: c0, ..Default::default() });
    d.comments.insert(1, Comment { author: "Ben".into(), parent: Some(0), part: c1, ..Default::default() });
    d.comments.insert(2, Comment { author: "Cat".into(), parent: Some(0), part: c2, ..Default::default() });
    d.comments.insert(3, Comment { author: "Dan".into(), parent: Some(0), part: c3, ..Default::default() });
    d.comments.insert(4, Comment { author: "Eva".into(), parent: Some(3), part: c4, ..Default::default() });

    // Body holds parent 0.
    let mut body_p = Paragraph::with_text("Body target.", CharProps::default());
    let b_start = body_p.text.find("target").unwrap();
    let b_end = b_start + "target".len();
    body_p.insert_object(b_end, InlineObject::CommentEnd { id: 0 }, &CharProps::default()).unwrap();
    body_p.insert_object(b_start, InlineObject::CommentStart { id: 0 }, &CharProps::default()).unwrap();
    d.body = vec![para_block(body_p)];

    // Orphaned header (not referenced by any section) holds the only marker for reply 1.
    let mut orphan_p = Paragraph::with_text("Orphaned header.", CharProps::default());
    let o_start = orphan_p.text.find("header").unwrap();
    let o_end = o_start + "header".len();
    orphan_p.insert_object(o_end, InlineObject::CommentEnd { id: 1 }, &CharProps::default()).unwrap();
    orphan_p.insert_object(o_start, InlineObject::CommentStart { id: 1 }, &CharProps::default()).unwrap();
    let _orphan_hdr = d.add_part(PartKind::Header, vec![para_block(orphan_p)]);

    // Exported header holds full-range control 2 and point-anchored control 3 (end only).
    let mut hdr_p = Paragraph::with_text("Exported header.", CharProps::default());
    let h_start = hdr_p.text.find("header").unwrap();
    let h_end = h_start + "header".len();
    hdr_p.insert_object(h_end, InlineObject::CommentEnd { id: 3 }, &CharProps::default()).unwrap();
    hdr_p.insert_object(h_end, InlineObject::CommentEnd { id: 2 }, &CharProps::default()).unwrap();
    hdr_p.insert_object(h_start, InlineObject::CommentStart { id: 2 }, &CharProps::default()).unwrap();
    let exported_hdr = d.add_part(PartKind::Header, vec![para_block(hdr_p)]);
    d.last_section.headers.default = Some(exported_hdr);

    let bytes = craft_docx::write(&d).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut doc_xml = String::new();
    let mut hdr_xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut doc_xml).unwrap();
    std::io::Read::read_to_string(&mut archive.by_name("word/header1.xml").unwrap(), &mut hdr_xml).unwrap();
    assert!(archive.by_name("word/header2.xml").is_err(), "orphaned header must not be exported");

    // Body gets parent 0 and orphaned-header reply 1; exported header controls 2, 3, 4 stay out of body.
    for id in [0, 1] {
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 1, "doc start {id}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1, "doc end {id}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1, "doc ref {id}");
    }
    for id in [2, 3, 4] {
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 0, "doc unexpected start {id}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 0, "doc unexpected end {id}");
        assert_eq!(doc_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 0, "doc unexpected ref {id}");
    }

    // Exported header keeps full-range 2, point-anchored 3, and point-inherited child 4.
    assert_eq!(hdr_xml.matches(r#"<w:commentRangeStart w:id="2"/>"#).count(), 1);
    for id in [3, 4] {
        assert_eq!(hdr_xml.matches(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)).count(), 0, "hdr unexpected start {id}");
    }
    for id in [2, 3, 4] {
        assert_eq!(hdr_xml.matches(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#)).count(), 1, "hdr end {id}");
        assert_eq!(hdr_xml.matches(&format!(r#"<w:commentReference w:id="{id}"/>"#)).count(), 1, "hdr ref {id}");
    }

    // Round-trip read preserves all comments and their parent links.
    let reread = craft_docx::read(&bytes).unwrap();
    assert_eq!(reread.comments.len(), 5);
    assert_eq!(reread.comments[&1].parent, Some(0));
    assert_eq!(reread.comments[&2].parent, Some(0));
    assert_eq!(reread.comments[&3].parent, Some(0));
    assert_eq!(reread.comments[&4].parent, Some(3));
}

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

/// A document of one paragraph `body`, with comment 5 by Ann and its reply 6 by Bob.
fn commented(body: &str) -> Document {
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/><Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/></Relationships>"#;
    let doc = format!(r#"<w:document {W_NS}><w:body><w:p>{body}</w:p></w:body></w:document>"#);
    let w14 = r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;
    let comments = format!(
        r#"<w:comments {W_NS} {w14}><w:comment w:id="5" w:author="Ann"><w:p w14:paraId="00000001"><w:r><w:t>Why?</w:t></w:r></w:p></w:comment><w:comment w:id="6" w:author="Bob"><w:p w14:paraId="00000002"><w:r><w:t>Because</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let extended = r#"<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="00000001" w15:done="0"/><w15:commentEx w15:paraId="00000002" w15:paraIdParent="00000001" w15:done="0"/></w15:commentsEx>"#;
    let bytes = zip(&[
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/comments.xml", comments.as_bytes()),
        ("word/commentsExtended.xml", extended.as_bytes()),
    ]);
    craft_docx::read(&bytes).unwrap()
}

/// The marks of the first paragraph as text, "(" and ")" for a comment's start and end with the
/// first letter of its author.
fn marks(d: &Document) -> String {
    let p = d.body[0].as_para().unwrap();
    let mut objects = p.objects.iter();
    let author = |id: &u32| d.comments.get(id).unwrap().author.chars().next().unwrap();
    p.text
        .chars()
        .map(|c| match (c == OBJ).then(|| objects.next().unwrap()) {
            None => c.to_string(),
            Some(InlineObject::CommentStart { id }) => format!("({}", author(id)),
            Some(InlineObject::CommentEnd { id }) => format!("{})", author(id)),
            Some(o) => panic!("{o:?}"),
        })
        .collect()
}

/// LibreOffice writes a comment on a point as a reference with no range around it.
#[test]
fn a_comment_without_a_range_is_at_its_reference() {
    let run = |s: &str| format!(r#"<w:r><w:t>{s}</w:t></w:r>"#);
    let reference = |id: u32| format!(r#"<w:r><w:commentReference w:id="{id}"/></w:r>"#);
    let start = r#"<w:commentRangeStart w:id="5"/>"#;
    let d = commented(&[run("a"), reference(5), run("b")].concat());
    assert_eq!(marks(&d), "a(AA)b");
    assert_eq!(marks(&craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap()), "a(AA)b", "saved and opened again");
    // Its reply gets no range of its own: it is placed by the comment.
    assert_eq!(marks(&commented(&[run("a"), reference(5), reference(6), run("b")].concat())), "a(AA)B)b");
    // A range that starts and isn't ended ends at the reference, as before.
    assert_eq!(marks(&commented(&[run("a"), start.into(), run("b"), reference(5)].concat())), "a(AbA)");
    // A reference before the range has given the comment its place already: it is there once.
    let end = r#"<w:commentRangeEnd w:id="5"/>"#;
    assert_eq!(marks(&commented(&[run("a"), reference(5), start.into(), run("b"), end.into()].concat())), "a(AA)b");
}

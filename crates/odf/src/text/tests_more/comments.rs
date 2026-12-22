//! Comments (ODF 1.3 §14.1 `office:annotation`, §14.2 `office:annotation-end`): read into the
//! document's comments with their ranges, replies and resolved state, and written back.

use crate::text::tests::{NS_T, entry, package};
use crate::text::{export, import};
use craft_wordmodel::para::{InlineObject, OBJ, Paragraph, Run};
use craft_wordmodel::{Block, Comment, Document, Part, PartKind, StoryRef};
use std::sync::Arc;

const NS_C: &str = r#"xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;

fn body(xml: &str) -> Vec<u8> {
    package(
        &format!(r#"<office:document-content {NS_T} {NS_C}><office:body><office:text>{xml}</office:text></office:body></office:document-content>"#),
        None,
    )
}

/// Each comment: (author, initials, date, resolved, parent's text, its text, the text it covers).
type Summary = (String, String, String, bool, Option<String>, String, String);

fn text_of(d: &Document, part: u32) -> String {
    d.parts
        .get(&part)
        .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(OBJ, "")).collect::<Vec<_>>().join("|"))
        .unwrap_or_default()
}

/// The body text between each comment's start and end.
fn covered(d: &Document, id: u32) -> String {
    let mut out = String::new();
    let mut inside = false;
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        let offs = p.object_offsets();
        let mut last = 0;
        for (k, o) in p.objects.iter().enumerate() {
            let at = offs.get(k).copied().unwrap_or(0);
            if inside {
                out.push_str(&p.text[last..at].replace(OBJ, ""));
            }
            match o {
                InlineObject::CommentStart { id: i } if *i == id => inside = true,
                InlineObject::CommentEnd { id: i } if *i == id => inside = false,
                _ => {}
            }
            last = at + OBJ.len_utf8();
        }
        if inside {
            out.push_str(&p.text[last.min(p.text.len())..].replace(OBJ, ""));
            out.push('|');
        }
    }
    out
}

fn comments(d: &Document) -> Vec<Summary> {
    d.comments
        .iter()
        .map(|(id, c)| {
            let parent = c.parent.and_then(|p| d.comments.get(&p)).map(|p| text_of(d, p.part));
            (c.author.clone(), c.initials.clone(), c.date.clone(), c.resolved, parent, text_of(d, c.part), covered(d, *id))
        })
        .collect()
}

const COMMENTS: &str = concat!(
    r#"<text:p>Before <office:annotation office:name="c1"><dc:creator>Ada Lovelace</dc:creator><dc:date>2026-10-31T10:00:00</dc:date><meta:creator-initials>AL</meta:creator-initials><text:p>First comment.</text:p><text:p>Second line.</text:p></office:annotation>commented words<office:annotation-end office:name="c1"/> and"#,
    r#"<office:annotation loext:resolved="true"><dc:creator>Grace</dc:creator><dc:date>0000-00-00T00:00:00</dc:date><text:p>A point.</text:p></office:annotation> after.</text:p>"#,
);

#[test]
fn comments_open_with_their_ranges() {
    let d = import(&body(COMMENTS)).unwrap();
    let got = comments(&d);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got[0],
        (
            "Ada Lovelace".into(),
            "AL".into(),
            "2026-10-31T10:00:00Z".into(),
            false,
            None,
            "First comment.|Second line.".into(),
            "commented words".into()
        )
    );
    // A comment without a range covers nothing; LibreOffice's empty date is no date.
    assert_eq!(got[1], ("Grace".into(), String::new(), String::new(), true, None, "A point.".into(), String::new()));
    // The comment's text isn't body text.
    assert_eq!(d.plain_text(StoryRef::Body).trim(), "Before commented words and after.");
}

#[test]
fn a_comment_across_paragraphs_keeps_its_range() {
    let d = import(&body(r#"<text:p>a <office:annotation office:name="x"><dc:creator>A</dc:creator><text:p>c</text:p></office:annotation>one</text:p><text:p>two<office:annotation-end office:name="x"/> b</text:p>"#)).unwrap();
    let (id, _) = d.comments.iter().next().unwrap();
    assert_eq!(covered(&d, *id), "one|two");
}

#[test]
fn replies_follow_their_parent() {
    let xml = concat!(
        r#"<text:p><office:annotation office:name="p"><dc:creator>Ada</dc:creator><text:p>Question?</text:p></office:annotation>text<office:annotation-end office:name="p"/>"#,
        r#"<office:annotation loext:parent-name="p"><dc:creator>Alan</dc:creator><text:p>Answer.</text:p></office:annotation></text:p>"#,
    );
    let d = import(&body(xml)).unwrap();
    let got = comments(&d);
    assert_eq!(got.len(), 2);
    assert_eq!(got[1].4.as_deref(), Some("Question?"));
    assert_eq!(got[1].5, "Answer.");
    // A reply has no place in the text of its own.
    let reply_id = *d.comments.iter().find(|(_, c)| c.parent.is_some()).unwrap().0;
    let anchored = d
        .body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .any(|o| matches!(o, InlineObject::CommentStart { id } if *id == reply_id));
    assert!(!anchored);
}

#[test]
fn comments_round_trip() {
    let xml = concat!(
        r#"<text:p>Before <office:annotation office:name="c1"><dc:creator>Ada Lovelace</dc:creator><dc:date>2026-10-31T10:00:00</dc:date><meta:creator-initials>AL</meta:creator-initials><text:p>First comment.</text:p></office:annotation>commented</text:p><text:p>words<office:annotation-end office:name="c1"/>"#,
        r#"<office:annotation loext:parent-name="c1"><dc:creator>Alan</dc:creator><text:p>Reply.</text:p></office:annotation> and"#,
        r#"<office:annotation loext:resolved="true"><dc:creator>Grace</dc:creator><text:p>A point.</text:p></office:annotation> after.</text:p>"#,
    );
    let d = import(&body(xml)).unwrap();
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(comments(&back), comments(&d));
    assert_eq!(back.plain_text(StoryRef::Body), d.plain_text(StoryRef::Body));
}

#[test]
fn unmatched_and_hostile_comments_do_not_panic() {
    for xml in [
        // An end without a start, a start whose end never comes, a nested annotation.
        r#"<text:p>a<office:annotation-end office:name="nope"/>b</text:p>"#.to_string(),
        r#"<text:p>a<office:annotation office:name="open"><text:p>c</text:p></office:annotation>b</text:p>"#.to_string(),
        r#"<text:p><office:annotation><text:p>x<office:annotation><text:p>y</text:p></office:annotation></text:p></office:annotation></text:p>"#
            .to_string(),
        r#"<text:p><office:annotation><dc:creator>"#.to_string(),
        format!(r#"<text:p><office:annotation><dc:creator>{}</dc:creator><text:p>long</text:p></office:annotation></text:p>"#, "n".repeat(100_000)),
        r#"<text:p><office:annotation loext:parent-name="missing"><text:p>orphan</text:p></office:annotation></text:p>"#.to_string(),
    ] {
        let d = import(&body(&xml)).unwrap();
        let again = import(&export(&d).unwrap()).unwrap();
        // Every comment kept is whole: its story exists and its range closes.
        for (id, c) in &again.comments {
            assert!(again.parts.contains_key(&c.part), "{xml}");
            let starts = again
                .body
                .iter()
                .filter_map(|b| b.as_para())
                .flat_map(|p| p.objects.iter())
                .filter(|o| matches!(o, InlineObject::CommentStart { id: i } if i == id))
                .count();
            let ends = again
                .body
                .iter()
                .filter_map(|b| b.as_para())
                .flat_map(|p| p.objects.iter())
                .filter(|o| matches!(o, InlineObject::CommentEnd { id: i } if i == id))
                .count();
            assert_eq!(starts, ends, "{xml}");
        }
    }
}

#[test]
fn a_reply_to_a_reply_is_kept() {
    let xml = concat!(
        r#"<text:p><office:annotation office:name="a"><dc:creator>A</dc:creator><text:p>Root</text:p></office:annotation>x<office:annotation-end office:name="a"/>"#,
        r#"<office:annotation office:name="b" loext:parent-name="a"><dc:creator>B</dc:creator><text:p>Reply</text:p></office:annotation>"#,
        r#"<office:annotation loext:parent-name="b"><dc:creator>C</dc:creator><text:p>Reply to reply</text:p></office:annotation></text:p>"#,
    );
    let d = import(&body(xml)).unwrap();
    assert_eq!(d.comments.len(), 3);
    // LibreOffice's threads are flat: every reply answers the comment that starts them.
    let back = import(&export(&d).unwrap()).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[2].4.as_deref(), Some("Root"));
    assert_eq!(got[2].5, "Reply to reply");
}

fn comment_part(d: &mut Document, next_part: &mut u32, text: &str) -> u32 {
    let id = *next_part;
    *next_part += 1;
    let p = Paragraph { text: text.to_string(), runs: vec![Run { len: text.len(), props: Default::default() }], ..Default::default() };
    d.parts.insert(id, Part { kind: PartKind::Comment, blocks: vec![Arc::new(Block::Para(p))], ..Default::default() });
    id
}

#[test]
fn replies_are_written_after_parent_end_in_order() {
    let mut d = Document::default();
    let mut next_part = 1;
    let p_part = comment_part(&mut d, &mut next_part, "Parent");
    let r1_part = comment_part(&mut d, &mut next_part, "Reply one");
    let r2_part = comment_part(&mut d, &mut next_part, "Reply two");
    let r3_part = comment_part(&mut d, &mut next_part, "Nested reply");
    d.comments.insert(0, Comment { author: "Alice".into(), part: p_part, ..Default::default() });
    d.comments.insert(1, Comment { author: "Bob".into(), parent: Some(0), part: r1_part, ..Default::default() });
    d.comments.insert(2, Comment { author: "Cara".into(), parent: Some(0), part: r2_part, ..Default::default() });
    d.comments.insert(3, Comment { author: "Dan".into(), parent: Some(1), part: r3_part, ..Default::default() });

    let txt = format!("One {OBJ}word{OBJ} here.");
    let body_p = Paragraph {
        runs: vec![Run { len: txt.len(), props: Default::default() }],
        text: txt,
        objects: vec![InlineObject::CommentStart { id: 0 }, InlineObject::CommentEnd { id: 0 }],
        ..Default::default()
    };
    d.body.push(Arc::new(Block::Para(body_p)));

    let odt = export(&d).unwrap();
    let xml = entry(&odt, "content.xml");
    let start = xml.find(r#"office:name="__Annotation__0""#).unwrap();
    let word = xml.find("word<office:annotation-end").unwrap();
    let end = xml.find(r#"<office:annotation-end office:name="__Annotation__0"/>"#).unwrap();
    let r1 = xml.find("Reply one").unwrap();
    let r2 = xml.find("Reply two").unwrap();
    let r3 = xml.find("Nested reply").unwrap();
    assert!(start < word && word < end, "{xml}");
    assert!(end < r1 && r1 < r2 && r2 < r3, "{xml}");

    let back = import(&odt).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!(got[0].6, "word");
    for row in &got[1..] {
        assert_eq!(row.4.as_deref(), Some("Parent"));
    }
}

#[test]
fn cross_paragraph_comment_writes_replies_after_end_paragraph() {
    let mut d = Document::default();
    let mut next_part = 1;
    let p_part = comment_part(&mut d, &mut next_part, "Across");
    let r_part = comment_part(&mut d, &mut next_part, "After end");
    d.comments.insert(0, Comment { author: "Alice".into(), part: p_part, ..Default::default() });
    d.comments.insert(1, Comment { author: "Bob".into(), parent: Some(0), part: r_part, ..Default::default() });

    let t1 = format!("Start {OBJ}here");
    let p1 = Paragraph {
        runs: vec![Run { len: t1.len(), props: Default::default() }],
        text: t1,
        objects: vec![InlineObject::CommentStart { id: 0 }],
        ..Default::default()
    };
    let t2 = format!("and{OBJ} end");
    let p2 = Paragraph {
        runs: vec![Run { len: t2.len(), props: Default::default() }],
        text: t2,
        objects: vec![InlineObject::CommentEnd { id: 0 }],
        ..Default::default()
    };
    d.body.push(Arc::new(Block::Para(p1)));
    d.body.push(Arc::new(Block::Para(p2)));

    let odt = export(&d).unwrap();
    let xml = entry(&odt, "content.xml");
    let end = xml.find(r#"<office:annotation-end office:name="__Annotation__0"/>"#).unwrap();
    let reply = xml.find(r#"loext:parent-name="__Annotation__0""#).unwrap();
    let first_p_end = xml.find("</text:p>\n<text:p").unwrap();
    assert!(first_p_end < end && end < reply, "{xml}");

    let back = import(&odt).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0].6, "here|and");
    assert_eq!(got[1].4.as_deref(), Some("Across"));
    assert_eq!(got[1].5, "After end");
}

#[test]
fn comment_ending_in_covered_cell_preserves_replies() {
    use craft_wordmodel::props::{CellProps, VMerge};
    use craft_wordmodel::table::{Cell, Row, Table};

    let mut d = Document::default();
    let mut next_part = 1;
    let p_part = comment_part(&mut d, &mut next_part, "Merged root");
    let r_part = comment_part(&mut d, &mut next_part, "Merged reply");
    d.comments.insert(0, Comment { author: "Alice".into(), part: p_part, ..Default::default() });
    d.comments.insert(1, Comment { author: "Bob".into(), parent: Some(0), part: r_part, ..Default::default() });

    let t1 = format!("Start {OBJ}here");
    let p1 = Paragraph {
        runs: vec![Run { len: t1.len(), props: Default::default() }],
        text: t1,
        objects: vec![InlineObject::CommentStart { id: 0 }],
        ..Default::default()
    };
    let t2 = format!("hidden{OBJ}");
    let p2 = Paragraph {
        runs: vec![Run { len: t2.len(), props: Default::default() }],
        text: t2,
        objects: vec![InlineObject::CommentEnd { id: 0 }],
        ..Default::default()
    };
    let table = Table {
        grid: vec![200.0],
        rows: vec![
            Row {
                cells: vec![Cell {
                    props: CellProps { span: 1, vmerge: VMerge::Restart, ..Default::default() },
                    blocks: vec![Arc::new(Block::Para(p1))],
                    ..Default::default()
                }],
                ..Default::default()
            },
            Row {
                cells: vec![Cell {
                    props: CellProps { span: 1, vmerge: VMerge::Continue, ..Default::default() },
                    blocks: vec![Arc::new(Block::Para(p2))],
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    d.body.push(Arc::new(Block::Table(table)));

    let odt = export(&d).unwrap();
    let xml = entry(&odt, "content.xml");
    assert!(xml.contains("Merged root"), "{xml}");
    assert!(xml.contains("Merged reply"), "{xml}");

    let back = import(&odt).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1].4.as_deref(), Some("Merged root"));
    assert_eq!(got[1].5, "Merged reply");
}

#[test]
fn table_cell_comment_writes_replies_after_parent_end() {
    use craft_wordmodel::props::CellProps;
    use craft_wordmodel::table::{Cell, Row, Table};

    let mut d = Document::default();
    let mut next_part = 1;
    let p_part = comment_part(&mut d, &mut next_part, "Cell root");
    let r_part = comment_part(&mut d, &mut next_part, "Cell reply");
    d.comments.insert(0, Comment { author: "Alice".into(), part: p_part, ..Default::default() });
    d.comments.insert(1, Comment { author: "Bob".into(), parent: Some(0), part: r_part, ..Default::default() });

    let txt = format!("In {OBJ}cell{OBJ}.");
    let p = Paragraph {
        runs: vec![Run { len: txt.len(), props: Default::default() }],
        text: txt,
        objects: vec![InlineObject::CommentStart { id: 0 }, InlineObject::CommentEnd { id: 0 }],
        ..Default::default()
    };
    let table = Table {
        grid: vec![200.0],
        rows: vec![Row {
            cells: vec![Cell { props: CellProps { span: 1, ..Default::default() }, blocks: vec![Arc::new(Block::Para(p))], ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    };
    d.body.push(Arc::new(Block::Table(table)));

    let odt = export(&d).unwrap();
    let xml = entry(&odt, "content.xml");
    let end = xml.find(r#"<office:annotation-end office:name="__Annotation__0"/>"#).unwrap();
    let reply = xml.find("Cell reply").unwrap();
    assert!(end < reply, "{xml}");

    let back = import(&odt).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1].4.as_deref(), Some("Cell root"));
    assert_eq!(got[1].5, "Cell reply");
}

#[test]
fn page_numbering_change_with_cross_paragraph_comment_exports() {
    let xml = concat!(
        r#"<text:p>Before <office:annotation office:name="c1"><dc:creator>Ada</dc:creator><text:p>Root</text:p></office:annotation>"#,
        r#"<office:annotation loext:parent-name="c1"><dc:creator>Bob</dc:creator><text:p>Reply</text:p></office:annotation>here</text:p>"#,
        r#"<text:p>there<office:annotation-end office:name="c1"/> after.</text:p>"#,
    );
    let mut d = import(&body(xml)).unwrap();
    d.last_section.page_num_start = Some(5);

    for saved in [export(&d).unwrap(), crate::text::export_template(&d).unwrap()] {
        let content = entry(&saved, "content.xml");
        let start = content.find(r#"office:name="__Annotation__wc0""#).unwrap();
        let end = content.find(r#"<office:annotation-end office:name="__Annotation__wc0"/>"#).unwrap();
        let reply = content.find(r#"loext:parent-name="__Annotation__wc0""#).unwrap();
        assert!(start < end && end < reply, "{content}");
        assert!(!content.contains(r#"office:name="c1""#), "{content}");

        let back = import(&saved).unwrap();
        let got = comments(&back);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].6, "here|there");
        assert_eq!(got[1].4.as_deref(), Some("Root"));
        assert_eq!(got[1].5, "Reply");
        assert_eq!(back.last_section.page_num_start, Some(5));
    }
}

#[test]
fn section_two_page_numbering_change_with_cross_paragraph_comment_exports() {
    let xml = concat!(
        r#"<text:p>Before <office:annotation office:name="c1"><dc:creator>Ada</dc:creator><text:p>Root</text:p></office:annotation>"#,
        r#"<office:annotation loext:parent-name="c1"><dc:creator>Bob</dc:creator><text:p>Reply</text:p></office:annotation>here</text:p>"#,
        r#"<text:p>there<office:annotation-end office:name="c1"/> after.</text:p>"#,
    );
    let mut d = import(&body(xml)).unwrap();
    if let Some(Block::Para(p)) = d.body.first_mut().map(Arc::make_mut) {
        p.section = Some(Box::new(d.last_section.clone()));
    }
    d.last_section.page_num_start = Some(7);

    let saved = export(&d).unwrap();
    let content = entry(&saved, "content.xml");
    let start = content.find(r#"office:name="__Annotation__wc0""#).unwrap();
    let end = content.find(r#"<office:annotation-end office:name="__Annotation__wc0"/>"#).unwrap();
    let reply = content.find(r#"loext:parent-name="__Annotation__wc0""#).unwrap();
    assert!(start < end && end < reply, "{content}");
    assert!(!content.contains(r#"office:name="c1""#), "{content}");
}

#[test]
fn duplicate_annotation_name_with_edited_start_exports() {
    let xml = concat!(
        r#"<text:p>A <office:annotation office:name="c1"><dc:creator>Ada</dc:creator><text:p>Root</text:p></office:annotation>"#,
        r#"<office:annotation loext:parent-name="c1"><dc:creator>Bob</dc:creator><text:p>Reply</text:p></office:annotation>one</text:p>"#,
        r#"<text:p>B <office:annotation office:name="c1"><dc:creator>Cara</dc:creator><text:p>Second</text:p></office:annotation>two</text:p>"#,
        r#"<text:p>three<office:annotation-end office:name="c1"/> end</text:p>"#,
    );
    let mut d = import(&body(xml)).unwrap();
    if let Some(Block::Para(p)) = d.body.first_mut().map(Arc::make_mut) {
        p.props.style = Some("Edited".into());
        p.touch();
    }

    let saved = export(&d).unwrap();
    let content = entry(&saved, "content.xml");
    let end = content.find(r#"<office:annotation-end office:name="__Annotation__wc0"/>"#).unwrap();
    let reply = content.find(r#"loext:parent-name="__Annotation__wc0""#).unwrap();
    assert!(end < reply, "{content}");

    let back = import(&saved).unwrap();
    assert_eq!(back.comments.len(), 3);
}

#[test]
fn deep_note_in_table_comment_writes_reply_after_end() {
    use craft_wordmodel::para::NoteKind;
    use craft_wordmodel::props::CellProps;
    use craft_wordmodel::table::{Cell, Row, Table};

    let mut d = Document::default();
    let mut next_part = 10;
    let p_part = comment_part(&mut d, &mut next_part, "Deep root");
    let r_part = comment_part(&mut d, &mut next_part, "Deep reply");
    d.comments.insert(0, Comment { author: "Alice".into(), part: p_part, ..Default::default() });
    d.comments.insert(1, Comment { author: "Bob".into(), parent: Some(0), part: r_part, ..Default::default() });

    let txt = format!("In {OBJ}deep{OBJ} cell.");
    let leaf = Paragraph {
        runs: vec![Run { len: txt.len(), props: Default::default() }],
        text: txt,
        objects: vec![InlineObject::CommentStart { id: 0 }, InlineObject::CommentEnd { id: 0 }],
        ..Default::default()
    };
    let leaf_table = Table {
        grid: vec![200.0],
        rows: vec![Row {
            cells: vec![Cell { props: CellProps { span: 1, ..Default::default() }, blocks: vec![Arc::new(Block::Para(leaf))], ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    };
    d.parts.insert(100, Part { kind: PartKind::Footnote, blocks: vec![Arc::new(Block::Table(leaf_table))], ..Default::default() });
    let host = Paragraph {
        text: OBJ.to_string(),
        runs: vec![Run { len: OBJ.len_utf8(), props: Default::default() }],
        objects: vec![InlineObject::NoteRef { kind: NoteKind::Footnote, id: 100, custom: String::new() }],
        ..Default::default()
    };
    // Nest the note inside 7 tables: a collector adding depth per note reaches MAX_DEPTH (8) and
    // skips the table inside the note, whereas resetting note bodies to depth 1 matches the writer.
    let mut inner: Vec<Arc<Block>> = vec![Arc::new(Block::Para(host))];
    for _ in 0..7 {
        let table = Table {
            grid: vec![200.0],
            rows: vec![Row {
                cells: vec![Cell { props: CellProps { span: 1, ..Default::default() }, blocks: inner, ..Default::default() }],
                ..Default::default()
            }],
            ..Default::default()
        };
        inner = vec![Arc::new(Block::Table(table))];
    }
    d.body = inner;

    let saved = export(&d).unwrap();
    let content = entry(&saved, "content.xml");
    let end = content.find(r#"<office:annotation-end office:name="__Annotation__0"/>"#).unwrap();
    let reply = content.find("Deep reply").unwrap();
    assert!(end < reply, "{content}");
}

#[test]
fn regenerated_root_with_end_in_unchanged_note_body_preserves_reply() {
    let xml = concat!(
        r#"<text:p>Start <office:annotation office:name="c1"><dc:creator>Ada</dc:creator><text:p>Root</text:p></office:annotation>"#,
        r#"<office:annotation loext:parent-name="c1"><dc:creator>Bob</dc:creator><text:p>Reply</text:p></office:annotation>here</text:p>"#,
        r#"<text:p>Host<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body>"#,
        r#"<text:p>Note end<office:annotation-end office:name="c1"/>.</text:p>"#,
        r#"</text:note-body></text:note></text:p>"#,
    );
    let mut d = import(&body(xml)).unwrap();
    if let Some(Block::Para(p)) = d.body.first_mut().map(Arc::make_mut) {
        p.props.style = Some("Edited".into());
        p.touch();
    }

    let saved = export(&d).unwrap();
    let content = entry(&saved, "content.xml");
    let start = content.find(r#"office:name="__Annotation__wc0""#).unwrap();
    let end = content.rfind(r#"<office:annotation-end office:name="__Annotation__wc0"/>"#).unwrap();
    let reply = content.find(r#"loext:parent-name="__Annotation__wc0""#).unwrap();
    let note_start = content.find("<text:note ").unwrap();
    assert!(start < reply && reply < note_start && note_start < end, "{content}");
    assert!(!content.contains(r#"office:name="c1""#), "{content}");

    let back = import(&saved).unwrap();
    let got = comments(&back);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1].4.as_deref(), Some("Root"));
    assert_eq!(got[1].5, "Reply");
}

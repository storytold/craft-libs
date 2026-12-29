//! Footnotes and endnotes (ODF 1.3 §6.3 `text:note`): read into note stories, written back.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::para::{InlineObject, NoteKind, OBJ, Paragraph, Run};
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Document, PartKind};

fn body(xml: &str) -> Vec<u8> {
    package(
        &format!(r#"<office:document-content {NS_T}><office:body><office:text>{xml}</office:text></office:body></office:document-content>"#),
        None,
    )
}

/// Every note referenced from the body, in order: (kind, custom mark, the note's text).
fn notes(d: &Document) -> Vec<(NoteKind, String, String)> {
    let mut out = Vec::new();
    for b in d.body.iter() {
        let Some(p) = b.as_para() else { continue };
        for o in &p.objects {
            if let InlineObject::NoteRef { kind, id, custom } = o {
                let part = d.parts.get(id).expect("the note's story");
                assert_eq!(part.kind, if *kind == NoteKind::Footnote { PartKind::Footnote } else { PartKind::Endnote });
                let text = part.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(OBJ, "")).collect::<Vec<_>>().join("|");
                out.push((*kind, custom.clone(), text.trim().to_string()));
            }
        }
    }
    out
}

const NOTES: &str = concat!(
    r#"<text:p>Text<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p text:style-name="Footnote">The footnote body.</text:p></text:note-body></text:note>"#,
    r#" and<text:note text:id="ftn2" text:note-class="endnote"><text:note-citation>i</text:note-citation><text:note-body><text:p>End one.</text:p><text:p>End two.</text:p></text:note-body></text:note>"#,
    r#" a mark<text:note text:id="ftn3" text:note-class="footnote"><text:note-citation text:label="*">*</text:note-citation><text:note-body><text:p>Starred.</text:p></text:note-body></text:note>.</text:p>"#,
    "<text:p>After.</text:p>"
);

#[test]
fn notes_open_as_note_stories() {
    let d = import(&body(NOTES)).unwrap();
    assert_eq!(
        notes(&d),
        [
            (NoteKind::Footnote, String::new(), "The footnote body.".to_string()),
            (NoteKind::Endnote, String::new(), "End one.|End two.".to_string()),
            (NoteKind::Footnote, "*".to_string(), "Starred.".to_string()),
        ]
    );
    // The citation numbers are not text; the paragraph goes on after each note.
    let p = d.body[0].as_para().unwrap();
    assert_eq!(p.text.replace(OBJ, "#"), "Text# and# a mark#.");
    assert_eq!(d.body[1].as_para().unwrap().text, "After.");
    // As Word's: the reference is in the reference style, the note's text in the note style and
    // starts with its own mark.
    let first = d.parts.values().find(|p| p.kind == PartKind::Footnote).unwrap();
    let np = first.blocks[0].as_para().unwrap();
    assert_eq!(np.props.style.as_deref(), Some("FootnoteText"));
    assert!(matches!(np.objects.first(), Some(InlineObject::NoteRef { .. })));
    assert_eq!(p.runs.iter().filter(|r| r.props.style.as_deref() == Some("FootnoteReference")).count(), 2);
}

#[test]
fn notes_round_trip() {
    let d = import(&body(NOTES)).unwrap();
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(notes(&back), notes(&d));
    assert_eq!(back.body[0].as_para().unwrap().text, d.body[0].as_para().unwrap().text);
    // Saving again changes nothing more.
    assert_eq!(notes(&import(&export(&back).unwrap()).unwrap()), notes(&d));
}

#[test]
fn a_note_starting_with_a_tab_keeps_it() {
    // ONLYOFFICE's notes start with a tab after the number: written back with it, and only the
    // space WordCraft puts after the mark is left out.
    let xml = r#"<text:p>A<text:note text:id="n1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p><text:span/><text:tab/>Lorem</text:p></text:note-body></text:note> and<text:note text:id="n2" text:note-class="footnote"><text:note-citation>2</text:note-citation><text:note-body><text:p>Plain</text:p></text:note-body></text:note>.</text:p>"#;
    let d = import(&body(xml)).unwrap();
    let c = crate::text::tests::content_of(&export(&d).unwrap());
    assert!(c.contains("<text:tab/>Lorem"), "{c}");
    assert!(c.contains(">Plain<") && !c.contains("> Plain"), "{c}");
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(notes(&back), notes(&d));
}

#[test]
fn a_note_keeps_formatting_and_the_text_around_it() {
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="B" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles><office:body><office:text><text:list><text:list-item><text:p><text:span text:style-name="B">bold<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>in <text:span text:style-name="B">note</text:span></text:p></text:note-body></text:note> still bold</text:span></text:p></text:list-item></text:list></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, None)).unwrap();
    let p = d.body[0].as_para().unwrap();
    assert!(p.props.numbering.is_some(), "the list survives the note");
    let tail = p.runs.last().unwrap();
    assert_eq!(tail.props.bold, Some(true));
    assert_eq!(p.text.replace(OBJ, "#"), "bold# still bold");
    let note = d.parts.values().find(|p| p.kind == PartKind::Footnote).unwrap().blocks[0].as_para().unwrap().clone();
    assert!(note.runs.iter().any(|r| r.props.bold == Some(true)));
    assert!(note.props.numbering.is_none(), "the body's list doesn't reach into the note");
}

#[test]
fn hostile_notes_do_not_panic() {
    let deep = "<text:note><text:note-body><text:p>".repeat(200);
    for xml in [
        "<text:p>a<text:note>".to_string(),
        "<text:p>a<text:note><text:note-body><text:p>b".to_string(),
        "<text:p><text:note><text:note-body><text:p>x<text:note><text:note-body><text:p>y</text:p></text:note-body></text:note></text:p></text:note-body></text:note></text:p>".to_string(),
        format!("<text:p>{deep}</text:p>"),
        "<text:note><text:note-body><text:p>outside a paragraph</text:p></text:note-body></text:note>".to_string(),
        "<text:p><text:note><text:note-citation text:label=\"a very long label that goes on and on\">x</text:note-citation></text:note></text:p>".to_string(),
    ] {
        let d = import(&body(&xml)).unwrap();
        let _ = export(&d).unwrap();
    }
}

#[test]
fn a_note_inside_a_table_cell_is_kept() {
    let xml = r#"<table:table><table:table-column/><table:table-row><table:table-cell><text:p>cell<text:note text:note-class="endnote"><text:note-citation>i</text:note-citation><text:note-body><text:p>cell note</text:p></text:note-body></text:note></text:p></table:table-cell></table:table-row></table:table>"#;
    let d = import(&body(xml)).unwrap();
    let back = import(&export(&d).unwrap()).unwrap();
    let ends: Vec<_> = back.parts.values().filter(|p| p.kind == PartKind::Endnote).collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].blocks[0].as_para().unwrap().text.replace(OBJ, "").trim(), "cell note");
}

#[test]
fn citations_number_footnotes_and_endnotes_apart() {
    let d = import(&body(NOTES)).unwrap();
    let xml = crate::text::tests::content_of(&export(&d).unwrap());
    let citations: Vec<&str> =
        xml.split("<text:note-citation").skip(1).filter_map(|c| c.split_once('>')).map(|(_, rest)| rest.split('<').next().unwrap_or("")).collect();
    assert_eq!(citations, ["1", "i", "*"]);
}

#[test]
fn a_note_cut_off_by_the_end_of_the_file_keeps_its_paragraph() {
    // Truncated XML: no end for the note, its paragraph or the body.
    let content = format!(r#"<office:document-content {NS_T}><office:body><office:text><text:p>before<text:note><text:note-body><text:p>in note"#);
    let d = import(&package(&content, None)).unwrap();
    assert_eq!(d.body[0].as_para().unwrap().text.replace(OBJ, "#"), "before#");
    assert_eq!(notes(&d), [(NoteKind::Footnote, String::new(), "in note".to_string())]);
}

#[test]
fn a_footnote_keeps_its_text_beside_a_footer() {
    // The footer and the note are both stories of their own: neither takes the other's place.
    let styles = format!(
        r#"<office:document-styles {}><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"><style:footer><text:p>Footer text</text:p></style:footer></style:master-page></office:master-styles></office:document-styles>"#,
        crate::text::tests::NS_T
    );
    let content = format!(
        r#"<office:document-content {}><office:body><office:text><text:p>Body<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>The note.</text:p></text:note-body></text:note> after.</text:p></office:text></office:body></office:document-content>"#,
        crate::text::tests::NS_T
    );
    let d = import(&crate::text::tests::package(&content, Some(&styles))).unwrap();
    // A story's text, without the note's own mark.
    let text = |id: u32| {
        d.parts
            .get(&id)
            .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.replace(craft_wordmodel::para::OBJ, "")).collect::<String>())
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let note = d.body[0].as_para().unwrap().objects.iter().find_map(|o| match o {
        craft_wordmodel::para::InlineObject::NoteRef { id, .. } => Some(*id),
        _ => None,
    });
    assert_eq!(note.map(text).as_deref(), Some("The note."));
    assert_eq!(d.last_section.footers.default.map(text).as_deref(), Some("Footer text"));
}

#[test]
fn custom_note_mark_is_written_once() {
    // A DOCX read leaves a custom note mark as literal text at the start of the note's own story
    // (there is no NoteRef object there); the reference in the text carries it as `custom`.
    // Exporting to ODT must not copy that mark into the note body as well as the citation label
    // (storytold/wordcraft#7126). Here the mark is its own run in the note-reference style, as
    // Word writes it.
    let mut d = Document::new();
    let mut story = Paragraph::with_text("#Custom body", CharProps::default());
    let mark = CharProps { style: Some("FootnoteReference".into()), ..CharProps::default() };
    story.runs = vec![Run { len: 1, props: mark }, Run { len: 11, props: CharProps::default() }];
    let note = d.add_part(PartKind::Footnote, vec![std::sync::Arc::new(Block::Para(story))]);
    let mut p = Paragraph::with_text("ref", CharProps::default());
    p.insert_object(p.text.len(), InlineObject::NoteRef { kind: NoteKind::Footnote, id: note, custom: "#".into() }, &CharProps::default()).unwrap();
    d.body = vec![std::sync::Arc::new(Block::Para(p))];

    let saved = export(&d).unwrap();
    let c = crate::text::tests::content_of(&saved);
    // The mark is still the citation label (ODF `text:label`); it must not also lead the body.
    assert!(c.contains("<text:note-citation text:label=\"#\">#</text:note-citation>"), "{c}");
    let back = import(&saved).unwrap();
    let ns = notes(&back);
    assert_eq!(ns.len(), 1);
    assert_eq!(ns[0].0, NoteKind::Footnote);
    assert_eq!(ns[0].1, "#");
    assert!(!ns[0].2.starts_with('#'), "the note body duplicates the custom mark: {:?}", ns[0].2);
    assert_eq!(ns[0].2, "Custom body");
}

/// Word's notes have the space after their number in their text, and a Word document's ODT says
/// LibreOffice is to add no gap of its own: the space has to be there, once.
#[test]
fn a_word_documents_note_keeps_the_space_after_its_number() {
    let note = |text: &str, custom: &str| {
        let mut d = Document::new();
        let id = d.add_part(PartKind::Footnote, vec![std::sync::Arc::new(Block::Para(Paragraph::with_text(text, CharProps::default())))]);
        let mut p = Paragraph::with_text("ref", CharProps::default());
        let reference = InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: custom.into() };
        p.insert_object(p.text.len(), reference, &CharProps::default()).unwrap();
        d.body = vec![std::sync::Arc::new(Block::Para(p))];
        d
    };
    let spaces = |d: &Document| {
        let c = crate::text::tests::content_of(&crate::text::tests::export_model(d).unwrap());
        let body = c.split("<text:note-body>").nth(1).and_then(|b| b.split("</text:note-body>").next()).unwrap().to_string();
        (body.matches("<text:s text:c=\"1\"/>").count(), body.contains("<text:tab/>"))
    };
    let d = note(" A note", "");
    assert_eq!(spaces(&d), (1, false));
    assert_eq!(spaces(&note("\tA note", "")), (0, true), "a tab of its own instead");
    // Behind a bookmark, too.
    let mut marked = note("\tA note", "");
    for part in marked.parts.values_mut() {
        if let Some(Block::Para(p)) = part.blocks.first_mut().map(std::sync::Arc::make_mut) {
            p.insert_object(0, InlineObject::BookmarkStart { name: "b".into() }, &CharProps::default()).unwrap();
            p.insert_object(p.text.len(), InlineObject::BookmarkEnd { name: "b".into() }, &CharProps::default()).unwrap();
        }
    }
    assert_eq!(spaces(&marked), (0, true));
    // Settings kept from a file count however it orders the attributes.
    let mut kept = d.clone();
    let settings = crate::text::tests::entry(&export(&d).unwrap(), "settings.xml")
        .replace(r#"config:name="NoGapAfterNoteNumber" config:type="boolean""#, r#"config:type="boolean" config:name="NoGapAfterNoteNumber""#);
    kept.passthrough.insert(crate::text::package::SETTINGS_PART.into(), std::sync::Arc::new(settings.into_bytes()));
    assert_eq!(spaces(&kept), (1, false));
    // Read again and written again, the same.
    assert_eq!(spaces(&import(&export(&d).unwrap()).unwrap()), (1, false));
    // LibreOffice's own documents have the gap from their settings.
    assert_eq!(spaces(&import(&body(NOTES)).unwrap()), (0, false));
}

#[test]
fn citations_are_numbered_as_the_document_numbers_its_notes() {
    // §6.3.3: the citation is the text shown. Footnotes in A, B, C from the third (ODF counts the
    // first number from 0), endnotes as configured; without a configuration 1, 2, 3 and i, ii.
    let mut d = import(&body(r#"<text:p>One<text:note text:note-class="footnote"><text:note-citation>x</text:note-citation><text:note-body><text:p>a</text:p></text:note-body></text:note> two<text:note text:note-class="footnote"><text:note-citation>x</text:note-citation><text:note-body><text:p>b</text:p></text:note-body></text:note> three<text:note text:note-class="endnote"><text:note-citation>x</text:note-citation><text:note-body><text:p>c</text:p></text:note-body></text:note></text:p>"#)).unwrap();
    let citations = |d: &Document, model: bool| {
        let saved = if model { crate::text::tests::export_model(d) } else { export(d) };
        let c = crate::text::tests::entry(&saved.unwrap(), "content.xml");
        c.split("<text:note-citation>").skip(1).filter_map(|s| s.split('<').next()).map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(citations(&d, true), ["1", "2", "i"]);
    // Unedited, the file's own (as read).
    assert_eq!(citations(&d, false), ["x", "x", "x"]);
    d.settings.footnote_format = craft_wordmodel::section::NumFormat::UpperLetter;
    d.settings.footnote_pr.num_start = Some(3);
    d.settings.endnote_format = craft_wordmodel::section::NumFormat::Decimal;
    // The numbering changed: its notes' paragraph written from the model, numbered anew.
    assert_eq!(citations(&d, false), ["C", "D", "1"]);
}

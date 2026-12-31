//! Speaker notes keep their run and paragraph formatting: a bold heading, indented points with
//! custom bullets, plain lines.

use super::common;

use std::sync::Arc;

use common::{export, import, part, rewrite};
use craft_pptx::text::{Bullet, ParaProps, TextBody};

const NOTES: &str = "ppt/notesSlides/notesSlide1.xml";

/// A notes slide written the way PowerPoint writes one (Slovak text): a bold heading, a plain
/// line, two level-2 points with a hanging indent and a Wingdings square bullet (one mixing a bold
/// label and plain text), a level-2 paragraph with buNone, and a closing plain line.
const NOTES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="sk-SK" b="1" dirty="0"/><a:t>Metodický prehľad</a:t></a:r></a:p><a:p><a:r><a:rPr lang="sk-SK" dirty="0"/><a:t>Žiaci pracujú vo dvojiciach.</a:t></a:r></a:p><a:p><a:pPr marL="285750" lvl="1" indent="-285750"><a:buFont typeface="Wingdings" panose="05000000000000000000" pitchFamily="2" charset="2"/><a:buChar char="&#167;"/></a:pPr><a:r><a:rPr lang="sk-SK" b="1" dirty="0"/><a:t>Cieľ: </a:t></a:r><a:r><a:rPr lang="sk-SK" dirty="0"/><a:t>vysvetliť cyklus</a:t></a:r></a:p><a:p><a:pPr marL="285750" lvl="1" indent="-285750"><a:buFont typeface="Wingdings" panose="05000000000000000000" pitchFamily="2" charset="2"/><a:buChar char="&#167;"/></a:pPr><a:r><a:rPr lang="sk-SK" i="1" dirty="0"/><a:t>Reflexia</a:t></a:r></a:p><a:p><a:pPr marL="285750" lvl="1" indent="-285750"><a:buNone/></a:pPr><a:r><a:rPr lang="sk-SK" dirty="0"/><a:t>Bez odrážky</a:t></a:r></a:p><a:p><a:r><a:rPr lang="sk-SK" dirty="0"/><a:t>Pomôcky: počítač</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#;

/// A deck with one notes slide, its notes replaced by [`NOTES_XML`].
fn deck() -> Vec<u8> {
    deck_with_notes(NOTES_XML)
}

fn deck_with_notes(xml: &str) -> Vec<u8> {
    let mut p = common::deck();
    Arc::make_mut(&mut p.slides[0]).notes = TextBody::from_text("placeholder");
    let bytes = export(&p);
    assert!(part(&bytes, NOTES).contains("placeholder"), "the export has no {NOTES}");
    rewrite(&bytes, |name, data| Some(if name == NOTES { xml.as_bytes().to_vec() } else { data.to_vec() }), &[])
}

fn assert_formatted(notes: &TextBody) {
    assert_eq!(notes.text(), "Metodický prehľad\nŽiaci pracujú vo dvojiciach.\nCieľ: vysvetliť cyklus\nReflexia\nBez odrážky\nPomôcky: počítač");
    let [head, plain, goal, reflect, unbulleted, closing] = notes.paragraphs.as_slice() else { panic!("six paragraphs: {notes:?}") };
    assert_eq!(head.runs[0].props.bold, Some(true), "bold heading");
    for para in [head, plain, closing] {
        assert_eq!((para.level, &para.props), (0, &ParaProps::default()), "{:?}", para.text());
    }
    assert_eq!(plain.runs[0].props.bold, None);
    for para in [goal, reflect] {
        assert_eq!(para.level, 1, "level 2");
        assert_eq!(para.props.margin_left, Some(22.5), "marL 285750 EMU");
        assert_eq!(para.props.indent, Some(-22.5), "hanging indent");
        assert_eq!(para.props.bullet, Some(Bullet::Char { char: "§".into() }));
        assert_eq!(para.props.bullet_font.as_deref(), Some("Wingdings"));
    }
    assert_eq!((goal.runs[0].text.as_str(), goal.runs[0].props.bold), ("Cieľ: ", Some(true)), "bold label");
    assert_eq!((goal.runs[1].text.as_str(), goal.runs[1].props.bold), ("vysvetliť cyklus", None), "then plain");
    assert_eq!(reflect.runs[0].props.italic, Some(true));
    assert_eq!((unbulleted.level, unbulleted.props.bullet.clone(), unbulleted.props.margin_left), (1, Some(Bullet::None), Some(22.5)));
}

#[test]
fn an_earlier_untyped_placeholder_does_not_replace_the_notes_body() {
    // Give the untyped placeholder its own text: skipping empty shapes would not be enough.
    let mut xml = NOTES_XML.to_owned();
    let other = concat!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name=""/><p:cNvSpPr/><p:nvPr><p:ph/></p:nvPr></p:nvSpPr><p:spPr/>"#,
        "<p:txBody><a:bodyPr/><a:p><a:r><a:t>Other</a:t></a:r></a:p></p:txBody></p:sp>"
    );
    xml.insert_str(xml.find("<p:sp>").unwrap(), other);
    let p = import(&deck_with_notes(&xml));
    assert_formatted(&p.slides[0].notes);
    assert_formatted(&import(&export(&p)).slides[0].notes);
}

#[test]
fn an_untyped_placeholder_still_supplies_notes_without_a_body_placeholder() {
    let xml = NOTES_XML.replace(r#" type="body""#, "");
    let p = import(&deck_with_notes(&xml));
    assert_formatted(&p.slides[0].notes);
}

#[test]
fn notes_import_keeps_bold_levels_and_indents() {
    let p = import(&deck());
    assert_formatted(&p.slides[0].notes);
}

#[test]
fn notes_formatting_survives_a_round_trip() {
    let p = import(&deck());
    let again = import(&export(&p));
    assert_formatted(&again.slides[0].notes);
    // And the written XML says so, for PowerPoint.
    let xml = part(&export(&again), NOTES);
    assert!(xml.contains(r#"b="1""#), "{xml}");
    assert!(xml.contains(r#"lvl="1""#) && xml.contains(r#"marL="285750""#) && xml.contains(r#"indent="-285750""#), "{xml}");
    assert!(xml.contains(r#"<a:buFont typeface="Wingdings""#) && xml.contains("<a:buChar") && xml.contains("<a:buNone/>"), "{xml}");
}

/// The page number, the header and what else is on the notes page, and how its text box is set up,
/// are not in the notes themselves.
#[test]
fn the_rest_of_the_notes_page_stays() {
    let number = r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name="Slide Number Placeholder 3"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="10"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:fld id="{4725E8E8-1528-48FB-B845-BEC6BE7B33E1}" type="slidenum"><a:rPr lang="en-GB"/><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp>"#;
    let page = NOTES_XML.replace("</p:spTree>", &format!("{number}</p:spTree>")).replacen(
        "<a:bodyPr/>",
        r#"<a:bodyPr numCol="2" anchor="b"><a:normAutofit/></a:bodyPr>"#,
        1,
    );
    let src = rewrite(&deck(), |name, data| Some(if name == NOTES { page.as_bytes().to_vec() } else { data.to_vec() }), &[]);
    let mut p = import(&src);
    assert_formatted(&p.slides[0].notes);
    let saved = part(&export(&p), NOTES);
    for kept in [r#"type="sldNum""#, r#"type="slidenum""#, r#"numCol="2""#, r#"anchor="b""#, "normAutofit", r#"type="sldImg""#] {
        assert!(saved.contains(kept), "{kept} not in {saved}");
    }

    assert!(!saved.contains(r#"anchor="ctr""#) && !saved.contains("prstGeom"), "nothing it did not say: {saved}");

    // New notes go in the same box.
    Arc::make_mut(&mut p.slides[0]).notes = TextBody::from_text("Other notes");
    let bytes = export(&p);
    let saved = part(&bytes, NOTES);
    assert!(saved.contains("Other notes") && !saved.contains("Reflexia") && saved.contains(r#"numCol="2""#) && saved.contains("sldNum"), "{saved}");
    assert_eq!(import(&bytes).slides[0].notes.text(), "Other notes");
}

/// Notes added to a page that had no box for them get one.
#[test]
fn notes_on_a_page_without_a_text_box_are_written() {
    let bare = {
        let at = NOTES_XML.match_indices("<p:sp>").nth(1).unwrap().0;
        format!("{}</p:spTree></p:cSld></p:notes>", &NOTES_XML[..at])
    };
    let src = rewrite(&deck(), |name, data| Some(if name == NOTES { bare.as_bytes().to_vec() } else { data.to_vec() }), &[]);
    let mut p = import(&src);
    assert!(!part(&export(&p), NOTES).contains(r#"type="body""#), "nothing to write, nothing added");
    Arc::make_mut(&mut p.slides[0]).notes = TextBody::from_text("New notes");
    assert_eq!(import(&export(&p)).slides[0].notes.text(), "New notes");
}

/// A slide made in memory, not read: its notes page alone is enough to write one, its shapes count
/// for new ids, and notes without a page keep their list style.
#[test]
fn a_notes_page_made_in_memory_is_written() {
    use craft_pptx::{NotesPage, Shape, ShapeId};
    let mut p = import(&deck());
    let slide = Arc::make_mut(&mut p.slides[0]);
    let run = craft_pptx::text::RunProps { size: Some(31.0), ..Default::default() };
    let levels = vec![Some(craft_pptx::text::LevelStyle { run, ..Default::default() })];
    let list_style = craft_pptx::text::ListStyle { levels, ..Default::default() };
    (slide.notes_page, slide.notes.list_style) = (None, list_style);
    assert!(part(&export(&p), NOTES).contains(r#"sz="3100""#));

    let id = p.next_id + 7;
    let slide = Arc::make_mut(&mut p.slides[0]);
    let text = Some(TextBody::from_text("A label"));
    slide.notes = TextBody::default();
    slide.has_notes_slide = false;
    slide.notes_page = Some(Box::new(NotesPage { shapes: vec![Shape { id: ShapeId(id), text, ..Default::default() }], ..Default::default() }));
    p.fix_next_id();
    assert!(p.next_id >= id);
    assert!(part(&export(&p), NOTES).contains("A label"));
}

/// A box with a place of its own and no outline has the outline of the notes master's.
#[test]
fn a_notes_box_takes_the_outline_of_the_notes_master() {
    let own = r#"<p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr>"#;
    let at = NOTES_XML.find(r#"type="body""#).unwrap();
    let page = format!("{}{}", &NOTES_XML[..at], NOTES_XML[at..].replacen("<p:spPr/>", own, 1));
    let src = rewrite(
        &export(&import(&deck())),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                NOTES => page.as_bytes().to_vec(),
                "ppt/notesMasters/notesMaster1.xml" => {
                    let at = s.find(r#"type="body""#).unwrap();
                    format!("{}{}", &s[..at], s[at..].replacen(r#"prst="rect""#, r#"prst="ellipse""#, 1)).into_bytes()
                }
                _ => data.to_vec(),
            })
        },
        &[],
    );
    let saved = part(&export(&import(&src)), NOTES);
    assert!(saved.contains(r#"prst="ellipse""#), "{saved}");
}

/// A shape whose id can't be kept gets one that no other shape of the page has, so what is joined to
/// it stays joined.
#[test]
fn a_connector_on_the_notes_page_stays_on_its_shape() {
    let sp = |id: u32, name: &str| format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp>"#);
    // As many as it takes to have the id a new shape would get.
    let last = import(&deck()).next_id + 20;
    let boxes: String = (5..last).map(|id| sp(id, "Box")).collect();
    let line = r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Line"/><p:cNvCxnSpPr><a:stCxn id="1073741824" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr/></p:cxnSp>"#;
    let page = NOTES_XML.replace("</p:spTree>", &format!("{boxes}{}{line}</p:spTree>", sp(1_073_741_824, "Joined")));
    let p = import(&deck_with_notes(&page));
    let shapes = &p.slides[0].notes_page.as_ref().unwrap().shapes;
    let joined = shapes.iter().find(|s| s.name == "Joined").unwrap().id;
    assert_eq!(shapes.iter().filter(|s| s.id == joined).count(), 1);
    let craft_pptx::ShapeKind::Connector { start, .. } = shapes.last().unwrap().kind else { panic!("the line") };
    assert_eq!(start.unwrap().0, joined);
}

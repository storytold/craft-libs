//! Text boxes' text direction, alignment and links (`wps:bodyPr/@vert`, `@anchor`;
//! `wps:txbx/@id`, `wps:linkedTxbx`). Fixtures are hand-written from ECMA-376 Part 1 §20.4
//! (DrawingML WordprocessingML drawing) and §21.1.2.1.1 (`bodyPr`).

use std::io::{Read, Write};

use craft_wordmodel::para::ShapeKind;
use craft_wordmodel::props::{TextVert, VAlign};
use craft_wordmodel::{Document, InlineObject, PartKind, TextBody, para_block};

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn part_xml(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn document_xml(bytes: &[u8]) -> String {
    part_xml(bytes, "word/document.xml")
}

/// The text boxes' stories in body order, a group's members among them
/// (`text_boxes`, not `text_box`, which only sees an object that is itself a box).
fn boxes(d: &Document) -> Vec<u32> {
    let mut out = Vec::new();
    d.objects_in_reading_order(&mut |o| out.extend(o.text_boxes()));
    out.retain(|id| d.parts.get(id).is_some_and(|p| p.kind == PartKind::TextBox));
    out
}

fn text_box(d: &mut Document, text: &str, body: TextBody) -> InlineObject {
    let id = d.add_part(PartKind::TextBox, vec![para_block(craft_wordmodel::Paragraph::with_text(text, Default::default()))]);
    d.parts.get_mut(&id).unwrap().body = body;
    InlineObject::Shape {
        kind: ShapeKind::TextBox,
        w: 144.0,
        h: 72.0,
        fill: None,
        stroke: None,
        stroke_width: 0.75,
        float: Default::default(),
        story: Some(id),
        effects: Default::default(),
        freeform: None,
        extra: Default::default(),
    }
}

#[test]
fn direction_alignment_and_links_round_trip() {
    let mut d = Document::from_text("a\nb\nc");
    let a = text_box(&mut d, "Flows on", TextBody { vert: TextVert::Vert, anchor: VAlign::Center, ..Default::default() });
    let b = text_box(&mut d, "", TextBody::default());
    let c = text_box(&mut d, "", TextBody { vert: TextVert::Stacked, anchor: VAlign::Bottom, ..Default::default() });
    for (i, o) in [a, b, c].into_iter().enumerate() {
        d.insert_object(&craft_wordmodel::Pos::body(i, 1), o, &Default::default()).unwrap();
    }
    let ids = boxes(&d);
    d.parts.get_mut(&ids[0]).unwrap().body.next = Some(ids[1]);
    d.parts.get_mut(&ids[1]).unwrap().body.next = Some(ids[2]);
    let bytes = craft_docx::write(&d).unwrap();
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"<wps:txbx id="1">"#), "{xml}");
    assert!(xml.contains(r#"<wps:linkedTxbx id="1" seq="1"/>"#) && xml.contains(r#"<wps:linkedTxbx id="1" seq="2"/>"#));
    assert!(xml.contains(r#"<wps:bodyPr vert="vert" anchor="ctr"/>"#) && xml.contains(r#"<wps:bodyPr vert="wordArtVert" anchor="b"/>"#));
    let r = craft_docx::read(&bytes).unwrap();
    let got = boxes(&r);
    assert_eq!(r.text_box_chains(), vec![got.clone()]);
    assert_eq!(r.plain_text(craft_wordmodel::StoryRef::Part(got[0])), "Flows on");
    let body = |id: u32| r.parts.get(&id).unwrap().body;
    assert_eq!((body(got[0]).vert, body(got[0]).anchor), (TextVert::Vert, VAlign::Center));
    assert_eq!((body(got[2]).vert, body(got[2]).anchor), (TextVert::Stacked, VAlign::Bottom));
}

/// A paragraph with an inline text box whose `wps:wsp` children are `inner`.
fn wsp(inner: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1828800" cy="914400"/><wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"/></wps:spPr>{inner}</wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

#[test]
fn hostile_links_read_without_chains_running_wild() {
    let head = wsp(
        r#"<wps:txbx id="7"><w:txbxContent><w:p><w:r><w:t>Text</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr vert="eaVert" anchor="dist"/>"#,
    );
    // A repeated seq, a link to a chain with no first box, a seq that isn't a number.
    let body = [
        head,
        wsp(r#"<wps:linkedTxbx id="7" seq="1"/><wps:bodyPr/>"#),
        wsp(r#"<wps:linkedTxbx id="7" seq="1"/><wps:bodyPr/>"#),
        wsp(r#"<wps:linkedTxbx id="9" seq="1"/><wps:bodyPr/>"#),
        wsp(r#"<wps:linkedTxbx id="7" seq="-3"/><wps:bodyPr/>"#),
    ]
    .concat();
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body>{body}</w:body></w:document>"#
    );
    let r = craft_docx::read(&zip(&[("_rels/.rels", root.as_bytes()), ("word/document.xml", doc.as_bytes())])).unwrap();
    let got = boxes(&r);
    assert_eq!(got.len(), 4, "every box with a story is read (a bad seq links nothing)");
    assert_eq!(r.text_box_chains(), vec![vec![got[0], got[1]]], "one chain: the first box and the first seq 1");
    let b = r.parts.get(&got[0]).unwrap().body;
    assert_eq!((b.vert, b.anchor), (TextVert::Vert, VAlign::Center));
}

#[test]
fn vml_text_boxes_keep_their_inset_fit_and_anchor() {
    // ECMA-376 Part 4 §19.1.2.22: `inset="l,t,r,b"`, each one left out keeping the default
    // (0.1in, 0.05in); `mso-fit-shape-to-text` resizes the shape to its text; `v-text-anchor`
    // places the text between the box's top and bottom.
    let content = r#"<w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent>"#;
    let shape = |style: &str, textbox: &str| {
        format!(
            r#"<w:p><w:r><w:pict><v:shape style="width:100pt;height:40pt;{style}"><v:textbox {textbox}>{content}</v:textbox></v:shape></w:pict></w:r></w:p>"#
        )
    };
    let body = [
        shape("", r#"inset="0,0,0,0""#),
        shape("v-text-anchor:middle", r#"inset="1mm,,2pt" style="mso-fit-shape-to-text:T""#),
        shape("", ""),
        // A bare number is in EMUs; one that doesn't parse keeps the default; negative is 0;
        // too large is the most a margin may be.
        shape("v-text-anchor:bottom-baseline", r#"inset="12700,bogus,-5pt,99in""#),
        // `o:insetmode="auto"` leaves the margins to the application.
        shape("", r#"o:insetmode="auto" inset="0,0,0,0""#),
        // In a group, a member's margins go with that member's text, not an empty box's before it.
        format!(r#"<w:p><w:r><w:pict><v:group style="width:100pt;height:40pt"><v:shape><v:textbox inset="9pt,9pt,9pt,9pt"/></v:shape><v:shape><v:textbox inset="0,0,0,0">{content}</v:textbox></v:shape></v:group></w:pict></w:r></w:p>"#),
        // Text direction (#5193), as Word for Windows reads it: `vertical` and
        // `vertical-ideographic` are `vert`; a `bottom-to-top` alt is `vert270` with any
        // `layout-flow` or none; `horizontal-ideographic` stays horizontal.
        shape("", r#"style="layout-flow:vertical""#),
        shape("", r#"style="layout-flow:vertical;mso-layout-flow-alt:bottom-to-top;mso-next-textbox:#Text Box 4""#),
        shape("", r#"style="layout-flow:vertical-ideographic""#),
        shape("", r#"style="mso-layout-flow-alt:bottom-to-top""#),
        shape("", r#"style="layout-flow:horizontal;mso-layout-flow-alt:bottom-to-top""#),
        shape("", r#"style="layout-flow:horizontal-ideographic""#),
    ]
    .concat();
    let doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><w:body>{body}</w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let d = craft_docx::read(&zip(&[("_rels/.rels", rels), ("word/document.xml", doc.as_bytes())])).unwrap();
    let bodies: Vec<TextBody> = boxes(&d).iter().map(|id| d.parts[id].body).collect();
    assert_eq!(bodies.len(), 12);
    assert_eq!(bodies[0].inset, Some([0, 0, 0, 0]));
    assert_eq!((bodies[1].inset, bodies[1].auto_fit, bodies[1].anchor), (Some([36_000, 45_720, 25_400, 45_720]), true, VAlign::Center));
    assert_eq!(bodies[2], TextBody::default());
    assert_eq!((bodies[3].inset, bodies[3].anchor), (Some([12_700, 45_720, 0, craft_wordmodel::MAX_TEXT_BOX_INSET]), VAlign::Bottom));
    assert_eq!(bodies[4].inset, None);
    assert_eq!(bodies[5].inset, Some([0, 0, 0, 0]));
    let verts: Vec<TextVert> = bodies[6..].iter().map(|b| b.vert).collect();
    assert_eq!(verts, [TextVert::Vert, TextVert::Vert270, TextVert::Vert, TextVert::Vert270, TextVert::Vert270, TextVert::Horz]);
    // Saved and read again, they stay.
    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let again: Vec<TextBody> = boxes(&back).iter().map(|id| back.parts[id].body).collect();
    assert_eq!(again, bodies);
}

#[test]
fn hidden_drawings_stay_hidden() {
    // VML `visibility:hidden` (floating or inline) and DrawingML `wp:docPr/@hidden` (also a group
    // member's `wps:cNvPr/@hidden`) mark a drawing hidden; it is kept, and saved hidden.
    let vml = r#"<w:p><w:r><w:pict><v:shape style="position:absolute;width:50pt;height:50pt;visibility:hidden"><v:textbox><w:txbxContent><w:p/></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;
    let shown = r#"<w:p><w:r><w:pict><v:shape style="position:absolute;width:50pt;height:50pt;visibility:visible"><v:textbox><w:txbxContent><w:p/></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;
    let inline_vml = r#"<w:p><w:r><w:pict><v:rect style="width:20pt;height:20pt;visibility:hidden"/></w:pict></w:r></w:p>"#;
    let dml = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="635000" cy="635000"/><wp:docPr id="7" name="Box" hidden="1"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:txbx><w:txbxContent><w:p/></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let member = |id: u32, hidden: &str| {
        format!(
            r#"<wps:wsp><wps:cNvPr id="{id}" name="M{id}"{hidden}/><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="635000" cy="635000"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp>"#
        )
    };
    let group = format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><wp:docPr id="8" name="Group"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/><a:chOff x="0" y="0"/><a:chExt cx="1270000" cy="635000"/></a:xfrm></wpg:grpSpPr>{}{}</wpg:wgp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        member(9, r#" hidden="1""#),
        member(10, "")
    );
    let doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><w:body>{vml}{shown}{inline_vml}{dml}{group}</w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    // Each drawing's flag, a group's members' after it.
    let hidden = |d: &Document| {
        let mut out = Vec::new();
        d.objects_in_reading_order(&mut |o| {
            out.extend(o.frame().map(|(_, _, f)| f.hidden));
            if let InlineObject::Group { children, .. } = o {
                out.extend(children.iter().filter_map(|c| c.obj.frame()).map(|(_, _, f)| f.hidden));
            }
        });
        out
    };
    let want = [true, false, true, true, false, true, false];
    let d = craft_docx::read(&zip(&[("_rels/.rels", rels), ("word/document.xml", doc.as_bytes())])).unwrap();
    assert_eq!(hidden(&d), want);
    let saved = craft_docx::write(&d).unwrap();
    let xml = document_xml(&saved);
    let marked =
        |tag: &str| xml.split(&format!("<{tag} ")).skip(1).filter(|a| a.split('>').next().is_some_and(|a| a.contains(r#"hidden="1""#))).count();
    assert_eq!((marked("wp:docPr"), marked("wps:cNvPr")), (3, 1), "{xml}");
    assert_eq!(hidden(&craft_docx::read(&saved).unwrap()), want);
}

#[test]
fn picture_in_box_keeps_its_frame() {
    use craft_wordmodel::{Paragraph, Pos, StoryRef};

    let mut d = Document::from_text("Anchor");
    let body = TextBody { anchor: VAlign::Center, inset: Some([0; 4]), ..Default::default() };
    let outer = text_box(&mut d, "Label", body);
    let id = outer.text_box().unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(10, 4, image::Rgba([20, 40, 60, 255])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let media = d.add_media(bytes.into_inner(), "png");
    let image = InlineObject::Image {
        media: media.clone(),
        w: 90.0,
        h: 36.0,
        alt: "Synthetic marker".into(),
        float: Default::default(),
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    };
    let mut p = Paragraph::new();
    p.insert_object(0, image, &Default::default()).unwrap();
    d.parts.get_mut(&id).unwrap().blocks.push(para_block(p));
    d.insert_object(&Pos::body(0, 0), outer, &Default::default()).unwrap();

    let read = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let ids = boxes(&read);
    assert_eq!(ids.len(), 1, "a nested picture must not replace its text box");
    let id = ids[0];
    assert_eq!(read.parts[&id].body, body);
    assert!(read.plain_text(StoryRef::Part(id)).starts_with("Label"));
    let p = read.para(StoryRef::Part(id), &craft_wordmodel::Path::top(1)).unwrap();
    assert!(matches!(&p.objects[0], InlineObject::Image { w, h, alt, .. }
        if *w == 90.0 && *h == 36.0 && alt == "Synthetic marker"));
    let p = read.para(StoryRef::Body, &craft_wordmodel::Path::top(0)).unwrap();
    assert!(matches!(&p.objects[0], InlineObject::Shape { w, h, .. } if *w == 144.0 && *h == 72.0));
}

#[test]
fn story_shared_by_many_shapes_is_written_once() {
    let mut d = Document::from_text("x");
    let text = "abcdefghij".repeat(5_000);
    let o = text_box(&mut d, &text, TextBody::default());
    for _ in 0..500 {
        d.insert_object(&craft_wordmodel::Pos::body(0, 0), o.clone(), &Default::default()).unwrap();
    }
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(xml.len() < 2_000_000, "document.xml is {} bytes", xml.len());
    // Once in the first shape and once in its VML fallback; the other shapes don't repeat it.
    assert_eq!(xml.matches(text.as_str()).count(), 2);
}

fn note_ref(id: u32, custom: &str) -> InlineObject {
    InlineObject::NoteRef { kind: craft_wordmodel::para::NoteKind::Footnote, id, custom: custom.into() }
}

/// One paragraph: `text`, then `objects`.
fn story(text: &str, objects: &[InlineObject]) -> craft_wordmodel::Blocks {
    let mut p = craft_wordmodel::Paragraph::with_text(text, Default::default());
    for o in objects {
        p.insert_object(p.len(), o.clone(), &Default::default()).unwrap();
    }
    vec![para_block(p)]
}

/// A text box with `text`, then `object`.
fn text_box_holding(d: &mut Document, text: &str, object: InlineObject) -> InlineObject {
    let shape = text_box(d, text, TextBody::default());
    d.parts.get_mut(&shape.text_box().unwrap()).unwrap().blocks = story(text, &[object]);
    shape
}

/// A footnote and a comment that show the same text box, whose text cites the footnote by its
/// number. Also returns the footnote's part.
fn box_in_a_note_and_a_comment() -> (Document, u32) {
    let mut d = Document::from_text("Text");
    let note = d.add_part(PartKind::Footnote, Vec::new());
    let shape = text_box_holding(&mut d, "Boxed", note_ref(note, ""));
    d.parts.get_mut(&note).unwrap().blocks = story("", std::slice::from_ref(&shape));
    let part = d.add_part(PartKind::Comment, story("", &[shape]));
    d.comments.insert(0, craft_wordmodel::Comment { part, ..Default::default() });
    (d, note)
}

/// Check the citation in the saved XML: reading the comment back drops its note references.
fn assert_comment_cites_footnote(bytes: &[u8], at: impl FnOnce(&craft_xml::El) -> &craft_xml::El) {
    let notes = craft_xml::parse(part_xml(bytes, "word/footnotes.xml").as_bytes()).unwrap();
    let note = notes.children("w:footnote").find(|n| matches!(n.attr("w:type"), None | Some("normal"))).unwrap();
    let comments = craft_xml::parse(part_xml(bytes, "word/comments.xml").as_bytes()).unwrap();
    let source = at(comments.child("w:comment").unwrap());
    let ids: Vec<_> = source.find_all("w:footnoteReference").map(|r| r.attr("w:id").unwrap()).collect();
    assert_eq!(ids, [note.attr("w:id").unwrap()]);
}

/// The only footnote and the only comment of the saved file, opened again: a text box as its text in
/// brackets, the footnote's own number as `#`.
fn saved_note_and_comment(bytes: &[u8]) -> [String; 2] {
    let r = craft_docx::read(bytes).unwrap();
    [PartKind::Footnote, PartKind::Comment].map(|kind| {
        let parts: Vec<_> = r.parts.values().filter(|p| p.kind == kind).collect();
        assert_eq!(parts.len(), 1, "saved {kind:?} parts");
        let shown = |o: &InlineObject| match o {
            InlineObject::NoteRef { .. } => "#".to_string(),
            o => format!("[{}]", r.plain_text(craft_wordmodel::StoryRef::Part(o.text_box().unwrap()))),
        };
        parts[0].blocks[0].as_para().unwrap().objects.iter().map(shown).collect()
    })
}

/// A story that a footnote's box and a comment's box both show is written once: in the footnote,
/// when the body cites it. The footnote is saved as if there were no comment. Cited in the body with
/// a custom mark, it has no number (ECMA-376 Part 1 §17.11.14, `customMarkFollows`), although the
/// story and the comment cite it by number.
#[test]
fn a_note_keeps_the_text_of_a_box_that_a_comment_shows_too() {
    for (mark, note) in [("", "#[Boxed]"), ("*", "[Boxed]")] {
        let (mut d, id) = box_in_a_note_and_a_comment();
        d.insert_object(&craft_wordmodel::Pos::body(0, 4), note_ref(id, mark), &Default::default()).unwrap();
        let comment = d.comments[&0].part;
        d.parts.get_mut(&comment).unwrap().blocks.extend(story("", &[note_ref(id, "")]));
        let bytes = craft_docx::write(&d).unwrap();
        assert_comment_cites_footnote(&bytes, |c| c.children("w:p").nth(1).unwrap());
        assert_eq!(saved_note_and_comment(&bytes), [note, "[]"]);
    }
}

/// A footnote that only a comment cites is in the file for the comment's sake, so it takes nothing
/// from it: a story that both show stays in the comment.
#[test]
fn a_comment_keeps_the_text_of_a_box_that_a_note_only_it_cites_shows_too() {
    let (d, _) = box_in_a_note_and_a_comment();
    let bytes = craft_docx::write(&d).unwrap();
    assert_eq!(saved_note_and_comment(&bytes), ["#[]", "[Boxed]"]);
}

/// A save writes the notes that the saved comments cite, and no others: here one cited in a text box
/// in a table, not the ones cited only in the unused text of a linked box or in boxes nested too
/// deep to be written.
#[test]
fn only_notes_that_a_saved_comment_cites_are_saved() {
    use craft_wordmodel::{Block, Comment, MAX_TEXT_BOX_DEPTH, StoryRef, Table};

    let mut d = Document::from_text("Text");
    let [in_table, linked, too_deep] = ["In a table.", "In a linked box.", "Too deep."].map(|text| {
        let id = d.add_part(PartKind::Footnote, story(text, &[]));
        text_box_holding(&mut d, "", note_ref(id, ""))
    });
    let first = text_box(&mut d, "", TextBody { next: linked.text_box(), ..Default::default() });
    let deep = (0..MAX_TEXT_BOX_DEPTH).fold(too_deep, |inner, _| text_box_holding(&mut d, "", inner));
    let mut t = Table::new(1, 1, 200.0);
    t.rows[0].cells[0].blocks = story("", &[in_table]);
    let mut blocks = story("", &[first, linked, deep]);
    blocks.push(Block::Table(t).into());
    let part = d.add_part(PartKind::Comment, blocks);
    d.comments.insert(0, Comment { part, ..Default::default() });

    let bytes = craft_docx::write(&d).unwrap();
    assert_comment_cites_footnote(&bytes, |c| c.child("w:tbl").unwrap().find("w:txbxContent").unwrap());
    let r = craft_docx::read(&bytes).unwrap();
    let notes = r.parts.iter().filter(|(_, p)| p.kind == PartKind::Footnote);
    assert_eq!(notes.map(|(id, _)| r.plain_text(StoryRef::Part(*id))).collect::<Vec<_>>(), ["In a table."]);
}

#[test]
fn left_to_right_vertical_text_is_kept_apart_from_right_to_left() {
    // ECMA-376 Part 1 `ST_TextDirection` `tbLrV` (strict `lrV`) and §21.1.10.83 `mongolianVert`: vertical
    // lines stacking from left to right, the mirror of `tbRl` and `vert`.
    let cell = |dir: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:textDirection w:val="{dir}"/></w:tcPr><w:p><w:r><w:t>{dir}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let body = [
        format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}{}</w:tr></w:tbl>"#,
            cell("tbLrV"),
            cell("lrV"),
            cell("tbRl")
        ),
        wsp(r#"<wps:txbx><w:txbxContent><w:p><w:r><w:t>Left</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr vert="mongolianVert"/>"#),
        wsp(r#"<wps:txbx><w:txbxContent><w:p><w:r><w:t>Right</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr vert="vert"/>"#),
    ]
    .concat();
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body>{body}</w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let read = |d: &Document| {
        let t = d.body.iter().find_map(|b| b.as_table()).expect("a table");
        let cells: Vec<_> = t.rows[0].cells.iter().map(|c| c.props.text_direction).collect();
        let verts: Vec<TextVert> = boxes(d).iter().map(|id| d.parts[id].body.vert).collect();
        (cells, verts)
    };
    let d = craft_docx::read(&zip(&[("_rels/.rels", rels), ("word/document.xml", doc.as_bytes())])).unwrap();
    let (cells, verts) = read(&d);
    assert_eq!(cells[0], cells[1], "the transitional and strict names are one direction");
    assert_ne!(cells[0], cells[2], "left-to-right vertical cells are not read as right-to-left ones");
    assert_ne!(verts[0], verts[1], "a mongolianVert box is not read as a vert one");
    assert_eq!(verts[0].turn(), cells[0], "a box and a cell stacking left to right turn alike");

    let out = craft_docx::write(&d).unwrap();
    let xml = document_xml(&out);
    assert_eq!(xml.matches(r#"<w:textDirection w:val="tbLrV"/>"#).count(), 2, "{xml}");
    assert!(xml.contains(r#"vert="mongolianVert""#), "{xml}");
    assert_eq!(read(&craft_docx::read(&out).unwrap()), (cells, verts), "saved and read again, they stay");
}

/// A paragraph whose text box is anchored in a run deleted by revision 0, a move source when
/// `move_name` is set, saved.
fn box_anchored_in_a_deletion(text: &str, move_name: Option<&str>) -> Vec<u8> {
    use craft_wordmodel::{CharProps, Revision, RevisionKind};
    let mut d = Document::from_text("x");
    d.revisions.push(Revision {
        kind: RevisionKind::Delete,
        author: "Bob".into(),
        date: "2026-05-02T10:00:00Z".into(),
        move_name: move_name.map(Into::into),
        date_utc: None,
    });
    d.settings.track_changes = true;
    let o = text_box(&mut d, text, TextBody::default());
    let del = CharProps { del: Some(0), ..Default::default() };
    d.insert_object(&craft_wordmodel::Pos::body(0, 0), o, &del).unwrap();
    craft_docx::write(&d).unwrap()
}

#[test]
fn a_deleted_text_box_writes_its_text_deleted() {
    // The box goes with its deleted anchor, so its text is deleted text too: `w:delText`, where
    // readers look for it, not `w:t`.
    let bytes = box_anchored_in_a_deletion("Gone with it", None);
    let xml = document_xml(&bytes);
    assert!(xml.contains(">Gone with it</w:delText>"), "{xml}");
    assert!(!xml.contains(">Gone with it</w:t>"), "{xml}");
    let r = craft_docx::read(&bytes).unwrap();
    let id = boxes(&r)[0];
    let para = r.parts.get(&id).unwrap().blocks[0].as_para().unwrap();
    assert!(para.props_at(0).del.is_some(), "{para:?}");
}

#[test]
fn a_deleted_text_box_writes_its_empty_paragraph_mark_deleted() {
    // An empty paragraph in a deleted box has no runs to delete: its paragraph mark is
    // the deletion, written as `w:del` in the mark's run properties inside the box's
    // content, and it reads back as a deleted mark.
    let bytes = box_anchored_in_a_deletion("", None);
    let xml = document_xml(&bytes);
    let content = xml.split("txbxContent").nth(1).and_then(|t| t.split("</w:txbxContent>").next()).unwrap_or("");
    assert!(content.contains("<w:del "), "{xml}");
    let r = craft_docx::read(&bytes).unwrap();
    let id = boxes(&r)[0];
    let para = r.parts.get(&id).unwrap().blocks[0].as_para().unwrap();
    assert_eq!(para.mark.del, Some(0), "{para:?}");
}

#[test]
fn a_deleted_opaque_object_writes_its_fallback_text_deleted() {
    // The Opaque fallback is ordinary run text: in a deleted run it goes in `w:delText`,
    // where readers look for deleted text, not `w:t` inside `w:del`.
    use craft_wordmodel::{CharProps, Revision, RevisionKind};
    let mut d = Document::from_text("x");
    d.revisions.push(Revision {
        kind: RevisionKind::Delete,
        author: "Bob".into(),
        date: "2026-05-02T10:00:00Z".into(),
        move_name: None,
        date_utc: None,
    });
    d.settings.track_changes = true;
    let opaque = InlineObject::Opaque { format: "docx".into(), xml: "<broken".into(), text: "Fallback gone".into() };
    let del = CharProps { del: Some(0), ..Default::default() };
    d.insert_object(&craft_wordmodel::Pos::body(0, 0), opaque, &del).unwrap();
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(xml.contains(">Fallback gone</w:delText>"), "{xml}");
    assert!(!xml.contains(">Fallback gone</w:t>"), "{xml}");
}

#[test]
fn a_text_box_moved_away_keeps_plain_text() {
    // Text that moved away stays in `w:t` (§17.13.5.22), and so does its box's text.
    let xml = document_xml(&box_anchored_in_a_deletion("Moved with it", Some("move1")));
    assert!(xml.contains(">Moved with it</w:t>"), "{xml}");
    assert!(!xml.contains(">Moved with it</w:delText>"), "{xml}");
}

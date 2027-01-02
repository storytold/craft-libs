//! Saving as Word 2003 XML (#1081): documents built in code, written as WordprocessingML 2003
//! and read back with the 2003 reader.

use std::sync::Arc;

use craft_docx::{XmlKind, read_xml, sniff_xml, write_wordml2003};
use craft_wordmodel::math::{Math, parse_linear};
use craft_wordmodel::numbering::ListKind;
use craft_wordmodel::para::NoteKind;
use craft_wordmodel::props::{Align, CharProps, NumRef, ParaProps, PropChange, Rgb, RowProps, TableProps, TextColor};
use craft_wordmodel::section::SectionProps;
use craft_wordmodel::table::{Cell, Table};
use craft_wordmodel::{Block, Comment, Document, InlineObject, Paragraph, PartKind, Revision, RevisionKind, para_block};

fn tiny_png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8 * 80, y as u8 * 120, 200, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn paras(doc: &Document) -> Vec<&Paragraph> {
    doc.body.iter().filter_map(|b| b.as_para()).collect()
}

#[test]
fn word_2003_xml_uses_its_own_section_break_spellings() {
    use craft_wordmodel::section::SectionStart;

    for (start, spelling) in [
        (SectionStart::NextPage, "next-page"),
        (SectionStart::NextColumn, "next-column"),
        (SectionStart::OddPage, "odd-page"),
        (SectionStart::EvenPage, "even-page"),
        (SectionStart::Continuous, "continuous"),
    ] {
        let mut doc = Document::new();
        doc.body.push(para_block(Paragraph::with_text("Section", CharProps::default())));
        doc.last_section.start = start;
        let xml = write_wordml2003(&doc).unwrap();
        assert!(std::str::from_utf8(&xml).unwrap().contains(&format!(r#"<w:type w:val="{spelling}"/>"#)));
        let reopened = read_xml(&xml).unwrap();
        assert_eq!(reopened.last_section.start, start);
    }
}

fn part_text(doc: &Document, id: Option<u32>) -> String {
    id.and_then(|i| doc.parts.get(&i))
        .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.plain_text()).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

fn sample() -> Document {
    let mut d = Document::new();
    d.core.title = "Garden <notes> & more".into();
    d.core.creator = "Ada".into();
    let key = d.add_media(tiny_png(), "png");
    let num = Arc::make_mut(&mut d.numbering).add_list(ListKind::Numbered);
    let head = d.add_part(PartKind::Header, vec![para_block(Paragraph::with_text("Head", CharProps::default()))]);
    let foot = d.add_part(PartKind::Footnote, vec![para_block(Paragraph::with_text("Sown in May.", CharProps::default()))]);
    let com = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Too short?", CharProps::default()))]);
    d.comments.insert(3, Comment { author: "Bo".into(), part: com, ..Default::default() });
    d.revisions.push(Revision { kind: RevisionKind::Insert, author: "Ada".into(), date: String::new(), move_name: None, date_utc: None });
    d.last_section.headers.default = Some(head);

    let mut p = Paragraph::new();
    for (t, c) in [
        ("Plain ", CharProps::default()),
        (
            "loud",
            CharProps { bold: Some(true), italic: Some(true), size: Some(14.0), color: Some(TextColor::Rgb(Rgb(255, 0, 0))), ..Default::default() },
        ),
        (" link", CharProps { link: Some("https://example.org/beans?a=1&b=2".into()), ..Default::default() }),
    ] {
        let off = p.len();
        p.insert_text(off, t, &c).unwrap();
    }
    p.props.align = Some(Align::Center);
    p.props.indent_left = Some(36.0);
    p.props.space_after = Some(12.0);
    p.insert_object(0, InlineObject::CommentStart { id: 3 }, &CharProps::default()).unwrap();
    let end = p.len();
    p.insert_object(end, InlineObject::CommentEnd { id: 3 }, &CharProps::default()).unwrap();
    let at = p.text.find("loud").unwrap();
    p.insert_object(at, InlineObject::NoteRef { kind: NoteKind::Footnote, id: foot, custom: String::new() }, &CharProps::default()).unwrap();
    let mut blocks = vec![para_block(p)];

    let mut li = Paragraph::with_text("listed", CharProps { ins: Some(0), ..Default::default() });
    li.props.numbering = Some(NumRef { num, level: 0 });
    blocks.push(para_block(li));

    let mut img = Paragraph::new();
    img.insert_object(
        0,
        InlineObject::Image {
            media: key,
            w: 30.0,
            h: 20.0,
            alt: "dot".into(),
            float: Default::default(),
            crop: [0.0; 4],
            fx: Default::default(),
            ole: None,
        },
        &CharProps::default(),
    )
    .unwrap();
    blocks.push(para_block(img));

    let mut t = Table::new(2, 2, 300.0);
    t.rows[0].cells[0] = Cell::with_text("A1");
    t.rows[0].cells[1] = Cell::with_text("B1");
    t.rows[1].cells[0].props.shading = Some(Rgb(0, 128, 0));
    blocks.push(Arc::new(Block::Table(t)));
    blocks.push(para_block(Paragraph::new()));
    d.body = blocks;
    d
}

#[test]
fn round_trips_through_the_2003_reader() {
    let d = sample();
    let xml = write_wordml2003(&d).expect("write");
    let text = std::str::from_utf8(&xml).expect("utf-8");
    assert!(text.contains("<w:wordDocument") && text.contains("http://schemas.microsoft.com/office/word/2003/wordml"));
    assert!(text.contains("<w:binData") && text.contains("<w:hlink w:dest=\"https://example.org/beans?a=1&amp;b=2\""));
    assert!(text.contains("<w:footnote>") && text.contains("<wx:sect>") && text.contains("<aml:annotation"));
    assert!(!text.contains("w:szCs") && !text.contains("<w:drawing"));
    if std::env::var_os("WML2003_DUMP").is_some() {
        println!("{text}");
    }
    assert_eq!(sniff_xml(&xml), XmlKind::WordMl2003);

    let back = read_xml(&xml).expect("read");
    assert_eq!(back.core.title, "Garden <notes> & more");
    assert_eq!(back.core.creator, "Ada");
    let ps = paras(&back);
    assert_eq!(ps[0].plain_text(), "Plain loud link");
    assert_eq!(ps[0].props.align, Some(Align::Center));
    assert_eq!(ps[0].props.indent_left, Some(36.0));
    assert_eq!(ps[0].props.space_after, Some(12.0));
    let c = ps[0].props_of_char(ps[0].text.find("loud").unwrap());
    assert_eq!((c.bold, c.italic, c.size), (Some(true), Some(true), Some(14.0)));
    assert!(c.color.is_some());
    assert_eq!(ps[0].props_at(ps[0].text.find("link").unwrap()).link.as_deref(), Some("https://example.org/beans?a=1&b=2"));
    let note = ps[0].objects.iter().find_map(|o| match o {
        InlineObject::NoteRef { id, .. } => Some(*id),
        _ => None,
    });
    assert_eq!(part_text(&back, note), "Sown in May.");
    let comment = back.comments.values().next().expect("comment");
    assert_eq!((comment.author.as_str(), part_text(&back, Some(comment.part)).as_str()), ("Bo", "Too short?"));

    let listed = ps[1];
    assert!(listed.props.numbering.is_some(), "list paragraph keeps its list");
    let ins = listed.props_of_char(0).ins.and_then(|i| back.revisions.get(i as usize));
    assert_eq!(ins.map(|r| r.author.as_str()), Some("Ada"));

    let pic = ps.iter().flat_map(|p| p.objects.iter()).find(|o| matches!(o, InlineObject::Image { .. }));
    assert!(matches!(pic, Some(InlineObject::Image { w, h, alt, .. }) if *w == 30.0 && *h == 20.0 && alt == "dot"));
    assert_eq!(back.media.len(), 1);

    let table = back.body.iter().find_map(|b| match b.as_ref() {
        Block::Table(t) => Some(t),
        _ => None,
    });
    let table = table.expect("table");
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].cells[1].blocks.first().and_then(|b| b.as_para()).map(|p| p.plain_text()).as_deref(), Some("B1"));
    assert_eq!(table.rows[1].cells[0].props.shading, Some(Rgb(0, 128, 0)));
    assert_eq!(part_text(&back, back.last_section.headers.default), "Head");
}

/// Features 2003 XML can't carry drop out without an error, and the text stays.
#[test]
fn control_characters_and_unsupported_content_do_not_break_the_file() {
    let mut d = Document::new();
    let mut p = Paragraph::with_text("a\u{1}b\u{FFFE}c <&> \"q\"", CharProps { size: Some(f32::NAN), ..Default::default() });
    p.insert_object(
        0,
        InlineObject::Opaque { format: "docx".into(), xml: "<w:r><w:t>raw</w:t></w:r>".into(), text: "raw".into() },
        &CharProps::default(),
    )
    .unwrap();
    d.body = vec![para_block(p)];
    let xml = write_wordml2003(&d).expect("write");
    assert!(read_xml(&xml).is_ok());
    let text = String::from_utf8(xml).expect("utf-8");
    assert!(!text.contains('\u{1}') && !text.contains('\u{FFFE}'));
    assert!(!text.contains("<w:drawing") && !text.contains("<mc:"));
}

#[test]
fn big_and_deep_documents_write() {
    let mut d = Document::new();
    d.body = vec![para_block(Paragraph::with_text(&"word ".repeat(400_000), CharProps::default()))];
    let xml = write_wordml2003(&d).expect("write");
    assert!(read_xml(&xml).is_ok());

    // Tables nested deeper than the writers go: no panic, whatever comes out.
    let mut inner = Cell::with_text("deep");
    for _ in 0..60 {
        let mut t = Table::new(1, 1, 100.0);
        t.rows[0].cells[0] = inner;
        inner = Cell::empty();
        inner.blocks = vec![Arc::new(Block::Table(t)), para_block(Paragraph::new())];
    }
    let mut d = Document::new();
    d.body = inner.blocks;
    if let Ok(xml) = write_wordml2003(&d) {
        let _ = read_xml(&xml);
    }
}

/// Picture brightness and contrast (#1711) survive a Word 2003 XML save as VML `gain` and
/// `blacklevel`; transparency has no place on `v:imagedata` and is dropped.
#[test]
fn picture_brightness_and_contrast_round_trip() {
    use craft_wordmodel::picfx::PicFx;
    let cases = [PicFx::new(70_000, -70_000, 0), PicFx::new(-30_000, 50_000, 40_000), PicFx::default()];
    let mut d = Document::new();
    let key = d.add_media(tiny_png(), "png");
    d.body = cases
        .iter()
        .map(|fx| {
            let mut p = Paragraph::new();
            let pic = InlineObject::Image {
                media: key.clone(),
                w: 30.0,
                h: 20.0,
                alt: "dot".into(),
                float: Default::default(),
                crop: [0.0; 4],
                fx: *fx,
                ole: None,
            };
            p.insert_object(0, pic, &CharProps::default()).unwrap();
            para_block(p)
        })
        .collect();
    let xml = write_wordml2003(&d).expect("write");
    let text = String::from_utf8_lossy(&xml);
    assert!(text.contains(r#"gain="19661f""#) && text.contains(r#"blacklevel="22938f""#), "Word's Washout values");
    let back = read_xml(&xml).expect("read");
    let got: Vec<PicFx> = paras(&back)
        .iter()
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| if let InlineObject::Image { fx, .. } = o { Some(*fx) } else { None })
        .collect();
    assert_eq!(got.len(), cases.len());
    for (g, want) in got.iter().zip(cases) {
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        assert!(near(g.bright, want.bright) && near(g.contrast, want.contrast) && g.transparency == 0, "{g:?} vs {want:?}");
    }
}

/// The mark belongs to each reference, even when a repeated note's body isn't inlined again.
#[test]
fn custom_note_marks_survive_a_word_2003_xml_save() {
    for (kind, part) in [(NoteKind::Footnote, PartKind::Footnote), (NoteKind::Endnote, PartKind::Endnote)] {
        let mut doc = Document::new();
        let marked = doc.add_part(part, vec![para_block(Paragraph::with_text("Marked", CharProps::default()))]);
        let automatic = doc.add_part(part, vec![para_block(Paragraph::with_text("Numbered", CharProps::default()))]);
        let mut p = Paragraph::new();
        for (id, mark) in [(marked, "#"), (automatic, ""), (marked, "†")] {
            p.insert_object(p.len(), InlineObject::NoteRef { kind, id, custom: mark.into() }, &CharProps::default()).unwrap();
        }
        doc.body = vec![para_block(p)];

        let xml = write_wordml2003(&doc).unwrap();
        let back = read_xml(&xml).unwrap();
        let refs: Vec<_> = paras(&back)
            .into_iter()
            .flat_map(|p| &p.objects)
            .filter_map(|o| match o {
                InlineObject::NoteRef { kind, custom, .. } => Some((*kind, custom.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(refs, [(kind, "#"), (kind, ""), (kind, "†")]);
        // Suppressing the automatic reference too would read back as an empty mark.
        assert_eq!(std::str::from_utf8(&xml).unwrap().matches("w:suppressRef=").count(), 2);
    }
}

#[test]
fn shared_header_and_repeated_note_are_not_inlined_per_reference() {
    // #3652: one ~10 KB header shared by 1000 sections and one ~10 KB footnote referenced 500
    // times must not be copied into the output once per section or reference.
    let mut d = Document::new();
    let big = format!("HDRMARK {}", "h".repeat(10_000));
    let head = d.add_part(PartKind::Header, vec![para_block(Paragraph::with_text(&big, CharProps::default()))]);
    let note = format!("NOTEMARK {}", "n".repeat(10_000));
    let foot = d.add_part(PartKind::Footnote, vec![para_block(Paragraph::with_text(&note, CharProps::default()))]);
    d.last_section.headers.default = Some(head);
    let mut blocks = Vec::new();
    for i in 0..1000 {
        let mut p = Paragraph::with_text("x", CharProps::default());
        if i < 500 {
            p.insert_object(1, InlineObject::NoteRef { kind: NoteKind::Footnote, id: foot, custom: String::new() }, &CharProps::default()).unwrap();
        }
        p.section = Some(Box::new(d.last_section.clone()));
        blocks.push(para_block(p));
    }
    d.body = blocks;
    let xml = write_wordml2003(&d).expect("write");
    assert!(read_xml(&xml).is_ok());
    let text = String::from_utf8(xml).expect("utf-8");
    let hdr = text.matches("HDRMARK").count();
    let notes = text.matches("NOTEMARK").count();
    assert!(text.len() < 2_000_000 && hdr <= 3 && notes <= 3, "output {} bytes, header x{hdr}, note x{notes}", text.len());
}

#[test]
fn headers_past_the_inlined_byte_budget_fail_the_export() {
    // #3652: two ~1 MB headers alternating over 80 sections must each be written where they
    // change; past the byte budget the export fails rather than growing or dropping a header.
    let mut d = Document::new();
    let a = d.add_part(PartKind::Header, vec![para_block(Paragraph::with_text(&"a".repeat(1_000_000), CharProps::default()))]);
    let b = d.add_part(PartKind::Header, vec![para_block(Paragraph::with_text(&"b".repeat(1_000_000), CharProps::default()))]);
    let mut blocks = Vec::new();
    for i in 0..80 {
        let mut p = Paragraph::with_text("x", CharProps::default());
        let mut s = d.last_section.clone();
        s.headers.default = Some(if i % 2 == 0 { a } else { b });
        p.section = Some(Box::new(s));
        blocks.push(para_block(p));
    }
    d.body = blocks;
    let out = write_wordml2003(&d);
    assert!(matches!(out, Err(craft_docx::DocxError::Limit(_))), "expected a limit error, got {:?}", out.map(|x| x.len()));
}

#[test]
fn formatting_revisions_round_trip_through_wordml2003() {
    let mut d = Document::new();
    let rev = |d: &mut Document, author: &str, date: &str| -> u32 {
        let idx = d.revisions.len() as u32;
        d.revisions.push(Revision { kind: RevisionKind::Format, author: author.into(), date: date.into(), move_name: None, date_utc: None });
        idx
    };
    let r_char = rev(&mut d, "Alice", "2026-10-01T00:00:00Z");
    let r_para = rev(&mut d, "Alice", "2026-10-01T00:00:00Z");
    let r_tbl = rev(&mut d, "Bob", "2026-10-02T00:00:00Z");
    let r_row = rev(&mut d, "Bob", "2026-10-02T00:00:00Z");
    let r_cell = rev(&mut d, "Bob", "2026-10-02T00:00:00Z");
    let r_sect = rev(&mut d, "Carol", "2026-10-03T00:00:00Z");

    let mut p = Paragraph::new();
    p.insert_text(
        0,
        "formatted",
        &CharProps {
            bold: Some(true),
            fmt_change: PropChange::boxed(r_char, CharProps { size: Some(10.0), ..Default::default() }),
            ..Default::default()
        },
    )
    .expect("insert_text");
    p.props = ParaProps {
        align: Some(Align::Center),
        fmt_change: PropChange::boxed(r_para, ParaProps { align: Some(Align::Left), ..Default::default() }),
        ..Default::default()
    };

    let mut tbl = Table::new(1, 1, 200.0);
    tbl.props = TableProps {
        align: Some(Align::Center),
        fmt_change: PropChange::boxed(r_tbl, TableProps { align: Some(Align::Left), ..Default::default() }),
        ..Default::default()
    };
    tbl.rows[0].props = RowProps { cant_split: true, fmt_change: PropChange::boxed(r_row, RowProps::default()), ..Default::default() };
    tbl.rows[0].cells[0] = Cell::with_text("A1");
    tbl.rows[0].cells[0].props.shading = Some(Rgb(255, 255, 0));
    tbl.rows[0].cells[0].props.fmt_change = PropChange::boxed(r_cell, Default::default());

    d.body = vec![para_block(p), Arc::new(Block::Table(tbl))];
    d.last_section.landscape = true;
    d.last_section.fmt_change = PropChange::boxed(r_sect, SectionProps { landscape: false, ..Default::default() });

    let xml = write_wordml2003(&d).expect("write");
    let text = std::str::from_utf8(&xml).expect("utf-8");
    assert_eq!(text.matches("Word.Formatting").count(), 6, "expected 6 Word.Formatting annotations");

    let back = read_xml(&xml).expect("read");
    let ps = paras(&back);
    let rc = ps[0].props_of_char(0).fmt_change.as_deref().expect("rPrChange");
    assert_eq!(back.revisions[rc.rev as usize].author, "Alice");
    assert_eq!(rc.old.size, Some(10.0));

    let pc = ps[0].props.fmt_change.as_deref().expect("pPrChange");
    assert_eq!(back.revisions[pc.rev as usize].author, "Alice");
    assert_eq!(pc.old.align, Some(Align::Left));

    let tbl_back = back
        .body
        .iter()
        .find_map(|b| match b.as_ref() {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .expect("table");
    let tc = tbl_back.props.fmt_change.as_deref().expect("tblPrChange");
    assert_eq!(back.revisions[tc.rev as usize].author, "Bob");
    assert_eq!(tc.old.align, Some(Align::Left));

    let trc = tbl_back.rows[0].props.fmt_change.as_deref().expect("trPrChange");
    assert_eq!(back.revisions[trc.rev as usize].author, "Bob");

    let tcc = tbl_back.rows[0].cells[0].props.fmt_change.as_deref().expect("tcPrChange");
    assert_eq!(back.revisions[tcc.rev as usize].author, "Bob");

    let sc = back.last_section.fmt_change.as_deref().expect("sectPrChange");
    assert_eq!(back.revisions[sc.rev as usize].author, "Carol");
    assert_eq!(back.revisions[sc.rev as usize].date, "2026-10-03T00:00:00Z");
    assert!(!sc.old.landscape);
}

/// The 2003 format has no equations: each is saved as its linear-format text, in its place.
#[test]
fn equations_keep_their_text() {
    let mut inline = Paragraph::with_text("so  holds", CharProps::default());
    inline.insert_object(3, eq("a/b", false), &CharProps::default()).unwrap();
    let mut display = Paragraph::with_text("", CharProps::default());
    display.insert_object(0, eq("x^2=1<2", true), &CharProps::default()).unwrap();
    let mut d = Document::new();
    d.body = vec![para_block(inline), para_block(display)];
    let back = read_xml(&write_wordml2003(&d).expect("write")).expect("read");
    let text: Vec<&str> = paras(&back).iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, ["so a/b holds", "x^2=1<2"]);
}

/// A display equation stands on its own line, also next to another one and inside a tracked change, and a deleted one is
/// deleted text (`w:delText`), or readers would show it.
#[test]
fn display_equations_keep_their_lines_and_deletions() {
    let mut d = Document::new();
    for kind in [RevisionKind::Delete, RevisionKind::Insert] {
        d.revisions.push(Revision { kind, author: "Ada".into(), date: String::new(), move_name: None, date_utc: None });
    }
    let (deleted, inserted) = (CharProps { del: Some(0), ..Default::default() }, CharProps { ins: Some(1), ..Default::default() });
    let mut p = Paragraph::new();
    for (linear, props) in [("x=1", &CharProps::default()), ("y=2", &CharProps::default()), ("z=3", &deleted), ("w=4", &deleted), ("v=5", &inserted)]
    {
        let end = p.len();
        p.insert_object(end, eq(linear, true), props).unwrap();
    }
    // (a comment that ends between two of them shows nothing there)
    let com = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text("Sure?", CharProps::default()))]);
    d.comments.insert(3, Comment { author: "Bo".into(), part: com, ..Default::default() });
    p.insert_object("\u{FFFC}".len(), InlineObject::CommentEnd { id: 3 }, &CharProps::default()).unwrap();
    p.insert_object(0, InlineObject::CommentStart { id: 3 }, &CharProps::default()).unwrap();
    let mut mixed = Paragraph::new();
    for display in [true, false] {
        let end = mixed.len();
        mixed.insert_object(end, eq("a=1", display), &CharProps::default()).unwrap();
        let end = mixed.len();
        mixed.insert_text(end, " or ", &CharProps::default()).unwrap();
    }
    d.body = vec![para_block(p), para_block(mixed)];
    let xml = write_wordml2003(&d).expect("write");
    let written = String::from_utf8(xml.clone()).unwrap();
    for (text, tag) in [("x=1", "w:t"), ("z=3", "w:delText"), ("w=4", "w:delText"), ("v=5", "w:t")] {
        assert!(written.contains(&format!("<{tag}>{text}</{tag}>")), "{text} is not in {tag}: {written}");
    }
    let back = read_xml(&xml).expect("read");
    let all = paras(&back);
    let lines: Vec<&str> = all[0].text.lines().map(|l| l.trim_matches('\u{FFFC}')).collect();
    assert_eq!(lines, ["x=1", "y=2", "z=3", "w=4", "v=5"]);
    assert_eq!(all[1].text, "a=1 or a=1 or ");
    let at = |t: &str| all[0].props_of_char(all[0].text.find(t).unwrap());
    assert!(at("z=3").del.is_some() && at("w=4").del.is_some() && at("x=1").del.is_none());
}

#[test]
fn changes_inside_an_equation_stay_tracked() {
    let run = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
    let change = |kind: &str, by: &str, body: &str| format!("<w:{kind} w:id=\"7\" w:author=\"{by}\">{body}</w:{kind}>");
    let fraction =
        |ctrl: &str, num: &str, den: &str| format!("<m:f><m:fPr><m:ctrlPr>{ctrl}</m:ctrlPr></m:fPr><m:num>{num}</m:num><m:den>{den}</m:den></m:f>");
    let (a, b) = (change("del", "Ada", &run("a")), change("del", "Ada", &run("b")));
    // (the equation, its text deleted by Ada, its text inserted or else plain)
    let cases = [
        (run("x=") + &change("del", "Ada", &run("1")) + &change("ins", "Bo", &run("2")), Some("x=1"), "x=2"),
        (fraction("", &a, &b), Some("a/b"), ""),
        (fraction("<w:del w:id=\"8\" w:author=\"Ada\"/>", &a, &b) + &run("c"), Some("a/b c"), "c"),
        (fraction("", &run("a"), &run("b")), None, "a/b"),
    ];
    for (omml, before, after) in cases {
        let mut d = Document::new();
        let mut p = Paragraph::new();
        let omml = format!("<m:oMath>{omml}</m:oMath>");
        let math = Math { omml, ..Default::default() };
        p.insert_object(0, InlineObject::Equation { linear: after.into(), display: false, math }, &CharProps::default()).unwrap();
        d.body = vec![para_block(p)];
        let back = read_xml(&write_wordml2003(&d).expect("write")).expect("read");
        let p = paras(&back)[0].clone();
        let text = |deleted: bool| -> String {
            p.text.char_indices().filter(|(i, _)| p.props_of_char(*i).del.is_some() == deleted).map(|(_, c)| c).collect()
        };
        let same = |got: String, want: &str| assert_eq!(got.replace(' ', ""), want.replace(' ', ""), "{:?}", p.text);
        same(text(true), before.unwrap_or(""));
        same(text(false), after);
        let inserted = p.text.char_indices().any(|(i, _)| p.props_of_char(i).ins.is_some());
        assert_eq!(inserted, before.is_some() && !after.is_empty(), "{:?}", p.text);
        if before.is_none() {
            assert!(back.revisions.is_empty(), "an unchanged equation is not a change");
        }
    }
}

#[test]
fn a_change_inside_an_equation_keeps_to_the_privacy_settings() {
    let omml = "<m:oMath><m:r><m:t>x</m:t></m:r><w:ins w:id=\"7\" w:author=\"Ada\" w:date=\"2024-05-06T07:08:00Z\"><m:r><m:t>+1</m:t></m:r></w:ins></m:oMath>";
    for (names, dates) in [(false, false), (true, false), (false, true)] {
        let mut d = Document::new();
        d.settings.remove_personal_info = names;
        d.settings.remove_date_time = dates;
        let mut p = Paragraph::new();
        let math = Math { omml: omml.into(), ..Default::default() };
        p.insert_object(0, InlineObject::Equation { linear: "x+1".into(), display: false, math }, &CharProps::default()).unwrap();
        d.body = vec![para_block(p)];
        let xml = write_wordml2003(&d).expect("write");
        let has = |what: &str| String::from_utf8_lossy(&xml).contains(what);
        assert!(has("Word.Insertion"));
        assert_eq!((has("Ada"), has("2024-05-06")), (!names, !dates));
    }
}

fn eq(linear: &str, display: bool) -> InlineObject {
    let math = Math { nodes: parse_linear(linear), ..Default::default() };
    InlineObject::Equation { linear: linear.into(), display, math }
}

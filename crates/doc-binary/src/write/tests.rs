//! Round trips: documents written as `.doc` and read back with the reader, which follows the
//! same specification independently of the writer.

use std::sync::Arc;

use craft_wordmodel::para::{Anchor, Float, FloatAlign, InlineObject, NoteKind, Paragraph, Wrap};
use craft_wordmodel::props::*;
use craft_wordmodel::section::{Columns, SectionProps, SectionStart};
use craft_wordmodel::table::{Cell, Row, Table};
use craft_wordmodel::{Block, Document, PartKind, para_block};

use super::check_stream;
use crate::{DocbinError, read, write};

fn doc_of(paras: Vec<Paragraph>) -> Document {
    let mut d = Document::new();
    d.body = paras.into_iter().map(para_block).collect();
    d
}

fn round(d: &Document) -> Document {
    let bytes = write(d).expect("write");
    read(&bytes).expect("read back")
}

fn texts(d: &Document) -> Vec<String> {
    d.body.iter().filter_map(|b| b.as_para().map(|p| p.plain_text())).collect()
}

fn para(text: &str) -> Paragraph {
    Paragraph::with_text(text, CharProps::default())
}

#[test]
fn plain_text_round_trips() {
    let d = doc_of(vec![
        para("Hello, world."),
        para(""),
        para("Ünïcødé — “quotes” 😀 𝄞 中文"),
        para("tab\there, line\nbreak, nb\u{2011}hyphen, soft\u{AD}hyphen"),
    ]);
    let r = round(&d);
    assert_eq!(texts(&r), texts(&d));
}

#[test]
fn an_empty_document_is_one_paragraph() {
    let r = round(&Document::new());
    assert_eq!(texts(&r), vec![String::new()]);
}

#[test]
fn character_formatting_round_trips() {
    let mut p = para("bold italic under red big font high sup");
    let fmt = |p: &mut Paragraph, a: usize, b: usize, f: &dyn Fn(&mut CharProps)| p.format(a, b, f).unwrap();
    fmt(&mut p, 0, 4, &|c| c.bold = Some(true));
    fmt(&mut p, 5, 11, &|c| c.italic = Some(true));
    fmt(&mut p, 12, 17, &|c| c.underline = Some(Underline::Double));
    fmt(&mut p, 18, 21, &|c| c.color = Some(TextColor::Rgb(craft_wordmodel::Rgb(0xC0, 0x10, 0x20))));
    fmt(&mut p, 22, 25, &|c| c.size = Some(18.5));
    fmt(&mut p, 26, 30, &|c| c.font = Some("Georgia".into()));
    fmt(&mut p, 31, 35, &|c| c.highlight = Some(Highlight::Yellow));
    fmt(&mut p, 36, 39, &|c| {
        c.strike = Some(true);
        c.small_caps = Some(true);
    });
    let r = round(&doc_of(vec![p.clone()]));
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.plain_text(), p.plain_text());
    let at = |i: usize| q.props_at(i + 1).clone();
    assert_eq!(at(0).bold, Some(true));
    assert_eq!(at(5).italic, Some(true));
    assert_eq!(at(12).underline, Some(Underline::Double));
    assert_eq!(at(18).color, Some(TextColor::Rgb(craft_wordmodel::Rgb(0xC0, 0x10, 0x20))));
    assert_eq!(at(22).size, Some(18.5));
    assert_eq!(at(26).font.as_deref(), Some("Georgia"));
    assert_eq!(at(36).strike, Some(true));
    assert_eq!(at(36).small_caps, Some(true));
    assert_ne!(at(5).bold, Some(true));
}

#[test]
fn paragraph_formatting_round_trips() {
    let mut p = para("Centred and indented");
    p.props.align = Some(Align::Center);
    p.props.indent_left = Some(36.0);
    p.props.indent_right = Some(18.0);
    p.props.indent_first = Some(-9.0);
    p.props.space_before = Some(12.0);
    p.props.space_after = Some(6.0);
    p.props.line_spacing = Some(LineSpacing::Multiple(1.5));
    p.props.keep_next = Some(true);
    p.props.page_break_before = Some(true);
    p.props.tabs = Some(vec![TabStop { pos: 72.0, align: TabAlign::Right, leader: TabLeader::Dot }]);
    p.props.borders = Some(Borders {
        bottom: Some(Border { style: BorderStyle::Double, width: 1.5, color: Some(craft_wordmodel::Rgb(0, 0, 255)), space: 1.0 }),
        ..Default::default()
    });
    let mut exact = para("Exactly 14 pt");
    exact.props.line_spacing = Some(LineSpacing::Exactly(14.0));
    let r = round(&doc_of(vec![p.clone(), exact]));
    let q = &r.body[0].as_para().unwrap().props;
    assert_eq!(q.align, Some(Align::Center));
    assert_eq!(q.indent_left, Some(36.0));
    assert_eq!(q.indent_right, Some(18.0));
    assert_eq!(q.indent_first, Some(-9.0));
    assert_eq!(q.space_before, Some(12.0));
    assert_eq!(q.space_after, Some(6.0));
    assert_eq!(q.line_spacing, Some(LineSpacing::Multiple(1.5)));
    assert_eq!(q.keep_next, Some(true));
    assert_eq!(q.page_break_before, Some(true));
    assert_eq!(q.tabs, p.props.tabs);
    assert_eq!(q.borders.and_then(|b| b.bottom), p.props.borders.and_then(|b| b.bottom));
    assert_eq!(r.body[1].as_para().unwrap().props.line_spacing, Some(LineSpacing::Exactly(14.0)));
}

#[test]
fn styles_round_trip() {
    let mut d = Document::new();
    let h1 = d.styles.styles.iter().find(|s| s.name == "Heading 1").map(|s| s.id.clone()).expect("a Heading 1 style");
    Arc::make_mut(&mut d.styles).styles.push(craft_wordmodel::styles::Style {
        id: "MyQuote".into(),
        name: "My Quote".into(),
        kind: craft_wordmodel::styles::StyleKind::Paragraph,
        based_on: Some("Normal".into()),
        chr: CharProps { italic: Some(true), ..Default::default() },
        para: ParaProps { indent_left: Some(24.0), ..Default::default() },
        ..Default::default()
    });
    d.body = vec![para_block(para("Title text").styled(&h1)), para_block(para("Quoted").styled("MyQuote")), para_block(para("Body"))];
    let r = round(&d);
    assert_eq!(texts(&r), vec!["Title text", "Quoted", "Body"]);
    let style_of = |i: usize| r.body[i].as_para().unwrap().props.style.clone().and_then(|id| r.styles.get(&id).map(|s| s.name.clone()));
    assert_eq!(style_of(0).as_deref(), Some("Heading 1"));
    assert_eq!(style_of(1).as_deref(), Some("My Quote"));
    let q = r.styles.styles.iter().find(|s| s.name == "My Quote").unwrap();
    assert_eq!(q.chr.italic, Some(true));
    assert_eq!(q.para.indent_left, Some(24.0));
    // The heading keeps its outline level, the stylesheet its default font.
    let h = r.styles.styles.iter().find(|s| s.name == "Heading 1").unwrap();
    assert_eq!(h.para.outline_level, Some(0));
}

#[test]
fn many_paragraphs_page_their_formatting() {
    let paras: Vec<Paragraph> = (0..2000)
        .map(|i| {
            let mut p = para(&format!("Paragraph {i} with some text"));
            if i % 3 == 0 {
                p.format(0, 9, &|c| c.bold = Some(true)).unwrap();
            }
            if i % 5 == 0 {
                p.props.indent_left = Some(i as f32 % 100.0);
            }
            p
        })
        .collect();
    let d = doc_of(paras);
    let r = round(&d);
    assert_eq!(texts(&r), texts(&d));
    for i in [0usize, 3, 999, 1998] {
        let q = r.body[i].as_para().unwrap();
        assert_eq!(q.props_at(1).bold, if i % 3 == 0 { Some(true) } else { q.props_at(1).bold.filter(|_| false) }, "paragraph {i}");
        if i % 5 == 0 {
            assert_eq!(q.props.indent_left, Some(i as f32 % 100.0));
        }
    }
}

fn cell(text: &str) -> Cell {
    Cell { props: CellProps { span: 1, ..Default::default() }, blocks: vec![para_block(para(text))], controls: Default::default() }
}

#[test]
fn tables_round_trip() {
    let mut a = cell("A1");
    a.props.shading = Some(craft_wordmodel::Rgb(0xEE, 0xDD, 0x00));
    a.props.vmerge = VMerge::Restart;
    let mut b = cell("");
    b.props.vmerge = VMerge::Continue;
    let mut multi = cell("B1 first");
    multi.blocks.push(para_block(para("B1 second")));
    let t = Table {
        props: TableProps {
            borders: Some(Borders { top: Some(Border::single(0.5)), bottom: Some(Border::single(0.5)), ..Default::default() }),
            ..Default::default()
        },
        grid: vec![100.0, 150.0, 80.0],
        rows: vec![
            Row { props: RowProps { header: true, ..Default::default() }, cells: vec![a, multi, cell("C1")], controls: Default::default() },
            Row {
                props: RowProps { height: Some(30.0), height_rule: HeightRule::Exact, ..Default::default() },
                cells: vec![b, cell("B2"), cell("C2")],
                controls: Default::default(),
            },
        ],
        controls: Default::default(),
    };
    let mut d = Document::new();
    d.body = vec![para_block(para("Before")), Arc::new(Block::Table(t)), para_block(para("After"))];
    let r = round(&d);
    assert_eq!(r.body.len(), 3, "{:?}", r.body.iter().map(|b| b.as_para().map(|p| p.plain_text())).collect::<Vec<_>>());
    let t = r.body[1].as_table().expect("a table");
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.grid, vec![100.0, 150.0, 80.0]);
    let cell_text = |r: usize, c: usize| t.rows[r].cells[c].blocks.iter().filter_map(|b| b.as_para().map(|p| p.plain_text())).collect::<Vec<_>>();
    assert_eq!(cell_text(0, 0), vec!["A1"]);
    assert_eq!(cell_text(0, 1), vec!["B1 first", "B1 second"]);
    assert_eq!(cell_text(1, 2), vec!["C2"]);
    assert_eq!(t.rows[0].cells[0].props.shading, Some(craft_wordmodel::Rgb(0xEE, 0xDD, 0x00)));
    assert_eq!(t.rows[0].cells[0].props.vmerge, VMerge::Restart);
    assert_eq!(t.rows[1].cells[0].props.vmerge, VMerge::Continue);
    assert!(t.rows[0].props.header);
    assert_eq!(t.rows[1].props.height, Some(30.0));
    assert_eq!(t.rows[1].props.height_rule, HeightRule::Exact);
    assert_eq!(texts(&r), vec!["Before", "After"]);
}

#[test]
fn sections_headers_and_footers_round_trip() {
    let mut d = Document::new();
    let h1 = d.add_part(PartKind::Header, vec![para_block(para("First header"))]);
    let f1 = d.add_part(PartKind::Footer, vec![para_block(para("First footer"))]);
    let h2 = d.add_part(PartKind::Header, vec![para_block(para("Landscape header"))]);
    let mut first = para("Portrait section");
    let mut s1 = SectionProps::default();
    s1.headers.default = Some(h1);
    s1.footers.default = Some(f1);
    s1.margin_left = 54.0;
    first.section = Some(Box::new(s1));
    let mut last =
        SectionProps { landscape: true, start: SectionStart::NextPage, columns: Columns { count: 2, ..Default::default() }, ..Default::default() };
    (last.page_w, last.page_h) = (792.0, 612.0);
    last.headers.default = Some(h2);
    d.body = vec![para_block(first), para_block(para("Landscape section"))];
    d.last_section = last;
    let r = round(&d);
    assert_eq!(texts(&r), vec!["Portrait section", "Landscape section"]);
    let s = r.body[0].as_para().unwrap().section.as_ref().expect("the first section ends here");
    assert_eq!(s.margin_left, 54.0);
    assert!(!s.landscape);
    let part_text =
        |id: Option<u32>| id.and_then(|i| r.parts.get(&i)).and_then(|p| p.blocks.first()).and_then(|b| b.as_para()).map(|p| p.plain_text());
    assert_eq!(part_text(s.headers.default).as_deref(), Some("First header"));
    assert_eq!(part_text(s.footers.default).as_deref(), Some("First footer"));
    assert!(r.last_section.landscape);
    assert_eq!((r.last_section.page_w, r.last_section.page_h), (792.0, 612.0));
    assert_eq!(r.last_section.columns.count, 2);
    assert_eq!(part_text(r.last_section.headers.default).as_deref(), Some("Landscape header"));
}

#[test]
fn notes_round_trip() {
    let mut d = Document::new();
    let f = d.add_part(PartKind::Footnote, vec![para_block(para("The footnote."))]);
    let e = d.add_part(PartKind::Endnote, vec![para_block(para("The endnote."))]);
    let mut p = para("Text.");
    p.insert_object(5, InlineObject::NoteRef { kind: NoteKind::Footnote, id: f, custom: String::new() }, &CharProps::default()).unwrap();
    let end = p.text.len();
    p.insert_object(end, InlineObject::NoteRef { kind: NoteKind::Endnote, id: e, custom: String::new() }, &CharProps::default()).unwrap();
    d.body = vec![para_block(p), para_block(para("After."))];
    let r = round(&d);
    assert_eq!(texts(&r)[1], "After.");
    let q = r.body[0].as_para().unwrap();
    let notes: Vec<(NoteKind, String)> = q
        .objects
        .iter()
        .filter_map(|o| match o {
            InlineObject::NoteRef { kind, id, .. } => {
                Some((*kind, r.parts.get(id).and_then(|p| p.blocks.first()).and_then(|b| b.as_para()).map(|p| p.plain_text()).unwrap_or_default()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes, vec![(NoteKind::Footnote, "The footnote.".to_string()), (NoteKind::Endnote, "The endnote.".to_string())]);
}

#[test]
fn fields_links_and_bookmarks_round_trip() {
    let mut p = para("Page , see Example and here.");
    p.insert_object(
        5,
        InlineObject::Field { instr: "PAGE".into(), result: "7".into(), locked: false, dirty: false, code: false, form: String::new() },
        &CharProps::default(),
    )
    .unwrap();
    let at = p.text.find("Example").unwrap();
    p.format(at, at + 7, &|c| c.link = Some("https://example.org/a?b=1".into())).unwrap();
    let here = p.text.find("here").unwrap();
    p.insert_object(here + 4, InlineObject::BookmarkEnd { name: "Spot".into() }, &CharProps::default()).unwrap();
    p.insert_object(here, InlineObject::BookmarkStart { name: "Spot".into() }, &CharProps::default()).unwrap();
    let r = round(&doc_of(vec![p]));
    let q = r.body[0].as_para().unwrap();
    assert!(q.objects.iter().any(|o| matches!(o, InlineObject::Field { instr, result, .. } if instr == "PAGE" && result == "7")), "{:?}", q.objects);
    let link_at = q.text.find("Example").unwrap();
    assert_eq!(q.props_at(link_at + 1).link.as_deref(), Some("https://example.org/a?b=1"));
    assert!(q.objects.iter().any(|o| matches!(o, InlineObject::BookmarkStart { name } if name == "Spot")));
    assert!(q.objects.iter().any(|o| matches!(o, InlineObject::BookmarkEnd { name } if name == "Spot")));
}

/// A 2×1 PNG.
fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 200, 30, 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn inline_pictures_round_trip() {
    let mut d = Document::new();
    let bytes = png();
    d.media.insert("pic.png".into(), Arc::new(bytes.clone()));
    let mut p = para("Picture: .");
    p.insert_object(
        9,
        InlineObject::Image {
            media: "pic.png".into(),
            w: 144.0,
            h: 72.0,
            alt: "A green bar".into(),
            float: Default::default(),
            crop: [0.125, 0.0, 0.25, 0.5],
            ole: None,
            fx: Default::default(),
        },
        &CharProps::default(),
    )
    .unwrap();
    d.body = vec![para_block(p)];
    let r = round(&d);
    let q = r.body[0].as_para().unwrap();
    let Some(InlineObject::Image { media, w, h, alt, crop, .. }) = q.objects.first() else { panic!("no picture: {:?}", q.objects) };
    assert!((w - 144.0).abs() < 0.1 && (h - 72.0).abs() < 0.1, "{w}×{h}");
    assert_eq!(*crop, [0.125, 0.0, 0.25, 0.5]);
    assert_eq!(alt, "A green bar");
    assert_eq!(r.media.get(media).map(|m| m.as_slice()), Some(bytes.as_slice()));
}

#[test]
fn a_hidden_picture_in_line_stays_hidden() {
    let hidden = [true, false];
    let mut d = with_png();
    d.body = hidden.iter().map(|&hidden| para_block(anchoring("Text", vec![floating("pic.png", Float { hidden, ..Float::default() })]))).collect();
    let r = round(&d);
    let floats = r.body.iter().flat_map(|b| placements(b.as_para().unwrap()));
    assert_eq!(floats.map(|f| (f.wrap, f.hidden)).collect::<Vec<_>>(), hidden.map(|h| (Wrap::Inline, h)));
}

/// A 144 × 72 pt picture of `media` placed by `float`.
fn floating(media: &str, float: Float) -> InlineObject {
    InlineObject::Image {
        media: media.into(),
        w: 144.0,
        h: 72.0,
        alt: "A green bar".into(),
        float,
        crop: [0.1, 0.0, 0.0, 0.25],
        ole: None,
        fx: Default::default(),
    }
}

/// A paragraph with `objects` anchored after its first letter.
fn anchoring(text: &str, objects: Vec<InlineObject>) -> Paragraph {
    let mut p = para(text);
    for o in objects.into_iter().rev() {
        p.insert_object(1, o, &CharProps::default()).unwrap();
    }
    p
}

fn with_png() -> Document {
    let mut d = Document::new();
    d.media.insert("pic.png".into(), Arc::new(png()));
    d
}

fn placements(p: &Paragraph) -> Vec<&Float> {
    p.objects.iter().map(|o| if let InlineObject::Image { float, .. } = o { float } else { panic!("not a picture: {o:?}") }).collect()
}

fn near(a: &Float, b: &Float) -> bool {
    let numbers = |f: &Float| [f.x, f.y, f.rot, f.dist, f.dist_top, f.dist_bottom];
    let placed = |f: &Float| (f.wrap, f.h_rel, f.v_rel, f.h_align, f.v_align, f.flip_h, f.flip_v, f.outside_cell, f.hidden);
    placed(a) == placed(b) && numbers(a).iter().zip(numbers(b)).all(|(a, b)| (a - b).abs() < 0.06)
}

/// Every way to wrap, with every frame, alignment and turn a `.doc` has.
#[test]
fn floating_pictures_keep_their_place() {
    let wraps = [Wrap::Square, Wrap::Tight, Wrap::Through, Wrap::TopAndBottom, Wrap::BehindText, Wrap::InFrontOfText];
    let frames =
        [(Anchor::Margin, Anchor::Margin), (Anchor::Page, Anchor::Page), (Anchor::Column, Anchor::Paragraph), (Anchor::Character, Anchor::Line)];
    let aligns =
        [None, Some(FloatAlign::Start), Some(FloatAlign::Center), Some(FloatAlign::End), Some(FloatAlign::Inside), Some(FloatAlign::Outside)];
    let turns = [0.0, 30.0, 45.0, 90.0, 134.5, 180.0, 270.0, 315.0];
    let mut floats = Vec::new();
    for (i, wrap) in wraps.into_iter().enumerate() {
        for (j, (h_rel, v_rel)) in frames.into_iter().enumerate() {
            for (k, h_align) in aligns.into_iter().enumerate() {
                floats.push(Float {
                    wrap,
                    h_rel,
                    v_rel,
                    h_align,
                    v_align: aligns[(k + j) % aligns.len()],
                    x: 20.0 * j as f32 - 30.0,
                    y: 15.5 * k as f32 - 40.0,
                    dist: 3.0 * i as f32,
                    dist_top: 2.0 * k as f32,
                    dist_bottom: j as f32,
                    rot: turns[floats.len() % turns.len()],
                    flip_h: j == 1,
                    flip_v: k == 2,
                    outside_cell: k == 3,
                    hidden: (j + k) % 3 == 1,
                    ..Float::default()
                });
            }
        }
    }
    let mut d = with_png();
    d.body = floats.iter().map(|f| para_block(anchoring("Text", vec![floating("pic.png", f.clone())]))).collect();
    let r = round(&d);
    assert_eq!(texts(&r), texts(&d));
    for (block, want) in r.body.iter().zip(&floats) {
        let p = block.as_para().unwrap();
        assert!(placements(p).iter().all(|got| near(got, want)), "{:?}\nfrom {want:?}", p.objects);
        let Some(InlineObject::Image { media, w, h, crop, alt, .. }) = p.objects.first() else { panic!("no picture") };
        assert!((w - 144.0).abs() < 0.1 && (h - 72.0).abs() < 0.1, "{w}×{h}");
        assert!(crop.iter().zip([0.1, 0.0, 0.0, 0.25]).all(|(a, b)| (a - b).abs() < 0.001), "{crop:?}");
        assert_eq!(alt, "A green bar");
        assert_eq!(r.media.get(media), d.media.get("pic.png"));
    }
    assert_eq!(r.media.len(), 1, "one image shown many times is stored once");
}

/// A picture far from its frame stays there, as far as the reader goes: its bounds' edges at
/// 3168 pt, which turned by 90° are 36 pt from the picture's own.
#[test]
fn a_picture_far_from_its_frame_keeps_its_place() {
    let far = 3168.0;
    for (rot, (x, y), want) in [
        (0.0, (2000.0, -2500.0), (2000.0, -2500.0)),
        (0.0, (4000.0, -4000.0), (far, -far)),
        (90.0, (2000.0, -2500.0), (2000.0, -2500.0)),
        (90.0, (4000.0, -4000.0), (far - 36.0, -far + 36.0)),
        (0.0, (f32::NAN, f32::INFINITY), (0.0, 0.0)),
        (90.0, (f32::NAN, f32::INFINITY), (0.0, 0.0)),
    ] {
        let mut d = with_png();
        d.body = vec![para_block(anchoring("Text", vec![floating("pic.png", Float { wrap: Wrap::Square, x, y, rot, ..Float::default() })]))];
        let r = round(&d);
        let got = placements(r.body[0].as_para().unwrap())[0];
        assert!((got.x - want.0).abs() < 0.06 && (got.y - want.1).abs() < 0.06, "{},{} for {want:?}", got.x, got.y);
    }
}

/// The reader stops at 10,000 anchors: the pictures before that still open.
#[test]
fn pictures_up_to_the_anchor_cap_are_read() {
    for (written, read) in [(9_999, 9_999), (10_000, 10_000), (10_001, 10_000)] {
        let mut d = with_png();
        let float = Float { wrap: Wrap::Square, ..Float::default() };
        d.body = (0..written).map(|_| para_block(anchoring("Text", vec![floating("pic.png", float.clone())]))).collect();
        let r = round(&d);
        let shown = r.body.iter().filter(|b| b.as_para().is_some_and(|p| !p.objects.is_empty())).count();
        assert_eq!(shown, read, "{written} pictures written");
    }
}

/// A save the reader would refuse for its size is an error, not a file that won't open.
#[test]
fn a_stream_the_reader_refuses_is_not_saved() {
    let most = crate::MAX_STREAM as usize;
    assert!(check_stream(most).is_ok());
    assert!(matches!(check_stream(most + 1), Err(DocbinError::Limit(_))));
}

/// The format has no margin areas: a picture in one keeps its place on the page, whose size and
/// margins are its own section's, in the text and in a header.
#[test]
fn a_picture_in_a_margin_area_keeps_its_place_on_the_page() {
    use FloatAlign::*;
    let small = SectionProps {
        page_w: 400.0,
        page_h: 500.0,
        margin_left: 80.0,
        gutter: 10.0,
        margin_right: 60.0,
        margin_top: 50.0,
        margin_bottom: 40.0,
        ..SectionProps::default()
    };
    let large = SectionProps { page_w: 600.0, page_h: 800.0, ..small.clone() };
    // In each area, by offset or alignment: the offset from the page's edge, given its size.
    type Case = (Anchor, Option<FloatAlign>, fn(f32) -> f32);
    let across: [Case; 6] = [
        (Anchor::LeftMargin, None, |_| 12.0),
        (Anchor::LeftMargin, Some(Center), |_| (90.0 - 144.0) / 2.0),
        (Anchor::RightMargin, None, |w| w - 60.0 + 12.0),
        (Anchor::RightMargin, Some(End), |w| w - 144.0),
        (Anchor::InsideMargin, Some(Start), |_| 0.0),
        (Anchor::OutsideMargin, Some(Start), |w| w - 60.0),
    ];
    let down: [Case; 6] = [
        (Anchor::TopMargin, None, |_| -8.0),
        (Anchor::TopMargin, Some(End), |_| 50.0 - 72.0),
        (Anchor::BottomMargin, None, |h| h - 40.0 - 8.0),
        (Anchor::BottomMargin, Some(Center), |h| h - 40.0 + (40.0 - 72.0) / 2.0),
        (Anchor::InsideMargin, None, |_| -8.0),
        (Anchor::OutsideMargin, Some(End), |h| h - 72.0),
    ];
    let pictures = || {
        let placed = across.iter().zip(&down).map(|((h_rel, h_align, _), (v_rel, v_align, _))| Float {
            wrap: Wrap::Square,
            h_rel: *h_rel,
            h_align: *h_align,
            v_rel: *v_rel,
            v_align: *v_align,
            x: 12.0,
            y: -8.0,
            ..Float::default()
        });
        anchoring("Text", placed.map(|f| floating("pic.png", f)).collect())
    };
    let mut d = with_png();
    let mut section = |props: &SectionProps| {
        let mut props = props.clone();
        props.headers.default = Some(d.add_part(PartKind::Header, vec![para_block(pictures())]));
        props
    };
    let (first, last) = (section(&small), section(&large));
    let mut p = pictures();
    p.section = Some(Box::new(first));
    d.body = vec![para_block(p), para_block(pictures())];
    d.last_section = last;

    let r = round(&d);
    let sections = [r.body[0].as_para().unwrap().section.as_deref().unwrap(), &r.last_section];
    for ((block, section), want) in r.body.iter().zip(sections).zip([&small, &large]) {
        let header = &r.parts[&section.headers.default.unwrap()].blocks[0];
        for p in [block, header] {
            let got = placements(p.as_para().unwrap());
            assert_eq!(got.len(), across.len());
            for (f, ((_, _, x), (_, _, y))) in got.iter().zip(across.iter().zip(&down)) {
                assert_eq!((f.h_rel, f.v_rel, f.h_align, f.v_align), (Anchor::Page, Anchor::Page, None, None));
                let (x, y) = (x(want.page_w), y(want.page_h));
                assert!((f.x - x).abs() < 0.06 && (f.y - y).abs() < 0.06, "{},{} for {x},{y}", f.x, f.y);
            }
        }
    }
}

/// The gutter widens the left margin or, by a setting of the document, the top one.
#[test]
fn margin_areas_count_the_gutter_on_its_side() {
    for (gutter_at_top, left, top) in [(false, 90.0, 50.0), (true, 80.0, 60.0)] {
        let end = Some(FloatAlign::End);
        let float = Float { wrap: Wrap::Square, h_rel: Anchor::LeftMargin, h_align: end, v_rel: Anchor::TopMargin, v_align: end, ..Float::default() };
        let mut d = with_png();
        d.settings.gutter_at_top = gutter_at_top;
        d.last_section = SectionProps { margin_left: 80.0, margin_top: 50.0, gutter: 10.0, ..SectionProps::default() };
        d.body = vec![para_block(anchoring("Text", vec![floating("pic.png", float)]))];
        let r = round(&d);
        let got = placements(r.body[0].as_para().unwrap())[0];
        assert!((got.x - (left - 144.0)).abs() < 0.06 && (got.y - (top - 72.0)).abs() < 0.06, "{},{} at top: {gutter_at_top}", got.x, got.y);
    }
}

/// Pictures in the text, a table cell, a header and a footnote, beside one in line.
#[test]
fn floating_pictures_stay_in_their_story() {
    let behind = |x: f32| Float { wrap: Wrap::BehindText, h_rel: Anchor::Page, v_rel: Anchor::Page, x, y: 50.0, dist: 9.0, ..Float::default() };
    let inline = || floating("pic.png", Float::default());
    let mut d = with_png();
    let mut bmp = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 3).write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
    d.media.insert("logo.bmp".into(), Arc::new(bmp.into_inner()));
    let header = d.add_part(
        PartKind::Header,
        vec![para_block(anchoring("Header", vec![floating("logo.bmp", behind(10.0)), floating("pic.png", behind(20.0))]))],
    );
    let note = d.add_part(PartKind::Footnote, vec![para_block(anchoring("Note", vec![floating("pic.png", behind(30.0))]))]);
    let cell = Cell { blocks: vec![para_block(anchoring("Cell", vec![floating("pic.png", behind(40.0))]))], ..Default::default() };
    let mut body = anchoring("Body", vec![floating("pic.png", behind(50.0)), inline(), floating("logo.bmp", behind(60.0))]);
    body.insert_object(0, InlineObject::NoteRef { kind: NoteKind::Footnote, id: note, custom: String::new() }, &CharProps::default()).unwrap();
    d.body = vec![
        para_block(body),
        Arc::new(Block::Table(Table { grid: vec![200.0], rows: vec![Row { cells: vec![cell], ..Default::default() }], ..Default::default() })),
        para_block(para("End")),
    ];
    d.last_section.headers.default = Some(header);
    let r = round(&d);

    let xs = |p: &Paragraph| -> Vec<Option<i32>> {
        let images = p.objects.iter().filter_map(|o| if let InlineObject::Image { float, .. } = o { Some(float) } else { None });
        images.map(|f| (f.wrap != Wrap::Inline).then(|| f.x.round() as i32)).collect()
    };
    let part = |id: Option<u32>| r.parts[&id.unwrap()].blocks[0].as_para().unwrap();
    assert_eq!(xs(r.body[0].as_para().unwrap()), [Some(50), None, Some(60)]);
    let Block::Table(t) = &*r.body[1] else { panic!("no table") };
    assert_eq!(xs(t.rows[0].cells[0].blocks[0].as_para().unwrap()), [Some(40)]);
    assert_eq!(xs(part(r.last_section.headers.default)), [Some(10), Some(20)]);
    let note = r.parts.values().find(|p| p.kind == PartKind::Footnote).unwrap();
    assert_eq!(xs(note.blocks[0].as_para().unwrap()), [None], "a note has no drawing: its picture is in line");
}

#[test]
fn document_properties_round_trip() {
    let mut d = Document::new();
    d.core.title = "Quarterly".into();
    d.core.creator = "A. Writer".into();
    let r = round(&d);
    assert_eq!(r.core.title, "Quarterly");
    assert_eq!(r.core.creator, "A. Writer");
}

#[test]
fn lists_round_trip() {
    use craft_wordmodel::numbering::{AbstractNum, Level, Num};
    use craft_wordmodel::section::NumFormat;
    let mut d = Document::new();
    let levels = vec![
        Level { start: 1, format: NumFormat::Decimal, text: "%1.".into(), indent: 36.0, hanging: 18.0, ..Level::default() },
        Level { start: 1, format: NumFormat::LowerLetter, text: "%1.%2)".into(), indent: 72.0, hanging: 18.0, ..Level::default() },
        Level { start: 1, format: NumFormat::Bullet, text: "\u{2022}".into(), indent: 108.0, hanging: 18.0, ..Level::default() },
    ];
    let numbering = Arc::make_mut(&mut d.numbering);
    numbering.abstracts = vec![AbstractNum { id: 7, levels, ..Default::default() }];
    numbering.nums = vec![Num { id: 3, abstract_id: 7, start_overrides: vec![(0, 4)], ..Default::default() }];
    let item = |text: &str, level: u8| {
        let mut p = para(text);
        p.props.numbering = Some(NumRef { num: 3, level });
        para_block(p)
    };
    d.body = vec![item("One", 0), item("One a", 1), item("Dot", 2)];
    let r = round(&d);
    let num = |i: usize| r.body[i].as_para().unwrap().props.numbering.expect("numbered");
    assert_eq!((num(0).level, num(1).level, num(2).level), (0, 1, 2));
    let n = r.numbering.nums.iter().find(|n| n.id == num(0).num).expect("the list");
    assert_eq!(n.start_overrides, vec![(0, 4)]);
    let a = r.numbering.abstracts.iter().find(|a| a.id == n.abstract_id).expect("its levels");
    assert_eq!(a.levels[0].text, "%1.");
    assert_eq!(a.levels[1].text, "%1.%2)");
    assert_eq!(a.levels[1].format, NumFormat::LowerLetter);
    assert_eq!(a.levels[2].text, "\u{2022}");
    assert_eq!(a.levels[2].format, NumFormat::Bullet);
    assert_eq!((a.levels[1].indent, a.levels[1].hanging), (72.0, 18.0));
}

#[test]
fn tracked_changes_round_trip() {
    use craft_wordmodel::{Revision, RevisionKind};
    let mut d = Document::new();
    d.revisions = vec![
        Revision::new(RevisionKind::Insert, "Ada", "2025-03-04T05:06:00Z"),
        Revision::new(RevisionKind::Delete, "Grace", "2025-03-05T10:20:00Z"),
    ];
    let mut p = para("kept added removed");
    p.format(5, 10, &|c| c.ins = Some(0)).unwrap();
    p.format(11, 18, &|c| c.del = Some(1)).unwrap();
    d.body = vec![para_block(p)];
    let r = round(&d);
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.plain_text(), "kept added removed");
    let ins = q.props_at(6).ins.and_then(|i| r.revisions.get(i as usize)).expect("an insertion");
    assert_eq!((ins.kind, ins.author.as_str(), ins.date.as_str()), (RevisionKind::Insert, "Ada", "2025-03-04T05:06:00Z"));
    let del = q.props_at(12).del.and_then(|i| r.revisions.get(i as usize)).expect("a deletion");
    assert_eq!((del.kind, del.author.as_str(), del.date.as_str()), (RevisionKind::Delete, "Grace", "2025-03-05T10:20:00Z"));
    assert_eq!(q.props_at(1).ins, None);
    assert_eq!(q.mark.ins, None);
}

/// Fixed `DTTM`s, with the day of the week in the top three bits.
#[test]
fn dttms_of_dates() {
    for (iso, d) in [
        ("2024-05-06T07:08:09Z", 0x27C5_31C8),
        ("2024-05-06T09:08:59.5+02:00", 0x27C5_31C8),
        ("2024-3-5", 0x47C3_2800),
        ("2000-02-29", 0x4642_E800),
        ("2016-12-31T23:59:60Z", 0xC74C_FDFB),
        // The offset moves the day and the year.
        ("2024-01-01T00:30:00+01:00", 0x07BC_FDDE),
        // The nine bits of the year hold 1900 to 2411.
        ("1900-01-01T00:00:00Z", 0x2001_0800),
        ("1900-01-01T00:59:59+01:00", 0),
        ("2411-12-31T23:59:59Z", 0xDFFC_FDFB),
        ("2412-01-01T00:00:00Z", 0),
        ("9999-12-31T23:59:59Z", 0),
        ("+10000-01-01", 0),
        ("+2147483647-12-31", 0),
        ("-2147483648-01-01", 0),
        ("2023-02-29T00:00:00Z", 0),
        ("yesterday", 0),
        ("", 0),
    ] {
        assert_eq!(super::dttm(iso), d, "{iso:?}");
    }
}

/// The dates of a document and of its revisions are saved in UTC, whatever form they have.
#[test]
fn dates_of_a_saved_file() {
    use craft_wordmodel::{Revision, RevisionKind};
    for (created, modified, revised, read) in [
        (
            "2024-03-01T00:30:15+01:00",
            "2024-3-5",
            "2024-01-01T00:30:45+01:00",
            ["2024-02-29T23:30:15Z", "2024-03-05T00:00:00Z", "2023-12-31T23:30:00Z"],
        ),
        ("2023-02-29", "2024-05-06T24:00:00Z", "2024-13-01", ["", "", ""]),
        ("+10000-01-01T00:00:00Z", "1601-01-01T00:00:01Z", "2412-01-01", ["10000-01-01T00:00:00Z", "", ""]),
    ] {
        let mut d = Document::new();
        d.core.created = created.into();
        d.core.modified = modified.into();
        d.revisions = vec![Revision::new(RevisionKind::Insert, "Ada", revised)];
        let mut p = para("added");
        p.format(0, 5, &|c| c.ins = Some(0)).unwrap();
        d.body = vec![para_block(p)];
        let r = round(&d);
        assert_eq!([r.core.created.as_str(), r.core.modified.as_str(), r.revisions[0].date.as_str()], read, "{created}");
    }
}

/// An inserted or deleted paragraph break (the paragraph mark's revision) round-trips too.
#[test]
fn tracked_paragraph_marks_round_trip() {
    use craft_wordmodel::{Revision, RevisionKind};
    let mut d = Document::new();
    d.revisions = vec![
        Revision::new(RevisionKind::Insert, "Ada", "2025-03-04T05:06:00Z"),
        Revision::new(RevisionKind::Delete, "Grace", "2025-03-05T10:20:00Z"),
    ];
    let (mut inserted, mut deleted) = (para("inserted break"), para("deleted break"));
    inserted.mark.ins = Some(0);
    deleted.mark.del = Some(1);
    d.body = vec![para_block(inserted), para_block(deleted), para_block(para("last"))];
    let r = round(&d);
    let mark = |i: usize| r.body[i].as_para().unwrap().mark.clone();
    let ins = mark(0).ins.and_then(|i| r.revisions.get(i as usize)).expect("an inserted mark");
    assert_eq!((ins.kind, ins.author.as_str()), (RevisionKind::Insert, "Ada"));
    let del = mark(1).del.and_then(|i| r.revisions.get(i as usize)).expect("a deleted mark");
    assert_eq!((del.kind, del.author.as_str()), (RevisionKind::Delete, "Grace"));
    assert_eq!((mark(2).ins, mark(2).del), (None, None));
    assert_eq!(r.body[0].as_para().unwrap().props_at(1).ins, None, "the text itself isn't marked");
}

/// A tracked insertion or deletion of a picture, a note reference or a field round-trips: the
/// reader takes each anchor's revision marks from its CHPX.
#[test]
fn tracked_object_anchors_round_trip() {
    use craft_wordmodel::{Revision, RevisionKind};
    let mut d = Document::new();
    d.revisions = vec![
        Revision::new(RevisionKind::Insert, "Ada", "2025-03-04T05:06:00Z"),
        Revision::new(RevisionKind::Delete, "Grace", "2025-03-05T10:20:00Z"),
    ];
    d.media.insert("pic.png".into(), Arc::new(png()));
    let f = d.add_part(PartKind::Footnote, vec![para_block(para("The footnote."))]);
    let inserted = CharProps { ins: Some(0), ..Default::default() };
    let deleted = CharProps { del: Some(1), ..Default::default() };
    let mut p = para("a b c d");
    let picture = InlineObject::Image {
        media: "pic.png".into(),
        w: 20.0,
        h: 10.0,
        alt: String::new(),
        float: Default::default(),
        crop: [0.0; 4],
        ole: None,
        fx: Default::default(),
    };
    let page = InlineObject::Field { instr: "PAGE".into(), result: "1".into(), locked: false, dirty: false, code: false, form: String::new() };
    let note = InlineObject::NoteRef { kind: NoteKind::Footnote, id: f, custom: String::new() };
    // Inserted back to front so the offsets stay put: picture after "a", note after "b",
    // field after "c" and an untracked field after "d".
    p.insert_object(7, page.clone(), &CharProps::default()).unwrap();
    p.insert_object(5, page, &inserted).unwrap();
    p.insert_object(3, note, &deleted).unwrap();
    p.insert_object(1, picture, &inserted).unwrap();
    d.body = vec![para_block(p)];
    let r = round(&d);
    let q = r.body[0].as_para().unwrap();
    let anchors: Vec<(&str, Option<RevisionKind>, Option<RevisionKind>)> = q
        .text
        .match_indices('\u{FFFC}')
        .zip(&q.objects)
        .map(|((at, _), o)| {
            let props = q.props_of_char(at);
            let kind = |rev: Option<u32>| rev.and_then(|i| r.revisions.get(i as usize)).map(|rev| rev.kind);
            let name = match o {
                InlineObject::Image { .. } => "picture",
                InlineObject::NoteRef { .. } => "note",
                InlineObject::Field { .. } => "field",
                _ => "other",
            };
            (name, kind(props.ins), kind(props.del))
        })
        .collect();
    assert_eq!(
        anchors,
        vec![
            ("picture", Some(RevisionKind::Insert), None),
            ("note", None, Some(RevisionKind::Delete)),
            ("field", Some(RevisionKind::Insert), None),
            ("field", None, None),
        ]
    );
}

#[test]
#[ignore = "the reader pairs bookmark ends through FBKF.ibkl once craft-libs#1817 is in"]
fn overlapping_bookmarks_keep_their_ends() {
    // Outer starts first and ends last; inner ends before it: the ends sort apart from the starts.
    let mut p = para("abcdef");
    p.insert_object(6, InlineObject::BookmarkEnd { name: "Outer".into() }, &CharProps::default()).unwrap();
    p.insert_object(4, InlineObject::BookmarkEnd { name: "Inner".into() }, &CharProps::default()).unwrap();
    p.insert_object(2, InlineObject::BookmarkStart { name: "Inner".into() }, &CharProps::default()).unwrap();
    p.insert_object(0, InlineObject::BookmarkStart { name: "Outer".into() }, &CharProps::default()).unwrap();
    let r = round(&doc_of(vec![p.clone()]));
    let q = r.body[0].as_para().unwrap();
    let marks = |p: &Paragraph| -> Vec<String> {
        p.objects
            .iter()
            .filter_map(|o| match o {
                InlineObject::BookmarkStart { name } => Some(format!("+{name}")),
                InlineObject::BookmarkEnd { name } => Some(format!("-{name}")),
                _ => None,
            })
            .collect()
    };
    assert_eq!(marks(q), marks(&p));
    assert_eq!(q.text, p.text);
}

/// What the writer writes for a character's vertical position: superscript and subscript as
/// `sprmCIss`, a raised or lowered position as `sprmCHpsPos`, character spacing as
/// `sprmCDxaSpace`. The reader reads `sprmCIss` and `sprmCHpsPos` once craft-libs#2920 is in.
#[test]
#[ignore = "the reader reads sprmCIss and sprmCHpsPos once craft-libs#2920 is in"]
fn position_and_spacing_round_trip() {
    let mut p = para("sup sub up sp");
    p.format(0, 3, &|c| c.vert_align = Some(VertAlign::Superscript)).unwrap();
    p.format(4, 7, &|c| c.vert_align = Some(VertAlign::Subscript)).unwrap();
    p.format(8, 10, &|c| c.position = Some(3.0)).unwrap();
    p.format(11, 13, &|c| c.spacing = Some(1.5)).unwrap();
    let r = round(&doc_of(vec![p]));
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.props_at(1).vert_align, Some(VertAlign::Superscript));
    assert_eq!(q.props_at(5).vert_align, Some(VertAlign::Subscript));
    assert_eq!(q.props_at(9).position, Some(3.0));
    assert_ne!(q.props_at(9).vert_align, Some(VertAlign::Superscript));
    assert_eq!(q.props_at(12).spacing, Some(1.5));
}

/// Expanded and condensed spacing, horizontal scale and kerning survive a round trip, and
/// kerning turned off stays off rather than becoming a threshold.
#[test]
fn character_spacing_scale_and_kerning_round_trip() {
    let mut p = para("wide tight narrow kern nokern");
    p.format(0, 4, &|c| c.spacing = Some(1.5)).unwrap();
    p.format(5, 10, &|c| c.spacing = Some(-0.75)).unwrap();
    p.format(11, 17, &|c| c.scale = Some(80.0)).unwrap();
    p.format(18, 22, &|c| c.kern = Some(12.0)).unwrap();
    p.format(23, 29, &|c| c.kern = Some(0.0)).unwrap();
    let r = round(&doc_of(vec![p]));
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.props_at(1).spacing, Some(1.5));
    assert_eq!(q.props_at(6).spacing, Some(-0.75));
    assert_eq!(q.props_at(12).scale, Some(80.0));
    assert_eq!(q.props_at(19).kern, Some(12.0));
    assert_eq!(q.props_at(24).kern, Some(0.0));
    assert_eq!(q.props_at(1).kern, None);
}

/// The heavy dash underline is Kul 0x17 (`kulDashHeavy`): the legacy writer encodes it there
/// and the reader reads that form back at its weight.
#[test]
fn a_heavy_dash_underline_round_trips_at_its_weight() {
    let mut p = para("heavy dash");
    p.format(0, 10, &|c| c.underline = Some(Underline::DashHeavy)).unwrap();
    let r = round(&doc_of(vec![p.clone()]));
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.plain_text(), p.plain_text());
    assert_eq!(q.props_at(5).underline, Some(Underline::DashHeavy), "{:?}", q.props_at(5).underline);
}

/// Double strikethrough, emboss and the double-wave underline. The reader reads them once
/// craft-libs#1969 is fixed.
#[test]
#[ignore = "the reader reads sprmCFDStrike, sprmCFEmboss and Kul 0x2B once craft-libs#1969 is fixed"]
fn character_effects_round_trip() {
    let mut p = para("dbl emb");
    p.format(0, 3, &|c| c.double_strike = Some(true)).unwrap();
    p.format(4, 7, &|c| {
        c.emboss = Some(true);
        c.underline = Some(Underline::DoubleWave);
    })
    .unwrap();
    let r = round(&doc_of(vec![p]));
    let q = r.body[0].as_para().unwrap();
    assert_eq!(q.props_at(1).double_strike, Some(true));
    assert_eq!(q.props_at(5).emboss, Some(true));
    assert_eq!(q.props_at(5).underline, Some(Underline::DoubleWave));
}

#[test]
#[ignore = "the reader reads sprmCHighlight as an Ico once craft-libs#1854 is in"]
fn every_highlight_colour_round_trips() {
    for h in Highlight::ALL {
        let mut p = para("x");
        p.format(0, 1, &|c| c.highlight = Some(h)).unwrap();
        let r = round(&doc_of(vec![p]));
        assert_eq!(r.body[0].as_para().unwrap().props_at(0).highlight, Some(h), "{h:?}");
    }
}

/// A section's column count survives a save.
#[test]
fn section_columns_round_trip() {
    let mut d = Document::new();
    d.last_section.columns = Columns { count: 3, space: 18.0, ..Default::default() };
    d.body = vec![para_block(para("Three columns"))];
    let r = round(&d);
    assert_eq!(r.last_section.columns.count, 3);
}

/// The page-number start and format, the column spacing, and the paragraph's shading, widow
/// control and contextual spacing, as the writer writes them. Each needs a reader change that is
/// still open: page numbers craft-libs#1354, column spacing and widow control craft-libs#1799,
/// shading craft-libs#1808, contextual spacing craft-libs#1969.
#[test]
#[ignore = "needs the reader changes in craft-libs#1354, #1799 and #1808, and craft-libs#1969"]
fn page_numbering_and_paragraph_shading_round_trip() {
    let mut d = Document::new();
    d.last_section.page_num_start = Some(5);
    d.last_section.page_num_format = craft_wordmodel::section::NumFormat::LowerRoman;
    d.last_section.columns = Columns { count: 3, space: 18.0, ..Default::default() };
    let mut p = para("Shaded");
    p.props.shading = Some(craft_wordmodel::Rgb(0xDD, 0xEE, 0xFF));
    p.props.widow_control = Some(false);
    p.props.contextual_spacing = Some(true);
    d.body = vec![para_block(p)];
    let r = round(&d);
    assert_eq!(r.last_section.page_num_start, Some(5));
    assert_eq!(r.last_section.page_num_format, craft_wordmodel::section::NumFormat::LowerRoman);
    assert_eq!((r.last_section.columns.count, r.last_section.columns.space), (3, 18.0));
    let q = &r.body[0].as_para().unwrap().props;
    assert_eq!(q.shading, Some(craft_wordmodel::Rgb(0xDD, 0xEE, 0xFF)));
    assert_eq!(q.widow_control, Some(false));
    assert_eq!(q.contextual_spacing, Some(true));
}

fn table_of(grid: Vec<f32>, rows: Vec<Vec<Cell>>) -> Table {
    Table {
        props: TableProps::default(),
        grid,
        rows: rows.into_iter().map(|cells| Row { props: RowProps::default(), cells, controls: Default::default() }).collect(),
        controls: Default::default(),
    }
}

#[test]
fn nested_tables_become_paragraphs_of_their_cell() {
    let inner = table_of(vec![50.0, 50.0], vec![vec![cell("i1"), cell("i2")]]);
    let mut outer_cell = cell("before");
    outer_cell.blocks.push(Arc::new(Block::Table(inner)));
    let mut d = Document::new();
    d.body = vec![Arc::new(Block::Table(table_of(vec![200.0], vec![vec![outer_cell]]))), para_block(para("end"))];
    let r = round(&d);
    let t = r.body[0].as_table().expect("the outer table");
    let texts: Vec<String> = t.rows[0].cells[0].blocks.iter().filter_map(|b| b.as_para().map(|p| p.plain_text())).collect();
    assert_eq!(texts, vec!["before", "i1", "i2"]);
}

#[test]
fn a_table_ending_the_document_gets_a_paragraph_after_it() {
    let mut d = Document::new();
    d.body = vec![Arc::new(Block::Table(table_of(vec![100.0], vec![vec![cell("only")]])))];
    let r = round(&d);
    assert!(r.body[0].as_table().is_some());
    assert_eq!(texts(&r), vec![String::new()]);
}

#[test]
fn rows_wider_than_the_format_keep_their_first_cells() {
    let cells: Vec<Cell> = (0..80).map(|i| cell(&format!("c{i}"))).collect();
    let mut d = Document::new();
    d.body = vec![Arc::new(Block::Table(table_of(vec![10.0; 80], vec![cells]))), para_block(para("after"))];
    // Never a panic; the first 63 cells (the format's most) keep their text.
    let r = round(&d);
    let all: Vec<String> = r
        .body
        .iter()
        .flat_map(|b| match &**b {
            Block::Para(p) => vec![p.plain_text()],
            Block::Table(t) => {
                t.rows.iter().flat_map(|r| r.cells.iter()).flat_map(|c| c.blocks.iter()).filter_map(|b| b.as_para().map(|p| p.plain_text())).collect()
            }
        })
        .collect();
    for i in [0, 30, 62, 79] {
        assert!(all.iter().any(|t| t == &format!("c{i}")), "c{i} missing: {all:?}");
    }
    assert_eq!(texts(&r).last().map(String::as_str), Some("after"));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]
    /// Any text, with any run boundaries and formatting, writes without panicking and reads back
    /// as the same text.
    #[test]
    fn any_text_round_trips(lines in proptest::collection::vec("\\PC{0,40}", 1..8), bold in proptest::collection::vec(proptest::prelude::any::<bool>(), 8)) {
        let paras: Vec<Paragraph> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let clean: String = l.chars().filter(|c| !c.is_control() && *c != '\u{FFFC}').collect();
                let mut p = para(&clean);
                if bold.get(i).copied().unwrap_or(false) && !clean.is_empty() {
                    let end = clean.char_indices().nth(clean.chars().count() / 2).map_or(clean.len(), |(i, _)| i);
                    p.format(0, end, &|c| c.bold = Some(true)).unwrap();
                }
                p
            })
            .collect();
        let d = doc_of(paras);
        let r = round(&d);
        proptest::prop_assert_eq!(texts(&r), texts(&d));
    }
}

/// The thin/thick compound border lines (`brcType` 0x0B-0x13) keep their style through a save,
/// rather than coming back as single lines.
#[test]
fn compound_border_lines_round_trip() {
    let styles = [
        BorderStyle::ThinThickSmallGap,
        BorderStyle::ThickThinSmallGap,
        BorderStyle::ThinThickThinSmallGap,
        BorderStyle::ThinThickMediumGap,
        BorderStyle::ThickThinMediumGap,
        BorderStyle::ThinThickThinMediumGap,
        BorderStyle::ThinThickLargeGap,
        BorderStyle::ThickThinLargeGap,
        BorderStyle::ThinThickThinLargeGap,
    ];
    let mut d = Document::new();
    d.body = styles
        .iter()
        .map(|&style| {
            let mut p = para("Bordered");
            p.props.borders = Some(Borders { bottom: Some(Border { style, width: 3.0, color: None, space: 1.0 }), ..Default::default() });
            para_block(p)
        })
        .collect();
    let r = round(&d);
    let got: Vec<_> = r.body.iter().filter_map(|b| b.as_para()).filter_map(|p| p.props.borders.as_ref()?.bottom.map(|b| b.style)).collect();
    assert_eq!(got, styles);
}

/// Original [MS-DOC] section-property records: the compatibility start precedes the
/// full-width version (2.2.5), with the recommended legacy limit and required u32 limit (2.6.4).
#[test]
fn section_page_numbers_writer_emits_legacy_then_full_start() {
    for (start, expected) in [(Some(70_007), Some((32_766u16, 70_007u32))), (Some(u32::MAX), Some((32_766, 0x7FFF_FFFE))), (None, None)] {
        let props = SectionProps { page_num_start: start, page_num_format: craft_wordmodel::section::NumFormat::LowerRoman, ..Default::default() };
        let encoded = super::grpprl::sepx(&props);
        let numbering: Vec<_> = crate::sprm::iter(&encoded.0)
            .filter(|prl| matches!(prl.op, 0x3011 | 0x501C | 0x7044 | 0x300E))
            .map(|prl| (prl.op, prl.operand.to_vec()))
            .collect();
        let operand = |op| numbering.iter().rev().find(|(code, _)| *code == op).map(|(_, bytes)| bytes.as_slice());
        assert_eq!(operand(0x300E), Some([2].as_slice()), "the numbering format is independent from restart");
        if let Some((legacy, full)) = expected {
            assert_eq!(operand(0x3011), Some([1].as_slice()));
            assert_eq!(operand(0x501C), Some(legacy.to_le_bytes().as_slice()));
            assert_eq!(operand(0x7044), Some(full.to_le_bytes().as_slice()));
            let legacy_at = numbering.iter().rposition(|(op, _)| *op == 0x501C).expect("legacy start");
            let full_at = numbering.iter().rposition(|(op, _)| *op == 0x7044).expect("full-width start");
            assert!(legacy_at < full_at, "the newer start must take effect after its compatibility form");
        } else {
            for op in [0x3011, 0x501C, 0x7044] {
                assert!(operand(op).is_none(), "a continuing section does not save a restart/start property");
            }
        }
    }
}

#[test]
fn section_page_numbers_survive_public_write_read() {
    for start in [70_007, 0x7FFF_FFFE] {
        let mut first = para("Opening");
        first.section = Some(Box::new(SectionProps {
            page_num_start: Some(start),
            page_num_format: craft_wordmodel::section::NumFormat::LowerRoman,
            ..Default::default()
        }));
        let mut doc = doc_of(vec![first, para("Continuation")]);
        doc.last_section.page_num_format = craft_wordmodel::section::NumFormat::UpperLetter;
        let reopened = round(&doc);
        assert_eq!(texts(&reopened), texts(&doc));
        let first = reopened.body[0].as_para().and_then(|p| p.section.as_ref()).expect("saved first section");
        assert_eq!(first.page_num_start, Some(start), "save must not reduce the start to the legacy operand's range");
        assert_eq!(first.page_num_format, craft_wordmodel::section::NumFormat::LowerRoman);
        assert_eq!(reopened.last_section.page_num_start, None, "the last section still continues");
        assert_eq!(reopened.last_section.page_num_format, craft_wordmodel::section::NumFormat::UpperLetter);
    }
}

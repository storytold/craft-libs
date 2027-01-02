//! Round trips: a presentation written here and read back by this crate's reader.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use craft_pptx::text::{Align, Bullet, LevelStyle, ParaProps};
use craft_pptx::{
    ColorRef, Defaults, Fill, Line, Paragraph, PhType, Placeholder, Presentation, Rgba, Run, RunProps, Shape, ShapeId, ShapeKind, Size, Slide,
    SlideId, TextBody, Xfrm,
};

use crate::doc::rt;
use crate::tests::AppDefaults;

fn png() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 200, 30, 255])).write_to(&mut buf, image::ImageFormat::Png).unwrap();
    buf.into_inner()
}

fn shape(id: u32, x: [f64; 4]) -> Shape {
    Shape { id: ShapeId(id), name: format!("Shape {id}"), xfrm: Some(Xfrm::new(x[0], x[1], x[2], x[3])), ..Default::default() }
}

/// A deck with a title, a formatted text box, a filled shape, a picture, a group, notes and a
/// hidden second slide.
fn deck() -> Presentation {
    let size = Size::new(720.0, 540.0);
    let (master, next) = AppDefaults.master(size, 0);
    let layout = master.layouts.iter().find(|l| l.kind == craft_pptx::LayoutType::TitleAndContent).unwrap().id;
    let blank = master.layouts.iter().find(|l| l.kind == craft_pptx::LayoutType::Blank).unwrap().id;
    let mut p = Presentation { slide_size: size, notes_size: Size::new(540.0, 720.0), next_id: next + 1, ..Default::default() };
    p.masters.push(Arc::new(master));
    let media = p.add_media("image1.png", "image/png", png()).unwrap();

    let mut title = shape(1001, [40.0, 30.0, 640.0, 80.0]);
    title.ph = Some(Placeholder { kind: PhType::Title, ..Default::default() });
    title.text = Some(TextBody::from_text("Quarterly review"));

    let mut tb = shape(1002, [60.0, 150.0, 300.0, 100.0]);
    tb.text_box = true;
    let red = Fill::solid(ColorRef::rgb(Rgba::rgb(200, 20, 20)));
    let run =
        |text: &str, bold: bool| Run::with(text, RunProps { bold: Some(bold), size: Some(28.0), fill: Some(red.clone()), ..Default::default() });
    tb.text = Some(TextBody {
        paragraphs: vec![
            Paragraph { runs: vec![run("Plain ", false), run("bold", true)], ..Default::default() },
            Paragraph {
                level: 1,
                props: ParaProps { align: Some(Align::Center), bullet: Some(Bullet::Char { char: "•".into() }), ..Default::default() },
                runs: vec![run("Second Ω é", false)],
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    let mut rect = shape(1003, [400.0, 150.0, 200.0, 120.0]);
    rect.fill = Some(Fill::solid(ColorRef::rgb(Rgba::rgb(30, 60, 220))));
    rect.line = Some(Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 0)), 3.0));
    rect.xfrm.as_mut().unwrap().rot = 30.0;

    let mut pic = shape(1004, [60.0, 300.0, 150.0, 100.0]);
    pic.kind = ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, ..Default::default() } };

    let mut a = shape(1006, [0.0, 0.0, 100.0, 100.0]);
    a.fill = Some(Fill::solid(ColorRef::rgb(Rgba::rgb(250, 200, 0))));
    let mut b = shape(1007, [100.0, 100.0, 100.0, 100.0]);
    b.geom = craft_pptx::Geom::Preset { name: "ellipse".into(), adj: vec![] };
    let mut group = shape(1005, [400.0, 320.0, 100.0, 100.0]);
    group.kind = ShapeKind::Group { children: vec![a, b], child: Xfrm::new(0.0, 0.0, 200.0, 200.0) };

    p.slides.push(Arc::new(Slide {
        id: SlideId(256),
        layout,
        shapes: vec![title, tb, rect, pic, group],
        notes: TextBody::from_text("Speak slowly\nThen stop"),
        show_master_shapes: true,
        ..Default::default()
    }));
    p.slides.push(Arc::new(Slide {
        id: SlideId(257),
        layout: blank,
        hidden: true,
        shapes: vec![shape(1010, [10.0, 10.0, 50.0, 50.0])],
        ..Default::default()
    }));
    p
}

fn read(bytes: &[u8]) -> Presentation {
    assert!(crate::sniff(bytes));
    crate::import(bytes, &AppDefaults).unwrap()
}

fn find(s: &Slide, f: impl Fn(&Shape) -> bool) -> &Shape {
    s.shapes.iter().find(|sh| f(sh)).unwrap()
}

#[test]
fn a_written_deck_reads_back_with_its_slides_text_and_shapes() {
    let p = deck();
    let back = read(&crate::export(&p).unwrap());
    assert_eq!(back.slides.len(), p.slides.len());
    let s = &back.slides[0];
    let title = find(s, |sh| sh.ph_type() == Some(PhType::Title));
    assert_eq!(title.text.as_ref().unwrap().text(), "Quarterly review");
    assert_eq!(s.notes.text(), "Speak slowly\nThen stop");
    assert!(back.slides[1].hidden && !s.hidden);

    let tb = find(s, |sh| sh.text.as_ref().is_some_and(|t| t.text().starts_with("Plain")));
    let t = tb.text.as_ref().unwrap();
    assert_eq!(t.text(), "Plain bold\nSecond Ω é");
    let bold: Vec<bool> = t.paragraphs[0].runs.iter().map(|r| r.props.bold == Some(true)).collect();
    assert_eq!(bold, [false, true]);
    let second = &t.paragraphs[1];
    assert_eq!((second.level, second.props.align), (1, Some(Align::Center)));
    assert!(matches!(&second.props.bullet, Some(Bullet::Char { char }) if char == "•"));
    let run = &t.paragraphs[0].runs[0].props;
    assert_eq!(run.size, Some(28.0));
    assert_eq!(run.fill, Some(Fill::solid(ColorRef::rgb(Rgba::rgb(200, 20, 20)))));
    let x = tb.xfrm.unwrap();
    assert!((x.x - 60.0).abs() < 0.2 && (x.w - 300.0).abs() < 0.2, "{x:?}");

    let rect = find(s, |sh| sh.fill == Some(Fill::solid(ColorRef::rgb(Rgba::rgb(30, 60, 220)))));
    let rx = rect.xfrm.unwrap();
    assert!((rx.rot - 30.0).abs() < 0.01 && (rx.w - 200.0).abs() < 0.2);
    let line = rect.line.as_ref().unwrap();
    assert!((line.width.unwrap() - 3.0).abs() < 0.01);

    let pic = find(s, |sh| matches!(sh.kind, ShapeKind::Picture { .. }));
    let ShapeKind::Picture { fill } = &pic.kind else { panic!("not a picture") };
    assert_eq!(back.media(fill.media).unwrap().data.as_slice(), png().as_slice());

    let group = find(s, |sh| matches!(sh.kind, ShapeKind::Group { .. }));
    let ShapeKind::Group { children, .. } = &group.kind else { panic!("not a group") };
    assert_eq!(children.len(), 2);
    // The second child sits in the group's lower right quarter.
    let (g, c) = (group.xfrm.unwrap(), children[1].xfrm.unwrap());
    assert!(c.x > g.x + g.w / 2.0 - 0.5 && c.y > g.y + g.h / 2.0 - 0.5, "{c:?} in {g:?}");
    assert_eq!(children[1].geom, craft_pptx::Geom::Preset { name: "ellipse".into(), adj: vec![] });
}

#[test]
fn a_deck_read_from_a_file_writes_back_the_same_text() {
    let first = crate::import(&crate::tests::file(), &AppDefaults).unwrap();
    let again = read(&crate::export(&first).unwrap());
    let texts = |p: &Presentation| {
        p.slides
            .iter()
            .map(|s| (s.shapes.iter().filter_map(|sh| sh.text.as_ref().map(TextBody::text)).collect::<Vec<_>>(), s.notes.text()))
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&again), texts(&first));
    assert_eq!(again.slides.iter().map(|s| s.hidden).collect::<Vec<_>>(), first.slides.iter().map(|s| s.hidden).collect::<Vec<_>>());
}

#[test]
fn what_the_file_cannot_hold_is_named() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut ink = shape(1020, [0.0, 0.0, 10.0, 10.0]);
    ink.kind = ShapeKind::Ink { strokes: vec![] };
    s.shapes.push(ink);
    let mut button = shape(1021, [20.0, 20.0, 10.0, 10.0]);
    button.click = Some(craft_pptx::text::Hyperlink {
        action: craft_pptx::text::Action::NextSlide,
        tooltip: String::new(),
        highlight_click: false,
        sound: None,
        stop_sound: false,
        zoom_return: None,
    });
    s.shapes.push(button);
    let mut gear = shape(1022, [40.0, 20.0, 10.0, 10.0]);
    gear.geom = craft_pptx::Geom::Preset { name: "gear6".into(), adj: vec![] };
    s.shapes.push(gear);
    let mut oval = shape(1023, [60.0, 20.0, 10.0, 10.0]);
    oval.text_box = true;
    oval.geom = craft_pptx::Geom::Preset { name: "ellipse".into(), adj: vec![] };
    oval.text = Some(TextBody::from_text("Round"));
    s.shapes.push(oval);
    let written = s.shapes.len();
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("ink")), "{lost:?}");
    assert!(lost.iter().any(|l| l.contains("links")), "{lost:?}");
    // A preset PowerPoint 97 has no shape type for is named, and the check says so beforehand.
    assert!(lost.iter().any(|l| l.contains("rectangles") && l.contains("gear6")), "{lost:?}");
    assert!(!crate::writable_preset("gear6") && crate::writable_preset("rightArrow"));
    let back = read(&bytes);
    assert!(back.slides[0].shapes.len() < written);
    let gear = find(&back.slides[0], |sh| sh.name == "Shape 1022");
    assert!(matches!(&gear.geom, craft_pptx::Geom::Preset { name, .. } if name == "rect"), "{:?}", gear.geom);
    // A text box drawn as another shape keeps that shape.
    let oval = find(&back.slides[0], |sh| sh.name == "Shape 1023");
    assert!(matches!(&oval.geom, craft_pptx::Geom::Preset { name, .. } if name == "ellipse"), "{:?}", oval.geom);
    // Only the ink is left out.
    let names: Vec<&str> = back.slides[0].shapes.iter().map(|s| s.name.as_str()).collect();
    for kept in p.slides[0].shapes.iter().filter(|s| !matches!(s.kind, ShapeKind::Ink { .. })) {
        assert!(names.contains(&kept.name.as_str()), "{} missing from {names:?}", kept.name);
    }
    let (_, clean) = crate::export_report(&deck()).unwrap();
    assert!(clean.is_empty(), "{clean:?}");
}

#[test]
fn a_slides_title_text_is_in_the_slide_list_where_the_outline_reads_it() {
    let bytes = crate::export(&deck()).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let stream = file.read_path_capped(crate::DOCUMENT_STREAM, bytes.len() as u64).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let d = crate::doc::read(&user, &stream).unwrap();
    // The first slide's title is outline text; the free text box keeps its own.
    assert_eq!(d.slides[0].outline.len(), 1);
    assert!(d.slides[1].outline.is_empty());
    let back = read(&bytes);
    let title = find(&back.slides[0], |sh| sh.ph_type() == Some(PhType::Title));
    assert_eq!(title.text.as_ref().unwrap().text(), "Quarterly review");
}

/// The document stream's top-level records, and the records under `kind` (searched depth first).
fn records(bytes: &[u8]) -> Vec<u8> {
    let file = craft_cfb::CompoundFile::open(bytes).unwrap();
    file.read_path_capped(crate::DOCUMENT_STREAM, bytes.len() as u64).unwrap()
}

fn each_record(b: &[u8], f: &mut dyn FnMut(&crate::record::Rec)) {
    for r in crate::record::Records::new(b) {
        f(&r);
        if r.ver == 0xF {
            each_record(r.data, f);
        }
    }
}

#[test]
fn record_versions_are_the_ones_the_format_requires() {
    let stream = records(&crate::export(&deck()).unwrap());
    let mut seen = vec![];
    each_record(&stream, &mut |r| {
        if let Some(v) = match r.kind {
            rt::DOCUMENT_ATOM | rt::NOTES_ATOM => Some(1),
            rt::SLIDE_ATOM => Some(2),
            _ => None,
        } {
            seen.push((r.kind, r.ver, v));
        }
    });
    for kind in [rt::DOCUMENT_ATOM, rt::SLIDE_ATOM, rt::NOTES_ATOM] {
        assert!(seen.iter().any(|s| s.0 == kind), "{kind:#x} missing");
    }
    assert!(seen.iter().all(|(_, have, want)| have == want), "{seen:?}");
}

#[test]
fn shape_ids_stay_unique_when_a_drawing_fills_its_cluster() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.shapes.extend((0..1100).map(|i| shape(5000 + i, [1.0, 1.0, 5.0, 5.0])));
    let stream = records(&crate::export(&p).unwrap());
    let mut ids = vec![];
    each_record(&stream, &mut |r| {
        if r.kind == rt::FSP {
            ids.extend(r.u32(0));
        }
    });
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert!(n > 1100);
    assert_eq!(ids.len(), n, "a shape id is used twice");
}

#[test]
fn a_deck_with_more_pages_than_drawing_ids_is_refused() {
    let mut p = deck();
    let more = p.slides[0].clone();
    p.slides.extend((0..2100).map(|_| more.clone()));
    assert!(matches!(crate::export(&p), Err(crate::WriteError::TooLarge(_))));
}

#[test]
fn body_text_written_before_the_title_still_takes_the_second_outline_slot() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut body = shape(1030, [40.0, 120.0, 640.0, 300.0]);
    body.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    body.text = Some(TextBody::from_text("Agenda"));
    s.shapes.insert(0, body);
    let bytes = crate::export(&p).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    // Each block's header is numbered by its place, the title's first.
    let headers: Vec<(u16, u32)> =
        d.slides[0].outline.iter().map(|b| b.clone().next().map(|h| (h.instance, h.u32(0).unwrap_or(9))).unwrap()).collect();
    assert_eq!(headers, [(0, super::text::ty::TITLE), (1, super::text::ty::BODY)]);
    let back = read(&bytes);
    let text = |k: PhType| find(&back.slides[0], |sh| sh.ph_type() == Some(k)).text.as_ref().unwrap().text();
    assert_eq!((text(PhType::Title), text(PhType::Body)), ("Quarterly review".to_string(), "Agenda".to_string()));
}

#[test]
fn body_text_without_a_title_stays_in_its_shape_with_its_numbering() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.shapes.retain(|sh| sh.ph_type() != Some(PhType::Title));
    let mut body = shape(1030, [40.0, 120.0, 640.0, 300.0]);
    body.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    let num = Some(Bullet::AutoNum { scheme: "arabicPeriod".into(), start_at: 2 });
    body.text = Some(TextBody {
        paragraphs: vec![Paragraph {
            props: ParaProps { bullet: num.clone(), ..Default::default() },
            runs: vec![Run::new("Agenda")],
            ..Default::default()
        }],
        ..Default::default()
    });
    s.shapes.push(body);
    let bytes = crate::export(&p).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    // The layout's first slot is the title's, so the body can't take it.
    assert!(d.slides[0].outline.is_empty());
    let back = read(&bytes);
    let body = find(&back.slides[0], |sh| sh.ph_type() == Some(PhType::Body)).text.as_ref().unwrap();
    assert_eq!(body.text(), "Agenda");
    assert_eq!(body.paragraphs[0].props.bullet, num);
}

#[test]
fn numbered_paragraphs_read_back_numbered_in_outline_text_and_text_boxes() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let numbered =
        |scheme: &str, start_at: u32| ParaProps { bullet: Some(Bullet::AutoNum { scheme: scheme.into(), start_at }), ..Default::default() };
    let mut body = shape(1030, [40.0, 120.0, 640.0, 300.0]);
    body.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    body.text = Some(TextBody {
        paragraphs: vec![
            Paragraph { props: numbered("romanUcPeriod", 1), runs: vec![Run::new("One")], ..Default::default() },
            Paragraph { props: ParaProps { bullet: Some(Bullet::None), ..Default::default() }, runs: vec![Run::new("Plain")], ..Default::default() },
        ],
        ..Default::default()
    });
    s.shapes.push(body);
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    tb.text.as_mut().unwrap().paragraphs[1].props.bullet = Some(Bullet::AutoNum { scheme: "alphaLcParenR".into(), start_at: 3 });
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    let bullets = |name: &str| -> Vec<Option<Bullet>> {
        find(&back.slides[0], |sh| sh.name == name).text.as_ref().unwrap().paragraphs.iter().map(|p| p.props.bullet.clone()).collect()
    };
    assert_eq!(bullets("Shape 1030")[0], Some(Bullet::AutoNum { scheme: "romanUcPeriod".into(), start_at: 1 }));
    assert_eq!(bullets("Shape 1030")[1], Some(Bullet::None));
    assert_eq!(bullets("Shape 1002")[1], Some(Bullet::AutoNum { scheme: "alphaLcParenR".into(), start_at: 3 }));
    // One numbering container; each entry's header points at its block's place in the outline.
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    let tags = d.document.child(rt::LIST).and_then(|l| l.child(rt::PROG_TAGS)).unwrap();
    let data = crate::doc::ppt9_data(&tags).unwrap();
    let containers: Vec<_> = crate::record::Records::new(data).filter(|r| r.kind == rt::OUTLINE_TEXT_PROPS9).collect();
    assert_eq!(containers.len(), 1);
    let places: Vec<(u16, u32)> =
        d.slides[0].outline.iter().map(|b| b.clone().next().map(|h| (h.instance, h.u32(0).unwrap_or(9))).unwrap()).collect();
    let entries: Vec<(u16, u32)> =
        containers[0].children().filter(|r| r.kind == rt::OUTLINE_TEXT_PROPS_HEADER).map(|h| (h.instance, h.u32(4).unwrap())).collect();
    assert!(entries.len() > 1);
    assert!(entries.iter().all(|e| places.contains(e)), "{entries:?} not in {places:?}");
}

#[test]
fn a_numbering_that_comes_back_after_another_keeps_its_format() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let numbered = |scheme: &str| ParaProps { bullet: Some(Bullet::AutoNum { scheme: scheme.into(), start_at: 1 }), ..Default::default() };
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    let schemes = ["arabicPeriod", "alphaUcPeriod", "arabicPeriod"];
    tb.text.as_mut().unwrap().paragraphs =
        schemes.iter().map(|k| Paragraph { props: numbered(k), runs: vec![Run::new(*k)], ..Default::default() }).collect();
    let back = read(&crate::export(&p).unwrap());
    let got: Vec<Option<Bullet>> =
        find(&back.slides[0], |sh| sh.name == "Shape 1002").text.as_ref().unwrap().paragraphs.iter().map(|p| p.props.bullet.clone()).collect();
    let want: Vec<Option<Bullet>> = schemes.iter().map(|k| numbered(k).bullet).collect();
    assert_eq!(got, want);
}

#[test]
fn groups_keep_their_turn_and_hidden_flag_and_gradients_their_colours() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let group = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1005)).unwrap();
    group.xfrm.as_mut().unwrap().rot = 30.0;
    group.hidden = true;
    let rect = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
    let c = |r, g, b| ColorRef::rgb(Rgba::rgb(r, g, b));
    let stop = |pos: f64, color: ColorRef| craft_pptx::style::GradientStop { pos, color };
    rect.fill = Some(Fill::Gradient(craft_pptx::style::Gradient {
        stops: vec![stop(0.0, c(255, 0, 0)), stop(0.4, c(0, 255, 0)), stop(1.0, c(0, 0, 255))],
        shape: Some(craft_pptx::style::GradientShape::Linear { angle: 90.0, scaled: false }),
        flip: None,
        rotate_with_shape: Some(true),
        tile: [0.0; 4],
    }));
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    let g = find(&back.slides[0], |sh| sh.name == "Shape 1005");
    assert!(g.hidden);
    assert!((g.xfrm.unwrap().rot - 30.0).abs() < 0.01);
    let Some(Fill::Gradient(gr)) = &find(&back.slides[0], |sh| sh.name == "Shape 1003").fill else { panic!("no gradient") };
    let colours: Vec<Rgba> = gr.stops.iter().map(|s| s.color.resolve(&back.masters[0].scheme(), None)).collect();
    assert_eq!(colours, [Rgba::rgb(255, 0, 0), Rgba::rgb(0, 255, 0), Rgba::rgb(0, 0, 255)]);
    assert!(gr.stops.windows(2).all(|w| w[0].pos < w[1].pos));
}

#[test]
fn a_slide_on_a_layout_with_its_own_background_keeps_it() {
    let mut p = deck();
    let m = Arc::make_mut(&mut p.masters[0]);
    let id = p.slides[0].layout;
    let green = Fill::solid(ColorRef::rgb(Rgba::rgb(0, 160, 0)));
    m.layouts.iter_mut().find(|l| l.id == id).unwrap().background = Some(craft_pptx::Background::Fill { fill: green.clone() });
    let back = read(&crate::export(&p).unwrap());
    assert_eq!(back.slides[0].background, Some(craft_pptx::Background::Fill { fill: green }));
    assert_eq!(back.slides[1].background, None);
}

#[test]
fn the_document_footer_settings_read_back() {
    let mut p = deck();
    p.header_footer = craft_pptx::HeaderFooter { footer: true, footer_text: "Workshop".into(), slide_number: true, ..Default::default() };
    let back = read(&crate::export(&p).unwrap());
    assert!(back.header_footer.footer && back.header_footer.slide_number);
    assert_eq!(back.header_footer.footer_text, "Workshop");
}

#[test]
fn table_diagonals_centring_and_thin_rows_read_back() {
    let mut t = table();
    let red = Line::solid(ColorRef::rgb(Rgba::rgb(200, 0, 0)), 1.0);
    t.rows[0].cells[0].diag_down = Some(red.clone());
    t.rows[0].cells[1].diag_up = Some(red.clone());
    t.rows[1].cells[0].anchor_ctr = Some(true);
    t.rows[1].height = 0.25;
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[1]);
    let mut sh = shape(1030, [100.0, 100.0, 360.0, 150.0]);
    sh.kind = ShapeKind::Table(t);
    s.shapes.push(sh);
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("half a point")), "{lost:?}");
    let back = read(&bytes);
    let sh = find(&back.slides[1], |sh| matches!(sh.kind, ShapeKind::Table(_)));
    let ShapeKind::Table(t) = &sh.kind else { panic!("not a table") };
    // The thin row is still a row, so its cells keep their text.
    assert_eq!(t.n_rows(), 3);
    assert_eq!(t.rows[1].cells[0].text.text(), "r1c0");
    let (a, b) = (&t.rows[0].cells[0], &t.rows[0].cells[1]);
    assert!(a.diag_down.is_some() && a.diag_up.is_none(), "{a:?}");
    assert!(b.diag_up.is_some() && b.diag_down.is_none() && b.grid_span == 2, "{b:?}");
    assert_eq!(t.rows[1].cells[0].text.body.anchor_ctr, Some(true));
}

#[test]
fn table_cells_and_borders_that_do_not_fit_the_grid_stay_a_group() {
    let at = |x: f64, y: f64, w: f64, h: f64, text: &str| Shape {
        xfrm: Some(Xfrm::new(x, y, w, h)),
        text: Some(TextBody::from_text(text)),
        ..Default::default()
    };
    let border = |x: f64, y: f64, w: f64, h: f64, rgb: u8| Shape {
        xfrm: Some(Xfrm::new(x, y, w, h)),
        geom: craft_pptx::Geom::Preset { name: "line".into(), adj: vec![] },
        line: Some(Line::solid(ColorRef::rgb(Rgba::rgb(rgb, 0, 0)), 1.0)),
        ..Default::default()
    };
    // A cell too narrow for a grid column of its own.
    assert!(crate::table::from_shapes(&[at(0.0, 0.0, 0.25, 20.0, "thin"), at(0.25, 0.0, 40.0, 20.0, "wide")], None).is_none());
    // A merged cell whose side is drawn in two colours.
    let cells = [at(0.0, 0.0, 40.0, 40.0, "tall"), at(40.0, 0.0, 40.0, 20.0, "b"), at(40.0, 20.0, 40.0, 20.0, "c")];
    let mut kids = cells.to_vec();
    kids.extend([border(0.0, 0.0, 0.0, 20.0, 200), border(0.0, 20.0, 0.0, 20.0, 100)]);
    assert!(crate::table::from_shapes(&kids, None).is_none());
    kids.truncate(3);
    kids.push(border(0.0, 0.0, 0.0, 40.0, 200));
    assert!(crate::table::from_shapes(&kids, None).is_some_and(|t| t.rows[0].cells[0].borders[0].as_ref().is_some_and(|l| l.width == Some(1.0))));
    // A border reaches only the cells it runs along, not a narrow one next to it.
    let t = crate::table::from_shapes(&[at(0.0, 0.0, 20.0, 20.0, "a"), at(20.0, 0.0, 0.5, 20.0, "b"), border(0.0, 0.0, 20.0, 0.0, 200)], None)
        .expect("a table");
    let shows = |c: &craft_pptx::table::Cell| c.borders[2].as_ref().is_some_and(|l| !matches!(l.fill, Some(Fill::None) | None));
    assert!(shows(&t.rows[0].cells[0]) && !shows(&t.rows[0].cells[1]), "{:?}", t.rows[0].cells);
    // Inside the table, a merged cell's side in two colours is its neighbours' two borders.
    let mut kids = cells.to_vec();
    kids.extend([border(40.0, 0.0, 0.0, 20.0, 200), border(40.0, 20.0, 0.0, 20.0, 100)]);
    let t = crate::table::from_shapes(&kids, None).expect("a table");
    let red = |c: &craft_pptx::table::Cell, k: usize| c.borders[k].as_ref().and_then(|l| l.fill.clone());
    assert_eq!(red(&t.rows[0].cells[1], 0), Some(Fill::solid(ColorRef::rgb(Rgba::rgb(200, 0, 0)))));
    assert_eq!(red(&t.rows[1].cells[1], 0), Some(Fill::solid(ColorRef::rgb(Rgba::rgb(100, 0, 0)))));
    // A hidden cell or a turned line can't be kept in a table.
    let mut hidden = cells.to_vec();
    hidden[1].hidden = true;
    assert!(crate::table::from_shapes(&hidden, None).is_none());
    let mut turned = cells.to_vec();
    turned.push(Shape { xfrm: Some(Xfrm { rot: 90.0, ..Xfrm::new(0.0, 0.0, 40.0, 0.0) }), ..border(0.0, 0.0, 40.0, 0.0, 200) });
    assert!(crate::table::from_shapes(&turned, None).is_none());
    // A cell shape's own outline is its borders.
    let mut outlined = cells.to_vec();
    outlined[1].line = Some(Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 200)), 1.0));
    let t = crate::table::from_shapes(&outlined, None).expect("a table");
    assert!((0..4).all(|k| shows_side(&t.rows[0].cells[1], k)), "{:?}", t.rows[0].cells[1].borders);
    assert!(shows_side(&t.rows[0].cells[0], 1) || shows_side(&t.rows[0].cells[1], 0));
    // A border line that isn't drawn leaves the cells' outlines alone, wherever it lies.
    let clear = |s: Shape| Shape { line: Some(Line { fill: Some(Fill::None), ..Default::default() }), ..s };
    let mut kids = outlined.clone();
    kids.extend([clear(border(40.0, 0.0, 40.0, 0.0, 0)), clear(border(3.0, 7.0, 11.0, 0.0, 0))]);
    let t = crate::table::from_shapes(&kids, None).expect("a table");
    assert!((0..4).all(|k| shows_side(&t.rows[0].cells[1], k)), "{:?}", t.rows[0].cells[1].borders);
    // Stored row heights that would drop a cell edge give way to the cells' own rows.
    let rows = [at(0.0, 0.0, 10.0, 1.0, "a"), at(0.0, 1.0, 10.0, 0.75, "b"), at(0.0, 1.75, 10.0, 1.25, "c")];
    assert_eq!(crate::table::from_shapes(&rows, Some(&[1.375, 1.625])).map(|t| t.n_rows()), Some(3));
}

fn shows_side(c: &craft_pptx::table::Cell, k: usize) -> bool {
    c.borders[k].as_ref().is_some_and(|l| !matches!(l.fill, Some(Fill::None) | None))
}

#[test]
fn tables_in_scaled_or_deep_groups_and_split_merged_borders_read_back() {
    let mut t = table();
    // Beside the tall first column, the two right cells' left borders differ.
    t.rows[0].cells[0].row_span = 2;
    t.rows[1].cells[0] = craft_pptx::table::Cell { v_merge: true, ..craft_pptx::table::Cell::new("") };
    let c = |r| Line::solid(ColorRef::rgb(Rgba::rgb(r, 0, 0)), 1.0);
    t.rows[0].cells[1].borders[0] = Some(c(200));
    t.rows[1].cells[1].borders[0] = Some(c(100));
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[1]);
    let mut sh = shape(1030, [100.0, 100.0, 360.0, 150.0]);
    sh.kind = ShapeKind::Table(t.clone());
    s.shapes.push(sh);
    let back = read(&crate::export(&p).unwrap());
    let ShapeKind::Table(got) = &find(&back.slides[1], |sh| matches!(sh.kind, ShapeKind::Table(_))).kind else { panic!("not a table") };
    let left = |r: usize| got.rows[r].cells[1].borders[0].as_ref().and_then(|l| l.fill.clone());
    assert_eq!((left(0), left(1)), (c(200).fill, c(100).fill));
    // A half-point column inside a group drawn at half size is still a column.
    let mut thin = craft_pptx::Table::new(2, 2, 100.5, 75.0);
    thin.style = "none".into();
    thin.cols = vec![0.5, 100.0];
    let mut tsh = shape(1031, [0.0, 0.0, 100.5, 150.0]);
    tsh.kind = ShapeKind::Table(thin);
    let mut group = shape(1032, [100.0, 300.0, 50.25, 150.0]);
    group.kind = ShapeKind::Group { children: vec![tsh], child: Xfrm::new(0.0, 0.0, 100.5, 150.0) };
    let mut p = deck();
    Arc::make_mut(&mut p.slides[1]).shapes.push(group.clone());
    let back = read(&crate::export(&p).unwrap());
    let g = find(&back.slides[1], |sh| sh.name == "Shape 1032");
    let ShapeKind::Group { children, .. } = &g.kind else { panic!("not a group") };
    assert!(matches!(children[0].kind, ShapeKind::Table(_)), "{:?}", children[0].kind);
    // A table 32 groups down is named, as a group there is.
    let mut deep = shape(1033, [0.0, 0.0, 100.0, 100.0]);
    deep.kind = ShapeKind::Table(table());
    for _ in 0..32 {
        let mut g = shape(1034, [0.0, 0.0, 100.0, 100.0]);
        g.kind = ShapeKind::Group { children: vec![deep], child: Xfrm::new(0.0, 0.0, 100.0, 100.0) };
        deep = g;
    }
    let mut p = deck();
    Arc::make_mut(&mut p.slides[1]).shapes.push(deep);
    let (_, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("32 deep")), "{lost:?}");
}

/// A cell's vertical text reads back on the cell, and a thin column in a group drawn at three
/// quarters stays a column once its edges are rounded to master units.
#[test]
fn vertical_cells_and_thin_columns_in_scaled_groups_read_back() {
    let mut t = craft_pptx::Table::new(2, 2, 100.1, 75.0);
    t.style = "none".into();
    t.cols = vec![0.1, 100.0];
    t.rows[0].cells[1].vertical = Some(craft_drawingml::text::TextDir::Vertical);
    let mut tsh = shape(1031, [0.0, 0.0, 100.1, 150.0]);
    tsh.kind = ShapeKind::Table(t);
    let mut group = shape(1032, [100.0, 300.0, 75.075, 112.5]);
    group.kind = ShapeKind::Group { children: vec![tsh], child: Xfrm::new(0.0, 0.0, 100.1, 150.0) };
    let mut p = deck();
    Arc::make_mut(&mut p.slides[1]).shapes.push(group);
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("half a point")), "{lost:?}");
    let back = read(&bytes);
    let g = find(&back.slides[1], |sh| sh.name == "Shape 1032");
    let ShapeKind::Group { children, .. } = &g.kind else { panic!("not a group") };
    let ShapeKind::Table(t) = &children[0].kind else { panic!("{:?}", children[0].kind) };
    assert_eq!(t.n_cols(), 2);
    assert_eq!(t.rows[0].cells[1].vertical, Some(craft_drawingml::text::TextDir::Vertical));
    assert_eq!(t.rows[0].cells[0].vertical, None);
}

#[test]
fn gradients_keep_inner_stops_hard_edges_and_end_opacity() {
    let c = |r, g, b| ColorRef::rgb(Rgba::rgb(r, g, b));
    let stop = |pos: f64, color: ColorRef| craft_pptx::style::GradientStop { pos, color };
    let half = |c: ColorRef| c.with(craft_pptx::ColorTransform::Alpha(50_000));
    let cases = [
        // Two stops inside the shape.
        vec![stop(0.25, c(255, 0, 0)), stop(0.75, c(0, 0, 255))],
        // A hard edge: red up to the middle, blue after it.
        vec![stop(0.0, c(255, 0, 0)), stop(0.5, c(255, 0, 0)), stop(0.5, c(0, 0, 255)), stop(1.0, c(0, 0, 255))],
        // Half transparent all along.
        vec![stop(0.0, half(c(255, 0, 0))), stop(0.4, half(c(0, 255, 0))), stop(1.0, half(c(0, 0, 255)))],
    ];
    for stops in cases {
        let mut p = deck();
        let rect = Arc::make_mut(&mut p.slides[0]).shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
        rect.fill = Some(Fill::Gradient(craft_pptx::style::Gradient {
            stops: stops.clone(),
            shape: Some(craft_pptx::style::GradientShape::Linear { angle: 90.0, scaled: false }),
            flip: None,
            rotate_with_shape: Some(true),
            tile: [0.0; 4],
        }));
        let (bytes, lost) = crate::export_report(&p).unwrap();
        assert!(lost.is_empty(), "{lost:?}");
        let back = read(&bytes);
        let Some(Fill::Gradient(gr)) = &find(&back.slides[0], |sh| sh.name == "Shape 1003").fill else { panic!("no gradient") };
        let scheme = back.masters[0].scheme();
        let got: Vec<(f64, Rgba, f64)> = gr.stops.iter().map(|s| (s.pos, s.color.resolve(&scheme, None), s.color.alpha())).collect();
        let want: Vec<(f64, Rgba, f64)> = stops.iter().map(|s| (s.pos, s.color.resolve(&scheme, None), s.color.alpha())).collect();
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(&want) {
            assert!((g.0 - w.0).abs() < 1e-3 && g.1 == w.1 && (g.2 - w.2).abs() < 0.01, "{got:?} vs {want:?}");
        }
    }
}

#[test]
fn footers_the_document_keeps_off_title_slides_stay_off_them() {
    let mut p = deck();
    let title_layout = p.masters[0].layouts.iter().find(|l| l.kind == craft_pptx::LayoutType::Title).unwrap().id;
    let mut opening = (*p.slides[0]).clone();
    opening.layout = title_layout;
    opening.shapes.retain(|sh| sh.ph.is_some());
    p.slides.insert(0, Arc::new(opening));
    p.header_footer = craft_pptx::HeaderFooter { footer: true, footer_text: "Workshop".into(), hide_on_title: true, ..Default::default() };
    let back = read(&crate::export(&p).unwrap());
    assert!(back.header_footer.hide_on_title);
    let footed = |s: &Slide| s.shapes.iter().any(|sh| sh.ph_type() == Some(PhType::Footer));
    assert_eq!(back.slides.len(), p.slides.len());
    assert!(!footed(&back.slides[0]) && footed(&back.slides[1]));
}

#[test]
fn slide_comments_read_back_and_what_the_file_cannot_hold_is_named() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let comment = |author: &str, text: &str| craft_pptx::Comment {
        author: author.into(),
        initials: author.chars().take(1).collect(),
        text: text.into(),
        date: "2026-03-04T05:06:07.000".into(),
        x: 100.0,
        y: 50.0,
        ..Default::default()
    };
    let mut first = comment("Ann", "Check this\nand that");
    let mut reply = comment("Bob", "Done");
    reply.replies.push(comment("Cy", "Thanks"));
    first.replies.push(reply);
    s.comments = vec![first.clone(), comment("Dee", "Later")];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("replies")), "{lost:?}");
    let back = read(&bytes);
    let got = &back.slides[0].comments;
    // A reply to a reply comes right after the reply it answers.
    let texts: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts[1..], ["Done", "Thanks", "Later"]);
    let (a, b) = (&got[0], &got[1]);
    assert_eq!((a.author.as_str(), a.initials.as_str(), a.text.as_str(), a.date.as_str()), ("Ann", "A", first.text.as_str(), first.date.as_str()));
    assert!((a.x - first.x).abs() < 0.2 && (a.y - first.y).abs() < 0.2);
    assert_eq!((b.author.as_str(), b.text.as_str()), ("Bob", "Done"));
}

#[test]
fn the_presentations_notes_master_reads_back_with_its_places_shapes_and_background() {
    let mut p = deck();
    let mut nm = (*p.masters[0]).clone();
    nm.layouts.clear();
    let mut body = shape(2001, [50.0, 400.0, 400.0, 250.0]);
    body.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    let mut footer = shape(2002, [20.0, 680.0, 200.0, 30.0]);
    footer.ph = Some(Placeholder { kind: PhType::Footer, idx: 2, ..Default::default() });
    footer.text = Some(TextBody::from_text("Internal"));
    let mut logo = shape(2003, [400.0, 20.0, 100.0, 40.0]);
    logo.fill = Some(Fill::solid(ColorRef::rgb(Rgba::rgb(0, 90, 160))));
    nm.shapes = vec![body, footer, logo];
    let tint = Fill::solid(ColorRef::rgb(Rgba::rgb(250, 240, 200)));
    nm.background = Some(craft_pptx::Background::Fill { fill: tint.clone() });
    p.notes_master = Some(Arc::new(nm));
    let back = read(&crate::export(&p).unwrap());
    let nm = back.notes_master.as_deref().expect("a notes master");
    assert_eq!(nm.background, Some(craft_pptx::Background::Fill { fill: tint }));
    let of = |k: PhType| nm.shapes.iter().find(|s| s.ph_type() == Some(k));
    let b = of(PhType::Body).and_then(|s| s.xfrm).unwrap();
    assert!((b.x - 50.0).abs() < 1.0 && (b.y - 400.0).abs() < 1.0, "{b:?}");
    assert_eq!(of(PhType::Footer).and_then(|s| s.text.as_ref()).map(|t| t.text()), Some("Internal".to_string()));
    assert!(nm.shapes.iter().any(|s| s.ph.is_none() && s.fill.is_some()));
}

#[test]
fn a_slide_list_entry_says_whether_the_slide_holds_more_than_its_outline_text() {
    let mut p = deck();
    let mut bare = (*p.slides[0]).clone();
    bare.shapes.retain(|sh| sh.ph_type() == Some(PhType::Title));
    p.slides.push(Arc::new(bare));
    let bytes = crate::export(&p).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    let list = d.document.children_of(rt::SLIDE_LIST_WITH_TEXT).find(|l| l.instance == 0).unwrap();
    let flags: Vec<u32> = list.children().filter(|r| r.kind == rt::SLIDE_PERSIST_ATOM).map(|r| r.u32(4).unwrap() & 0x4).collect();
    assert_eq!(flags.len(), p.slides.len());
    assert!(flags[0] != 0 && *flags.last().unwrap() == 0, "{flags:?}");
}

#[test]
fn slide_show_settings_and_custom_shows_read_back() {
    let mut p = deck();
    let second = p.slides[1].id;
    p.custom_shows = vec![craft_pptx::CustomShow { name: "Short".into(), slides: vec![second] }];
    p.show = craft_pptx::ShowSettings {
        show_type: "kiosk".into(),
        loop_until_esc: true,
        without_narration: true,
        use_timings: false,
        custom_show: Some("Short".into()),
        pen_color: Rgba::rgb(0, 128, 255),
        ..Default::default()
    };
    p.first_slide_number = 5;
    let back = read(&crate::export(&p).unwrap());
    assert_eq!(back.show, p.show);
    assert_eq!(back.first_slide_number, 5);
    assert_eq!(back.custom_shows.len(), 1);
    assert_eq!(back.custom_shows[0].slides, [back.slides[1].id]);
    p.show = craft_pptx::ShowSettings { range: Some((2, 2)), show_type: "browsed".into(), ..Default::default() };
    assert_eq!(read(&crate::export(&p).unwrap()).show, p.show);
    // A chosen custom show wins over a range, and a missing member is named.
    p.show.custom_show = Some("Short".into());
    p.custom_shows[0].slides.push(craft_pptx::SlideId(9999));
    let (bytes, lost) = crate::export_report(&p).unwrap();
    let show = read(&bytes).show;
    assert_eq!((show.custom_show.as_deref(), show.range), (Some("Short"), None));
    assert!(lost.iter().any(|l| l.contains("not in the presentation")), "{lost:?}");
}

#[test]
fn a_shape_turned_just_short_of_45_degrees_keeps_its_width_and_height() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let rect = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
    rect.xfrm.as_mut().unwrap().rot = 45.0 - 1.0 / 200_000.0;
    let want = rect.xfrm.unwrap();
    let back = read(&crate::export(&p).unwrap());
    let got = find(&back.slides[0], |sh| sh.name == "Shape 1003").xfrm.unwrap();
    assert!((got.w - want.w).abs() < 0.5 && (got.h - want.h).abs() < 0.5, "{got:?} {want:?}");
}

#[test]
fn a_font_name_is_cut_between_characters() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let long = format!("{}\u{1D400}", "F".repeat(30));
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    tb.text.as_mut().unwrap().paragraphs[0].runs[0].props.font = Some(long);
    let back = read(&crate::export(&p).unwrap());
    let tb = find(&back.slides[0], |sh| sh.name == "Shape 1002");
    let font = tb.text.as_ref().unwrap().paragraphs[0].runs[0].props.font.clone().unwrap_or_default();
    assert!(!font.contains('\u{FFFD}') && font.starts_with("FFF"), "{font:?}");
}

#[test]
fn a_bullet_following_its_text_colour_drops_the_masters() {
    let mut p = deck();
    let m = Arc::make_mut(&mut p.masters[0]);
    let mut lvl = m.body_style.level(0).cloned().unwrap_or_default();
    lvl.para.bullet = Some(Bullet::Char { char: "•".into() });
    lvl.para.bullet_color = Some(ColorRef::rgb(Rgba::rgb(255, 0, 0)));
    m.body_style.set(0, lvl);
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut body = shape(1030, [40.0, 120.0, 640.0, 300.0]);
    body.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    let props = ParaProps { bullet_color_follow_text: Some(true), ..Default::default() };
    body.text = Some(TextBody { paragraphs: vec![Paragraph { props, runs: vec![Run::new("Point")], ..Default::default() }], ..Default::default() });
    s.shapes.push(body);
    let back = read(&crate::export(&p).unwrap());
    let body = find(&back.slides[0], |sh| sh.ph_type() == Some(PhType::Body));
    let colour = body.text.as_ref().unwrap().paragraphs[0].props.bullet_color.clone();
    assert!(colour.is_none(), "{colour:?}");
}

#[test]
fn a_list_styles_default_level_and_a_paragraphs_run_defaults_size_its_text() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    let t = tb.text.as_mut().unwrap();
    let sized = |pt: f64| RunProps { size: Some(pt), ..Default::default() };
    t.list_style.default_level = Some(Box::new(LevelStyle { run: sized(36.0), ..Default::default() }));
    t.paragraphs = vec![
        Paragraph { runs: vec![Run::new("Default level")], ..Default::default() },
        Paragraph { runs: vec![Run::new("Run defaults")], def_props: sized(30.0), ..Default::default() },
    ];
    let back = read(&crate::export(&p).unwrap());
    let tb = find(&back.slides[0], |sh| sh.name == "Shape 1002");
    let sizes: Vec<Option<f64>> = tb.text.as_ref().unwrap().paragraphs.iter().map(|p| p.runs[0].props.size).collect();
    assert_eq!(sizes, [Some(36.0), Some(30.0)]);
}

#[test]
fn notes_holding_only_a_field_get_a_page_and_a_size_that_is_no_number_is_named() {
    let mut p = deck();
    p.slide_size.width = f64::NAN;
    let s = Arc::make_mut(&mut p.slides[1]);
    let date = Run { text: String::new(), props: Default::default(), kind: craft_pptx::text::RunKind::Field { field: "datetime1".into() } };
    s.notes = TextBody { paragraphs: vec![Paragraph { runs: vec![date], ..Default::default() }], ..Default::default() };
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("aren't numbers")), "{lost:?}");
    let back = read(&bytes);
    assert!(back.slide_size.width > 0.0);
    assert!(back.slides[1].notes.paragraphs.iter().any(|p| p.runs.iter().any(|r| matches!(r.kind, craft_pptx::text::RunKind::Field { .. }))));
}

#[test]
fn a_masters_own_colour_scheme_follows_its_drawing() {
    let bytes = crate::export(&deck()).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    let m = d.masters.iter().find(|m| m.rec.kind == rt::MAIN_MASTER).unwrap();
    let kids: Vec<(u16, u16)> = m.rec.children().map(|r| (r.kind, r.instance)).collect();
    let at = |k: (u16, u16)| kids.iter().position(|x| *x == k);
    let drawing = kids.iter().position(|x| x.0 == rt::DRAWING).unwrap();
    assert!(at((rt::COLOR_SCHEME, 1)).is_some_and(|i| i > drawing), "{kids:x?}");
}

#[test]
fn a_notes_page_too_tall_for_the_file_keeps_its_shapes_on_the_page() {
    let mut p = deck();
    p.notes_size.height = 120.0 * 72.0;
    Arc::make_mut(&mut p.slides[0]).notes = TextBody::from_text("Speaker text");
    let bytes = crate::export(&p).unwrap();
    let file = craft_cfb::CompoundFile::open(&bytes).unwrap();
    let user = file.read_path_capped("Current User", bytes.len() as u64).unwrap();
    let stream = records(&bytes);
    let d = crate::doc::read(&user, &stream).unwrap();
    let atom = d.document_atom().unwrap();
    let (width, height) = (f64::from(atom.notes_w), f64::from(atom.notes_h));
    for page in [&d.notes[0].rec, d.notes_master.as_ref().unwrap()] {
        let page = crate::draw::drawing(page);
        // The slide image and the notes body, each placed and on the page.
        let placed: Vec<_> = page.shapes.iter().filter(|s| s.placeholder.is_some()).map(|s| s.anchor.expect("an anchor")).collect();
        assert_eq!(placed.len(), 2);
        assert!(placed.iter().all(|a| a.bottom <= height && a.right <= width), "{placed:?} {width} {height}");
    }
}

#[test]
fn notes_take_their_places_and_style_from_the_notes_master_only() {
    let mut p = deck();
    // The slide master's body is wider than a notes page.
    Arc::make_mut(&mut p.slides[0]).notes = TextBody::from_text("Speaker text");
    let back = read(&crate::export(&p).unwrap());
    let body = |m: &craft_pptx::Master| m.shapes.iter().find(|s| s.ph_type() == Some(PhType::Body)).and_then(|s| s.xfrm).unwrap();
    let b = body(back.notes_master.as_deref().unwrap());
    assert!(b.x + b.w <= back.notes_size.width + 0.5, "{b:?}");
    // A notes master with a 24-point notes style and a tall page written shorter.
    let mut nm = (*p.masters[0]).clone();
    nm.layouts.clear();
    let mut body_ph = shape(2001, [50.0, 5000.0, 400.0, 1000.0]);
    body_ph.ph = Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() });
    nm.shapes = vec![body_ph];
    nm.body_style.levels =
        vec![Some(LevelStyle { run: craft_pptx::text::RunProps { size: Some(24.0), ..Default::default() }, ..Default::default() })];
    p.notes_master = Some(Arc::new(nm));
    p.notes_size.height = 120.0 * 72.0;
    let back = read(&crate::export(&p).unwrap());
    let b = body(back.notes_master.as_deref().unwrap());
    assert!(b.y + b.h <= back.notes_size.height + 0.5, "{b:?} {:?}", back.notes_size);
    let size = back.slides[0].notes.paragraphs[0].runs[0].props.size;
    assert_eq!(size, Some(24.0));
}

#[test]
fn presentation_settings_the_file_does_not_take_are_named() {
    let mut p = deck();
    let (_, lost) = crate::export_report(&p).unwrap();
    assert!(!lost.iter().any(|l| l.contains("sections")), "{lost:?}");
    p.sections = vec![craft_pptx::Section { name: "Intro".into(), ..Default::default() }];
    let (_, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("sections")), "{lost:?}");
}

#[test]
fn a_bitmap_with_a_gap_before_its_pixels_reads_back_tightly_packed() {
    // A 1x1 24-bit BMP whose pixels start 4 bytes after its 40-byte header.
    let bmp = |gap: usize| {
        let mut b = b"BM".to_vec();
        b.extend_from_slice(&((54 + gap + 4) as u32).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&((54 + gap) as u32).to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&[0; 24]);
        b.extend(std::iter::repeat_n(0xAA, gap));
        b.extend_from_slice(&[1, 2, 3, 0]);
        b
    };
    let mut p = deck();
    let media = p.add_media("image2.bmp", "image/bmp", bmp(4)).unwrap();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut pic = shape(1040, [60.0, 300.0, 50.0, 50.0]);
    pic.kind = ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, ..Default::default() } };
    s.shapes.push(pic);
    let back = read(&crate::export(&p).unwrap());
    let pic = find(&back.slides[0], |sh| sh.name == "Shape 1040");
    let ShapeKind::Picture { fill } = &pic.kind else { panic!("not a picture") };
    assert_eq!(back.media(fill.media).unwrap().data.as_slice(), bmp(0).as_slice());
}

/// A BI_ALPHABITFIELDS bitmap with the 40-byte header is reported, not written with its colour
/// masks taken for a gap and dropped.
#[test]
fn an_alpha_bitfields_bitmap_is_reported_not_stripped() {
    let mut b = b"BM".to_vec();
    b.extend_from_slice(&(54u32 + 16 + 4).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&(54u32 + 16).to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&6u32.to_le_bytes());
    b.extend_from_slice(&[0; 20]);
    for mask in [0x00FF_0000u32, 0xFF00, 0xFF, 0xFF00_0000] {
        b.extend_from_slice(&mask.to_le_bytes());
    }
    b.extend_from_slice(&[1, 2, 3, 4]);
    let mut p = deck();
    let media = p.add_media("image3.bmp", "image/bmp", b).unwrap();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut pic = shape(1041, [60.0, 300.0, 50.0, 50.0]);
    pic.kind = ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, ..Default::default() } };
    s.shapes.push(pic);
    let (_, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.starts_with("pictures in a format")), "{lost:?}");
}

#[test]
fn theme_background_styles_and_group_fills_are_written_as_their_fills() {
    let mut p = deck();
    let c = |r, g, b| ColorRef::rgb(Rgba::rgb(r, g, b));
    let stop = |pos: f64, color: ColorRef| craft_pptx::style::GradientStop { pos, color };
    let m = Arc::make_mut(&mut p.masters[0]);
    m.theme.format.bg_fills[2] = Fill::Gradient(craft_pptx::style::Gradient {
        stops: vec![stop(0.0, c(255, 0, 0)), stop(1.0, c(0, 0, 255))],
        shape: Some(craft_pptx::style::GradientShape::Linear { angle: 90.0, scaled: false }),
        flip: None,
        rotate_with_shape: Some(true),
        tile: [0.0; 4],
    });
    let s = Arc::make_mut(&mut p.slides[0]);
    s.background = Some(craft_pptx::Background::Ref { idx: 1003, color: c(0, 0, 0) });
    let group = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1005)).unwrap();
    group.fill = Some(Fill::solid(c(0, 160, 80)));
    let ShapeKind::Group { children, .. } = &mut group.kind else { panic!("not a group") };
    children[0].fill = Some(Fill::Group);
    let back = read(&crate::export(&p).unwrap());
    let s = &back.slides[0];
    assert!(matches!(&s.background, Some(craft_pptx::Background::Fill { fill: Fill::Gradient(_) })), "{:?}", s.background);
    let ShapeKind::Group { children, .. } = &find(s, |sh| sh.name == "Shape 1005").kind else { panic!("not a group") };
    assert_eq!(children[0].fill, Some(Fill::solid(c(0, 160, 80))));
}

#[test]
fn text_direction_and_paragraph_direction_read_back() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    let t = tb.text.as_mut().unwrap();
    t.body.vert = Some(craft_pptx::text::TextDir::Vertical270);
    t.paragraphs[0].props.rtl = Some(true);
    let back = read(&crate::export(&p).unwrap());
    let t = find(&back.slides[0], |sh| sh.name == "Shape 1002").text.as_ref().unwrap();
    assert_eq!(t.body.vert, Some(craft_pptx::text::TextDir::Vertical270));
    assert_eq!(t.paragraphs[0].props.rtl, Some(true));
}

#[test]
fn text_formatting_the_file_cannot_hold_is_named() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    let run = &mut tb.text.as_mut().unwrap().paragraphs[0].runs[0].props;
    run.strike = Some(craft_pptx::text::Strike::Single);
    run.font = Some("A font name that runs well past thirty-one characters".into());
    let (_, lost) = crate::export_report(&p).unwrap();
    for want in ["strikethrough", "font names past 31"] {
        assert!(lost.iter().any(|l| l.contains(want)), "{want}: {lost:?}");
    }
}

#[test]
fn tab_stops_past_the_sixty_fourth_are_named() {
    let lost = |n: usize| {
        let mut p = deck();
        let s = Arc::make_mut(&mut p.slides[0]);
        let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
        let stop = |i: usize| craft_pptx::text::TabStop { pos: 5.0 * i as f64, align: "l".into() };
        tb.text.as_mut().unwrap().paragraphs[0].props.tabs = Some((1..=n).map(stop).collect());
        crate::export_report(&p).unwrap().1.iter().any(|l| l.contains("tab stops"))
    };
    assert!(!lost(64) && lost(65));
}

#[test]
fn placeholders_listed_out_of_order_keep_their_layout_places() {
    let mut p = deck();
    let two = Arc::make_mut(&mut p.masters[0]).layouts.iter_mut().find(|l| l.kind == craft_pptx::LayoutType::TwoContent).unwrap();
    for (idx, x) in [(1, 40.0), (2, 380.0)] {
        let mut place = shape(1060 + idx, [x, 130.0, 300.0, 300.0]);
        place.ph = Some(Placeholder { kind: PhType::Obj, idx, ..Default::default() });
        two.shapes.push(place);
    }
    let two = &*two;
    let (layout, places): (_, Vec<Placeholder>) =
        (two.id, two.shapes.iter().filter_map(|s| s.ph.clone()).filter(|ph| matches!(ph.kind, PhType::Body | PhType::Obj)).collect());
    assert_eq!(places.len(), 2);
    let mut slide = (*p.slides[0]).clone();
    slide.layout = layout;
    slide.shapes.retain(|sh| sh.ph_type() == Some(PhType::Title));
    // The right-hand placeholder first.
    for (i, ph) in places.iter().enumerate().rev() {
        let mut sh = shape(1050 + i as u32, [0.0, 0.0, 0.0, 0.0]);
        sh.xfrm = None;
        sh.ph = Some(ph.clone());
        sh.text = Some(TextBody::from_text(&format!("place {i}")));
        slide.shapes.push(sh);
    }
    p.slides = vec![Arc::new(slide)];
    let back = read(&crate::export(&p).unwrap());
    let s = &back.slides[0];
    for (i, place) in places.iter().enumerate() {
        let sh = s.shapes.iter().find(|sh| sh.text.as_ref().is_some_and(|t| t.text() == format!("place {i}"))).unwrap();
        // Its index is its layout place's, and it sits there.
        assert_eq!(sh.ph.as_ref().unwrap().idx, place.idx);
        assert!((sh.xfrm.unwrap().x - [40.0, 380.0][i]).abs() < 1.0, "place {i}: {:?}", sh.xfrm);
    }
}

#[test]
fn presets_with_two_shape_types_are_written_as_the_one_they_name() {
    use super::draw::preset_type;
    assert_eq!(preset_type("star16"), Some(59));
    assert_eq!(preset_type("wedgeRoundRectCallout"), Some(62));
    // Every name written reads back as itself.
    for t in 0..=202u16 {
        if let Some(name) = crate::geom::preset_name(t) {
            let back = preset_type(name).and_then(crate::geom::preset_name);
            assert_eq!(back, Some(name), "{t}");
        }
    }
}

#[test]
fn transitions_with_a_powerpoint_97_effect_read_back_and_others_are_named() {
    let kinds = [
        ("fade", "smoothly"),
        ("fade", "throughBlack"),
        ("push", "u"),
        ("cover", "rd"),
        ("wipe", "ld"),
        ("split", "vertIn"),
        ("shape", "plus"),
        ("clock", "wedge"),
    ];
    let mut p = deck();
    let template = (*p.slides[1]).clone();
    p.slides.truncate(1);
    for (i, (kind, option)) in kinds.iter().enumerate() {
        let mut s = template.clone();
        s.id = SlideId(300 + i as u32);
        s.hidden = i == 0;
        s.transition = Some(craft_pptx::Transition {
            kind: (*kind).into(),
            option: (*option).into(),
            duration_ms: 750,
            advance_on_click: i % 2 == 0,
            advance_after_ms: (i % 2 == 1).then_some(3000 + i as u32),
            ..Default::default()
        });
        p.slides.push(Arc::new(s));
    }
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    assert_eq!(back.slides.len(), p.slides.len());
    assert!(back.slides[0].transition.is_none());
    for (s, b) in p.slides.iter().zip(&back.slides).skip(1) {
        let (t, r) = (s.transition.as_ref().unwrap(), b.transition.as_ref().unwrap());
        assert_eq!((&r.kind, &r.option), (&t.kind, &t.option));
        assert_eq!((r.advance_on_click, r.advance_after_ms, r.duration_ms), (t.advance_on_click, t.advance_after_ms, t.duration_ms));
        assert_eq!(b.hidden, s.hidden);
    }

    let s = Arc::make_mut(&mut p.slides[1]);
    s.transition.as_mut().unwrap().kind = "vortex".into();
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("transitions")), "{lost:?}");
    assert!(read(&bytes).slides[1].transition.is_none(), "an effect it couldn't write is no transition");
}

#[test]
fn directional_transitions_with_no_option_keep_their_effect() {
    let mut p = deck();
    let kinds = ["push", "wipe", "split", "cover", "uncover", "blinds", "randomBar"];
    let template = (*p.slides[1]).clone();
    p.slides.truncate(1);
    for (i, kind) in kinds.iter().enumerate() {
        let mut s = template.clone();
        s.id = SlideId(300 + i as u32);
        s.transition = Some(craft_pptx::Transition { kind: (*kind).into(), duration_ms: 500, advance_on_click: true, ..Default::default() });
        p.slides.push(Arc::new(s));
    }
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    assert_eq!(back.slides.len(), p.slides.len());
    for (kind, b) in kinds.iter().zip(&back.slides[1..]) {
        let t = b.transition.as_ref().unwrap();
        assert_eq!(&t.kind, kind);
        assert!(!t.option.is_empty());
    }
    let blinds = back.slides[kinds.iter().position(|k| *k == "blinds").unwrap() + 1].transition.as_ref().unwrap();
    assert_eq!(blinds.option, "horz");
}

#[test]
fn a_transition_option_or_length_the_file_cannot_hold_is_named() {
    assert!(crate::writable_transition("blinds", "vert") && !crate::writable_transition("blinds", "diagonal"));
    // No option: the shape and wheel the .pptx writer gives them.
    assert!(crate::writable_transition("shape", "") && crate::writable_transition("clock", ""));
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.transition = Some(craft_pptx::Transition { kind: "fade".into(), duration_ms: 1000, advance_on_click: true, ..Default::default() });
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("transition lengths")), "{lost:?}");
    assert!(read(&bytes).slides[0].transition.as_ref().is_some_and(|t| t.kind == "fade"));
    Arc::make_mut(&mut p.slides[0]).transition.as_mut().unwrap().advance_after_ms = Some(90_000_000);
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("advancing")), "{lost:?}");
    assert!(read(&bytes).slides[0].transition.as_ref().and_then(|t| t.advance_after_ms).is_some_and(|ms| ms < 90_000_000));
}

/// A minimal WAV file: a RIFF header, a format chunk and `n` samples.
fn wav(n: u8) -> Vec<u8> {
    let data: Vec<u8> = (0..n).collect();
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&(36 + u32::from(n)).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&[1, 0, 1, 0, 0x40, 0x1F, 0, 0, 0x40, 0x1F, 0, 0, 1, 0, 8, 0]);
    b.extend_from_slice(b"data");
    b.extend_from_slice(&u32::from(n).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

#[test]
fn transition_sounds_are_written_once_and_read_back_with_their_loop() {
    let mut p = deck();
    let chime = p.add_media("chime.wav", "audio/wav", wav(40)).unwrap();
    let mp3 = p.add_media("song.mp3", "audio/mpeg", b"ID3\x04\0\0\0\0\0\0rest".to_vec()).unwrap();
    let template = (*p.slides[1]).clone();
    p.slides.truncate(1);
    for (i, (sound, sound_loop)) in [(chime, true), (chime, false), (mp3, false)].into_iter().enumerate() {
        let mut s = template.clone();
        s.id = SlideId(300 + i as u32);
        s.hidden = false;
        s.transition = Some(craft_pptx::Transition { kind: "fade".into(), duration_ms: 750, sound: Some(sound), sound_loop, ..Default::default() });
        p.slides.push(Arc::new(s));
    }
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("transition sounds")), "{lost:?}");
    // One sound in the collection for the two slides that share it.
    let mut sounds = 0;
    each_record(&records(&bytes), &mut |r| sounds += usize::from(r.kind == 0x07E6));
    assert_eq!(sounds, 1);
    let back = read(&bytes);
    let t: Vec<_> = back.slides[1..].iter().map(|s| s.transition.as_ref().unwrap()).collect();
    assert_eq!(t[0].sound, t[1].sound);
    let media = back.media(t[0].sound.unwrap()).unwrap();
    assert_eq!(media.data.as_slice(), p.media(chime).unwrap().data.as_slice());
    assert!(media.name.starts_with("chime"));
    assert_eq!((t[0].sound_loop, t[1].sound_loop), (true, false));
    assert!(t[2].sound.is_none() && t[2].kind == "fade", "the effect stays when the sound can't");
}

fn table() -> craft_pptx::Table {
    let mut t = craft_pptx::Table::new(3, 3, 360.0, 40.0);
    t.style = "none".into();
    let blue = Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 200)), 2.0);
    for (r, row) in t.rows.iter_mut().enumerate() {
        for (c, cell) in row.cells.iter_mut().enumerate() {
            cell.text = TextBody::from_text(&format!("r{r}c{c}"));
            cell.borders = [Some(blue.clone()), Some(blue.clone()), Some(blue.clone()), Some(blue.clone())];
        }
    }
    t.rows[0].cells[0].fill = Some(Fill::solid(ColorRef::rgb(Rgba::rgb(250, 200, 0))));
    // The top row's last two cells merge, and the middle column's last two rows.
    assert!(t.merge(0, 1, 0, 2));
    assert!(t.merge(1, 1, 2, 1));
    t.rows[2].height = 70.0;
    t
}

#[test]
fn a_table_reads_back_as_a_table_with_its_cells_merges_and_borders() {
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[1]);
    let mut sh = shape(1030, [100.0, 100.0, 360.0, 150.0]);
    sh.kind = ShapeKind::Table(table());
    s.shapes.push(sh);
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    let sh = find(&back.slides[1], |sh| matches!(sh.kind, ShapeKind::Table(_)));
    let ShapeKind::Table(t) = &sh.kind else { panic!("not a table") };
    let want = table();
    assert_eq!((t.n_rows(), t.n_cols()), (want.n_rows(), want.n_cols()));
    for (r, (row, wrow)) in t.rows.iter().zip(&want.rows).enumerate() {
        assert!((row.height - wrow.height).abs() < 0.5, "row {r}: {} for {}", row.height, wrow.height);
        for (c, (cell, wcell)) in row.cells.iter().zip(&wrow.cells).enumerate() {
            assert_eq!(
                (cell.grid_span, cell.row_span, cell.h_merge, cell.v_merge),
                (wcell.grid_span, wcell.row_span, wcell.h_merge, wcell.v_merge),
                "({r},{c})"
            );
            if !cell.is_covered() {
                assert_eq!(cell.text.text(), wcell.text.text());
                assert!(
                    cell.borders.iter().all(|b| b.as_ref().and_then(|l| l.width).is_some_and(|w| (w - 2.0).abs() < 0.01)),
                    "({r},{c}) {:?}",
                    cell.borders
                );
            }
        }
    }
    assert_eq!(t.rows[0].cells[0].fill, Some(Fill::solid(ColorRef::rgb(Rgba::rgb(250, 200, 0)))));
    assert!(t.rows[1].cells[0].fill.is_none());
    let x = sh.xfrm.unwrap();
    assert!((x.x - 100.0).abs() < 0.2 && (x.w - 360.0).abs() < 0.5, "{x:?}");
}

#[test]
fn a_table_keeps_rows_a_merge_hides_and_names_columns_it_cannot() {
    let mut t = craft_pptx::Table::new(2, 2, 200.0, 40.0);
    t.style = "none".into();
    assert!(t.merge(0, 0, 1, 1), "the whole table merges");
    // A short hand-built row must not stop the export.
    let mut short = craft_pptx::Table::new(2, 2, 200.0, 40.0);
    short.style = "none".into();
    short.rows[1].cells.truncate(1);
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[1]);
    for (i, t) in [t, short].into_iter().enumerate() {
        let mut sh = shape(1040 + i as u32, [100.0, 100.0 + 150.0 * i as f64, 200.0, 80.0]);
        sh.kind = ShapeKind::Table(t);
        s.shapes.push(sh);
    }
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("table columns")), "{lost:?}");
    let back = read(&bytes);
    let tables: Vec<_> = back.slides[1].shapes.iter().filter_map(|sh| if let ShapeKind::Table(t) = &sh.kind { Some(t) } else { None }).collect();
    assert_eq!(tables.len(), 2);
    assert!(tables[0].n_rows() == 2 && tables[0].rows[1].cells[0].v_merge, "{:?}", tables[0].rows);
    assert_eq!(tables[1].n_rows(), 2);
}

#[test]
fn cell_rectangles_on_top_of_each_other_stay_a_group() {
    let cell = |name: &str| Shape {
        name: name.into(),
        xfrm: Some(Xfrm::new(0.0, 0.0, 50.0, 20.0)),
        text: Some(TextBody::from_text(name)),
        ..Default::default()
    };
    assert!(crate::table::from_shapes(&[cell("a"), cell("b")], None).is_none());
    let mut side = cell("b");
    side.xfrm = Some(Xfrm::new(50.0, 0.0, 50.0, 20.0));
    assert!(crate::table::from_shapes(&[cell("a"), side], None).is_some_and(|t| t.n_cols() == 2));
    // A merge with the empty cells it covers still kept under it, as PowerPoint saves them.
    let mut tall = cell("tall");
    tall.xfrm = Some(Xfrm::new(0.0, 0.0, 50.0, 40.0));
    let mut under = cell("");
    under.xfrm = Some(Xfrm::new(0.0, 20.0, 50.0, 20.0));
    under.text = None;
    let mut right = [cell("b"), cell("c")];
    right[0].xfrm = Some(Xfrm::new(50.0, 0.0, 50.0, 20.0));
    right[1].xfrm = Some(Xfrm::new(50.0, 20.0, 50.0, 20.0));
    let t = crate::table::from_shapes(&[under, right[0].clone(), tall, right[1].clone()], None).expect("a table");
    assert!(t.n_rows() == 2 && t.rows[1].cells[0].v_merge, "{:?}", t.rows);
}

/// An animation of `shape` from the model's preset list.
fn anim(shape: u32, class: craft_pptx::AnimClass, effect: &str, option: &str, start: craft_pptx::AnimStart) -> craft_pptx::Animation {
    let info = craft_pptx::anim::animation_info(effect, class).unwrap();
    craft_pptx::Animation {
        shape: ShapeId(shape),
        class,
        effect: effect.into(),
        option: option.into(),
        start,
        duration_ms: info.4,
        preset_id: Some(info.3),
        ..Default::default()
    }
}

/// A slide's animations as (shape name, class, effect, option, start, delay, duration, trigger
/// name, paragraph, text build, colour), for comparing across files whose shape ids differ.
fn anim_summary(s: &Slide, scheme: &craft_pptx::ColorScheme) -> Vec<String> {
    let name = |id: ShapeId| craft_pptx::find_shape(&s.shapes, id).map(|sh| sh.name.clone()).unwrap_or_default();
    s.animations
        .iter()
        .map(|a| {
            format!(
                "{} {:?} {} {} {:?} {} {} {:?} {:?} {:?} {:?}",
                name(a.shape),
                a.class,
                a.effect,
                a.option,
                a.start,
                a.delay_ms,
                a.duration_ms,
                a.trigger.map(name),
                a.paragraph,
                a.text_build,
                a.color.as_ref().map(|c| c.resolve(scheme, None))
            )
        })
        .collect()
}

#[test]
fn animations_are_written_as_a_timeline_that_reads_back() {
    use craft_pptx::anim::TextBuild;
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut wipe = anim(1002, C::Entrance, "wipe", "l", St::AfterPrevious);
    (wipe.delay_ms, wipe.text_build) = (250, TextBuild::ByParagraph);
    let mut colour = anim(1003, C::Emphasis, "fontColor", "", St::OnClick);
    colour.color = Some(ColorRef::rgb(Rgba::rgb(200, 20, 20)));
    let mut triggered = anim(1003, C::Entrance, "fade", "", St::OnClick);
    triggered.trigger = Some(ShapeId(1004));
    s.animations = vec![
        anim(1001, C::Entrance, "fly", "l", St::OnClick),
        wipe,
        anim(1003, C::Emphasis, "spin", "clockwise", St::WithPrevious),
        colour,
        anim(1004, C::Exit, "fade", "", St::OnClick),
        anim(1006, C::Path, "lines", "down", St::OnClick),
        triggered,
    ];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let back = read(&bytes);
    // What a .pptx round trip keeps, the .ppt one keeps too.
    let via_pptx = craft_pptx::import(&craft_pptx::export(&p, &AppDefaults).unwrap(), &AppDefaults).unwrap();
    let scheme = p.masters[0].scheme();
    let summary = anim_summary(&back.slides[0], &scheme);
    assert_eq!(summary, anim_summary(&via_pptx.slides[0], &scheme));
    // The colour change keeps its colour, not only the same one both ways.
    let red = back.slides[0].animations.iter().find(|a| a.effect == "fontColor").and_then(|a| a.color.as_ref()).map(|c| c.resolve(&scheme, None));
    assert_eq!(red.map(|c| (c.r, c.g, c.b)), Some((200, 20, 20)));
}

/// The PowerPoint 97 builds written beside the timeline: each shape's first entrance, in order,
/// reads back as the same effect, start and text build.
#[test]
fn first_entrances_are_also_written_as_powerpoint_97_builds() {
    use craft_pptx::anim::TextBuild;
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut wipe = anim(2, C::Entrance, "wipe", "t", St::AfterPrevious);
    (wipe.delay_ms, wipe.text_build) = (750, TextBuild::ByParagraph);
    let mut dissolve = anim(4, C::Entrance, "dissolve", "", St::OnClick);
    dissolve.after = Some("hide".into());
    let anims = [
        anim(1, C::Entrance, "fly", "rb", St::OnClick),
        wipe,
        anim(1, C::Entrance, "fade", "", St::OnClick),
        anim(3, C::Emphasis, "spin", "clockwise", St::OnClick),
        anim(3, C::Entrance, "fade", "", St::OnClick),
        dissolve,
    ];
    let atoms = crate::anim97::atoms(&anims);
    let scheme = [Rgba::rgb(0, 0, 0); 8];
    let back: Vec<(i16, craft_pptx::Animation)> =
        atoms.iter().map(|(id, b)| crate::anim97::read(b, *id, &scheme, None).map(|(o, a, _)| (o, a)).expect("a build")).collect();
    // Shape 1's second entrance and shape 3, which first moves, have no build of their own.
    let firsts = [&anims[0], &anims[1], &anims[5]];
    assert_eq!(back.len(), firsts.len());
    assert!(back.windows(2).all(|w| w[0].0 < w[1].0), "builds keep their order");
    for ((_, b), a) in back.iter().zip(firsts) {
        assert_eq!(
            (b.shape, &b.effect, &b.option, b.start, b.delay_ms, b.text_build, &b.after),
            (a.shape, &a.effect, &a.option, a.start, a.delay_ms, a.text_build, &a.after)
        );
    }
}

/// The slide's hash of its PowerPoint 97 builds, which tells a reader the timeline still
/// matches them, is the hash of the builds the file holds.
#[test]
fn the_timeline_hash_matches_the_builds_written() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    Arc::make_mut(&mut p.slides[0]).animations = vec![
        anim(1003, C::Entrance, "fly", "l", St::OnClick),
        anim(1002, C::Entrance, "wipe", "l", St::AfterPrevious),
        anim(1004, C::Exit, "fade", "", St::OnClick),
    ];
    let stream = records(&crate::export(&p).unwrap());
    let (mut spid, mut builds, mut hashes) = (0, vec![], vec![]);
    each_record(&stream, &mut |r| match r.kind {
        0xF00A => spid = r.u32(0).unwrap_or(0),
        0x0FF1 => builds.push((spid, <[u8; crate::anim97::ATOM_LEN]>::try_from(r.data).unwrap())),
        // The PowerPoint 2002 tag's data blob holds records of its own.
        0x138B => each_record(r.data, &mut |t| hashes.extend((t.kind == 0x2B00).then(|| t.u32(0).unwrap()))),
        _ => {}
    });
    assert_eq!(builds.len(), 2, "the two entrances have builds");
    assert_eq!(hashes, [crate::anim97::hash(&builds)]);
}

/// Effect sounds go in the document's sound collection, shared with a transition playing the
/// same one, and read back as that media; a sound the file can't embed is named.
#[test]
fn effect_sounds_are_written_to_the_sound_collection_and_read_back() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let chime = p.add_media("chime.wav", "audio/wav", wav(30)).unwrap();
    let mp3 = p.add_media("song.mp3", "audio/mpeg", b"ID3\x04\0\0\0\0\0\0rest".to_vec()).unwrap();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.transition = Some(craft_pptx::Transition { kind: "fade".into(), duration_ms: 750, sound: Some(chime), ..Default::default() });
    let with = |a: craft_pptx::Animation, m| craft_pptx::Animation { sound: Some(m), ..a };
    s.animations = vec![
        with(anim(1001, C::Entrance, "fly", "l", St::OnClick), chime),
        anim(1003, C::Emphasis, "spin", "clockwise", St::OnClick),
        with(anim(1004, C::Exit, "fade", "", St::OnClick), mp3),
    ];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert_eq!(lost.iter().filter(|l| l.contains("sound")).collect::<Vec<_>>(), ["animation sounds that aren't embedded WAV or AIFF"]);
    let mut sounds = 0;
    each_record(&records(&bytes), &mut |r| sounds += usize::from(r.kind == 0x07E6));
    assert_eq!(sounds, 1, "the transition and the effect share one sound");
    let back = read(&bytes);
    let a = &back.slides[0].animations;
    assert_eq!(a.iter().map(|a| a.sound.is_some()).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(a[0].sound, back.slides[0].transition.as_ref().unwrap().sound);
    assert_eq!(back.media(a[0].sound.unwrap()).unwrap().data, p.media(chime).unwrap().data);
}

/// An animation of a paragraph the text no longer has is named for what it is, not as a target
/// the file can't hold.
#[test]
fn animations_of_paragraphs_edited_away_are_named() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let paragraphs = find(s, |sh| sh.id == ShapeId(1002)).text.as_ref().unwrap().paragraphs.len() as u32;
    let gone = craft_pptx::Animation { paragraph: Some(paragraphs + 3), ..anim(1002, C::Entrance, "fade", "", St::OnClick) };
    s.animations = vec![anim(1001, C::Entrance, "fly", "l", St::OnClick), gone];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("paragraphs the text no longer has")), "{lost:?}");
    assert!(!lost.iter().any(|l| l.contains("parts of a shape")), "{lost:?}");
    assert!(read(&bytes).slides[0].animations.iter().any(|a| a.effect == "fly"), "the rest is kept");
}

/// A group's and a table's first entrance get their PowerPoint 97 builds too, counted in the hash.
#[test]
fn groups_and_tables_get_their_powerpoint_97_builds() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let mut t = shape(1050, [100.0, 400.0, 200.0, 60.0]);
    t.kind = ShapeKind::Table(table());
    s.shapes.push(t);
    s.animations = vec![anim(1005, C::Entrance, "fade", "", St::OnClick), anim(1050, C::Entrance, "fade", "", St::OnClick)];
    let stream = records(&crate::export(&p).unwrap());
    let (mut spid, mut builds, mut hashes) = (0, vec![], vec![]);
    each_record(&stream, &mut |r| match r.kind {
        0xF00A => spid = r.u32(0).unwrap_or(0),
        0x0FF1 => builds.push((spid, <[u8; crate::anim97::ATOM_LEN]>::try_from(r.data).unwrap())),
        0x138B => each_record(r.data, &mut |t| hashes.extend((t.kind == 0x2B00).then(|| t.u32(0).unwrap()))),
        _ => {}
    });
    assert_eq!(builds.len(), 2, "the group and the table have builds");
    assert_eq!(hashes, [crate::anim97::hash(&builds)]);
}

/// An effect on a paragraph after a slide number field, whose shown text is longer than the one
/// character the file holds, reads back on that paragraph.
#[test]
fn paragraph_ranges_count_a_field_as_one_character() {
    use craft_pptx::text::RunKind;
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let tb = s.shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
    let number = Run { kind: RunKind::Field { field: "slidenum".into() }, ..Run::new("123456") };
    tb.text.as_mut().unwrap().paragraphs = vec![
        Paragraph { runs: vec![number], ..Default::default() },
        Paragraph::new("A"),
        Paragraph::new("B"),
        Paragraph::new("C"),
        Paragraph::new("D"),
    ];
    s.animations = vec![craft_pptx::Animation { paragraph: Some(1), ..anim(1002, C::Entrance, "fade", "", St::OnClick) }];
    let back = read(&crate::export(&p).unwrap());
    assert_eq!(back.slides[0].animations.iter().map(|a| a.paragraph).collect::<Vec<_>>(), [Some(1)]);
}

/// The only effect aiming at a paragraph edited away gets no PowerPoint 97 build either, which
/// would otherwise animate the text that is left once the timeline is found empty.
#[test]
fn an_effect_on_a_paragraph_edited_away_gets_no_build() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let paragraphs = find(s, |sh| sh.id == ShapeId(1002)).text.as_ref().unwrap().paragraphs.len() as u32;
    s.animations = vec![craft_pptx::Animation { paragraph: Some(paragraphs + 3), ..anim(1002, C::Entrance, "fade", "", St::OnClick) }];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("paragraphs the text no longer has")), "{lost:?}");
    assert_eq!(read(&bytes).slides[0].animations, []);
}

/// An effect triggered by a shape the file leaves out is left out and named, not played on a click.
#[test]
fn effects_triggered_by_shapes_left_out_are_named() {
    use craft_pptx::{AnimClass as C, AnimStart as St};
    let mut p = deck();
    let s = Arc::make_mut(&mut p.slides[0]);
    let triggered = craft_pptx::Animation { trigger: Some(ShapeId(9999)), ..anim(1003, C::Entrance, "fade", "", St::OnClick) };
    s.animations = vec![anim(1001, C::Entrance, "fly", "l", St::OnClick), triggered];
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("triggered by shapes the file leaves out")), "{lost:?}");
    let back = read(&bytes);
    assert_eq!(back.slides[0].animations.iter().map(|a| a.effect.as_str()).collect::<Vec<_>>(), ["fly"]);
}

/// A fill colour change to a tinted scheme colour is written as the colour it shows.
#[test]
fn effect_colours_are_written_with_their_transforms() {
    use craft_drawingml::color::ColorTransform;
    use craft_pptx::{AnimClass as C, AnimStart as St, SchemeSlot};
    let mut p = deck();
    let scheme = p.masters[0].scheme();
    let tinted = ColorRef::scheme(SchemeSlot::Dk1).with(ColorTransform::LumMod(50_000)).with(ColorTransform::LumOff(50_000));
    let want = tinted.resolve(&scheme, None);
    let s = Arc::make_mut(&mut p.slides[0]);
    s.animations = vec![craft_pptx::Animation { color: Some(tinted), ..anim(1003, C::Emphasis, "fillColor", "", St::OnClick) }];
    let back = read(&crate::export(&p).unwrap());
    let got = back.slides[0].animations[0].color.as_ref().expect("a colour").resolve(&scheme, None);
    assert_eq!((got.r, got.g, got.b), (want.r, want.g, want.b));
    assert_ne!((want.r, want.g, want.b), {
        let d = scheme.get(SchemeSlot::Dk1);
        (d.r, d.g, d.b)
    });
}

/// `p:timing` markup holding one click whose effects each fade in shape 2, `n` times, the last
/// on paragraph `last_paragraph` when given.
fn fades(n: usize, last_paragraph: Option<u32>) -> String {
    let effect = |i: usize| {
        let range = last_paragraph.filter(|_| i + 1 == n).map(|p| format!(r#"<p:txEl><p:pRg st="{p}" end="{p}"/></p:txEl>"#)).unwrap_or_default();
        format!(
            r#"<p:par><p:cTn id="{}" presetID="10" presetClass="entr" nodeType="clickEffect"><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="{}" dur="500"/><p:tgtEl><p:spTgt spid="2">{range}</p:spTgt></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par>"#,
            2 * i + 10,
            2 * i + 11
        )
    };
    let effects: String = (0..n).map(effect).collect();
    format!(
        r#"<p:timing xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:par><p:cTn id="2"><p:childTnLst>{effects}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
    )
}

/// A timeline past the node limit says so; one within it doesn't.
#[test]
fn a_timeline_cut_at_the_node_limit_says_so() {
    let slide = super::timeline::Slide { paragraphs: &|_, _, _| Some((0, 1)), color: &|_| [0; 3] };
    assert!(!super::timeline::records(&fades(10, None), &slide).unwrap().truncated);
    assert!(super::timeline::records(&fades(6_000, None), &slide).unwrap().truncated);
}

/// An effect whose paragraph is gone is left out whole: no behaviour without its target.
#[test]
fn an_effect_without_its_target_is_left_out_whole() {
    let slide = super::timeline::Slide { paragraphs: &|_, st, _| (st < 2).then_some((0, 1)), color: &|_| [0; 3] };
    let count = |markup: &str| {
        let t = super::timeline::records(markup, &slide).unwrap();
        let (mut effects, mut behaviours, mut targets) = (0, 0, 0);
        each_record(&t.tree, &mut |r| match r.kind {
            0xF12D => effects += 1,
            0xF12A => behaviours += 1,
            0xF13C => targets += 1,
            _ => {}
        });
        (t.unparagraphed, effects, behaviours, targets)
    };
    assert_eq!(count(&fades(2, Some(1))), (false, 2, 2, 2));
    assert_eq!(count(&fades(2, Some(5))), (true, 1, 1, 1));
}

#[test]
fn every_animation_effect_is_writable_and_unknown_ones_are_not() {
    let unwritable: Vec<&str> = craft_pptx::anim::ANIMATIONS.iter().map(|a| a.0).filter(|e| !crate::writable_animation(e)).collect();
    assert_eq!(unwritable, Vec::<&str>::new());
    assert!(!crate::writable_animation("no-such-effect"));
}

#[test]
fn unknown_presets_and_non_solid_lines_are_named() {
    let mut p = deck();
    let rect = Arc::make_mut(&mut p.slides[0]).shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
    rect.geom = craft_pptx::Geom::Preset { name: "aPresetFromTheFuture".into(), adj: vec![] };
    let mut line = Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 0)), 2.0);
    let stop = |pos: f64, r: u8| craft_pptx::style::GradientStop { pos, color: ColorRef::rgb(Rgba::rgb(r, 0, 0)) };
    line.fill = Some(Fill::Gradient(craft_pptx::style::Gradient {
        stops: vec![stop(0.0, 255), stop(1.0, 0)],
        shape: None,
        flip: None,
        rotate_with_shape: Some(true),
        tile: [0.0; 4],
    }));
    rect.line = Some(line);
    let (_, lost) = crate::export_report(&p).unwrap();
    for want in ["(written as rectangles): aPresetFromTheFuture", "gradient, pattern and picture lines"] {
        assert!(lost.iter().any(|l| l.contains(want)), "{want}: {lost:?}");
    }
}

#[test]
fn gradient_settings_the_format_cannot_hold_are_named() {
    use craft_pptx::style::{Gradient, GradientFlip, GradientShape, GradientStop};
    let stops = vec![
        GradientStop { pos: 0.0, color: ColorRef::rgb(Rgba::rgb(255, 0, 0)) },
        GradientStop { pos: 1.0, color: ColorRef::rgb(Rgba::rgb(0, 0, 255)) },
    ];
    let plain = Gradient {
        stops,
        shape: Some(GradientShape::Linear { angle: 90.0, scaled: true }),
        flip: Some(GradientFlip::None),
        rotate_with_shape: Some(true),
        tile: [0.0; 4],
    };
    let path = |focus| Some(GradientShape::Path { path: "circle".into(), focus });
    let cases = [
        (Gradient { flip: Some(GradientFlip::X), ..plain.clone() }, "gradient flips and tile boxes"),
        (Gradient { tile: [0.0, 0.0, -1.0, -1.0], ..plain.clone() }, "gradient flips and tile boxes"),
        (Gradient { rotate_with_shape: Some(false), ..plain.clone() }, "keep their angle when the shape turns"),
        (Gradient { shape: path([0.0, 0.0, 1.0, 1.0]), ..plain.clone() }, "path gradients centred off the middle"),
        (Gradient { shape: Some(GradientShape::Linear { angle: 45.0, scaled: true }), ..plain.clone() }, "scaled linear gradient angles"),
    ];
    let with = |g: Gradient| {
        let mut p = deck();
        let rect = Arc::make_mut(&mut p.slides[0]).shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
        rect.fill = Some(Fill::Gradient(g));
        crate::export_report(&p).unwrap().1
    };
    for (g, want) in cases {
        let lost = with(g);
        assert!(lost.iter().any(|l| l.contains(want)), "{want}: {lost:?}");
    }
    // Scaling a right angle and a centred path change nothing.
    assert!(with(plain.clone()).is_empty());
    assert!(with(Gradient { shape: path([0.5; 4]), ..plain }).is_empty());
}

#[test]
fn long_shape_names_are_cut_outside_a_surrogate_pair() {
    let mut p = deck();
    let rect = Arc::make_mut(&mut p.slides[0]).shapes.iter_mut().find(|sh| sh.id == ShapeId(1003)).unwrap();
    rect.name = format!("{}\u{1F600}", "n".repeat(1023));
    rect.descr = format!("{}\u{1F600}tail", "d".repeat(1022));
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("shape names and descriptions past 1024")), "{lost:?}");
    let back = read(&bytes);
    let sh = find(&back.slides[0], |sh| sh.name.starts_with('n'));
    assert_eq!(sh.name, "n".repeat(1023), "the half pair at the limit is left out");
    assert_eq!(sh.descr, format!("{}\u{1F600}", "d".repeat(1022)));
}

#[test]
fn bullets_the_format_cannot_hold_are_named() {
    let bullet_of = |char: &str| {
        let mut p = deck();
        let tb = Arc::make_mut(&mut p.slides[0]).shapes.iter_mut().find(|sh| sh.id == ShapeId(1002)).unwrap();
        tb.text.as_mut().unwrap().paragraphs[1].props.bullet = Some(Bullet::Char { char: char.into() });
        let (bytes, lost) = crate::export_report(&p).unwrap();
        let back = read(&bytes);
        let t = find(&back.slides[0], |sh| sh.name == "Shape 1002").text.clone().unwrap();
        (t.paragraphs[1].props.bullet.clone(), lost)
    };
    let (bullet, lost) = bullet_of("\u{1F600}");
    assert_eq!(bullet, Some(Bullet::Char { char: "•".into() }));
    assert!(lost.iter().any(|l| l.contains("past U+FFFF")), "{lost:?}");
    let (bullet, lost) = bullet_of("»>");
    assert_eq!(bullet, Some(Bullet::Char { char: "»".into() }));
    assert!(lost.iter().any(|l| l.contains("more than one character")), "{lost:?}");
}

#[test]
fn a_slide_show_set_to_a_missing_custom_show_is_named() {
    let mut p = deck();
    p.show.custom_show = Some("Gone".into());
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("custom show the presentation lacks")), "{lost:?}");
    assert_eq!(read(&bytes).show.custom_show, None);
}

#[test]
fn notes_text_takes_the_notes_masters_scheme_colours() {
    let mut p = deck();
    let mut nm = (*p.masters[0]).clone();
    nm.shapes.clear();
    nm.layouts.clear();
    nm.theme.colors.colors = [Rgba::rgb(9, 99, 199); 12];
    p.notes_master = Some(Arc::new(nm));
    let s = Arc::make_mut(&mut p.slides[0]);
    s.notes = TextBody {
        paragraphs: vec![Paragraph {
            runs: vec![Run::with("Note", RunProps { fill: Some(Fill::solid(ColorRef::rgb(Rgba::rgb(1, 2, 3)))), ..Default::default() })],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut bytes = crate::export(&p).unwrap();
    // The run's colour as the second scheme colour (text), as PowerPoint writes it.
    let at = bytes.windows(4).position(|w| w == [1, 2, 3, 0xFE]).unwrap();
    assert!(!bytes[at + 4..].windows(4).any(|w| w == [1, 2, 3, 0xFE]), "one notes run colour");
    bytes[at..at + 4].copy_from_slice(&[1, 0, 0, 0x08]);
    let back = read(&bytes);
    let run = &back.slides[0].notes.paragraphs[0].runs[0];
    assert_eq!(run.props.fill, Some(Fill::solid(ColorRef::rgb(Rgba::rgb(9, 99, 199)))));
}

#[test]
fn long_sound_names_are_cut_outside_a_surrogate_pair() {
    let mut p = deck();
    let stem = format!("{}\u{1F600}", "s".repeat(254));
    let chime = p.add_media(&format!("{stem}.wav"), "audio/wav", wav(8)).unwrap();
    let s = Arc::make_mut(&mut p.slides[0]);
    s.transition = Some(craft_pptx::Transition { kind: "fade".into(), duration_ms: 750, sound: Some(chime), ..Default::default() });
    let back = read(&crate::export(&p).unwrap());
    let media = back.media(back.slides[0].transition.as_ref().unwrap().sound.unwrap()).unwrap();
    assert!(media.name.starts_with(&"s".repeat(254)), "{}", media.name);
    assert!(!media.name.contains('\u{FFFD}') && !media.name.contains('\u{1F600}'), "the half pair at the limit is left out: {}", media.name);
}

#[test]
fn a_plain_cut_transition_is_named() {
    let mut p = deck();
    let cut = |option: &str| craft_pptx::Transition {
        kind: "cut".into(),
        option: option.into(),
        duration_ms: 500,
        advance_on_click: true,
        ..Default::default()
    };
    Arc::make_mut(&mut p.slides[0]).transition = Some(cut(""));
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("plain cut")), "{lost:?}");
    assert_eq!(read(&bytes).slides[0].transition, None);
    // Through black has an effect of its own.
    Arc::make_mut(&mut p.slides[0]).transition = Some(cut("throughBlack"));
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(read(&bytes).slides[0].transition.as_ref().map(|t| t.option.as_str()), Some("throughBlack"));
}

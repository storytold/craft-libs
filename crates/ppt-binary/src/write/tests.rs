//! Round trips: a presentation written here and read back by this crate's reader.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use craft_pptx::text::{Align, Bullet, ParaProps};
use craft_pptx::{
    ColorRef, Defaults, Fill, Line, Paragraph, PhType, Placeholder, Presentation, Rgba, Run, RunProps, Shape, ShapeId, ShapeKind, Size, Slide,
    SlideId, TextBody, Xfrm,
};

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
    let written = s.shapes.len();
    let (bytes, lost) = crate::export_report(&p).unwrap();
    assert!(lost.iter().any(|l| l.contains("ink")), "{lost:?}");
    assert!(lost.iter().any(|l| l.contains("links")), "{lost:?}");
    let back = read(&bytes);
    assert!(back.slides[0].shapes.len() < written);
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

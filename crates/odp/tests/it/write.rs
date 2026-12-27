//! What the writer puts in the package.

use std::io::{Cursor, Read};

use craft_odp::{CellLook, Kind, Options};
use craft_pptx::text::TextBody;
use craft_pptx::{Fill, Presentation, Rgba, Shape, ShapeId, ShapeKind, Xfrm};

use crate::common::{export_odp, export_odp_report, import, new_deck};

fn transparent_png() -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::new_rgba8(1, 1).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn read(zip: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn named_styles_come_before_automatic_ones() {
    // LibreOffice falls back to its default slide size when they don't.
    let styles = read(&export_odp(&new_deck()).unwrap(), "styles.xml");
    let (named, auto) = (styles.find("<office:styles"), styles.find("<office:automatic-styles"));
    assert!(named.is_some() && named < auto, "{styles}");
}

#[test]
fn writes_a_valid_package() {
    let mut p = new_deck();
    let png = transparent_png();
    let media = p.add_media("dot.png", "image/png", png).unwrap();
    let sl = std::sync::Arc::make_mut(&mut p.slides[0]);
    if let Some(t) = sl.shapes.iter_mut().find(|s| s.ph_type().is_some_and(|k| k.is_title())) {
        t.text = Some(TextBody::from_text("Hello & <ODF>"));
    }
    sl.shapes.push(Shape {
        id: craft_pptx::ShapeId(500),
        xfrm: Some(Xfrm::new(10.0, 10.0, 50.0, 50.0)),
        kind: ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, ..Default::default() } },
        ..Default::default()
    });
    sl.notes = TextBody::from_text("Say  hi");
    let bytes = export_odp(&p).unwrap();
    let mut z = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    {
        let first = z.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
    }
    let content = read(&bytes, "content.xml");
    craft_drawingml::xmlx::parse(content.as_bytes()).unwrap();
    craft_drawingml::xmlx::parse(read(&bytes, "styles.xml").as_bytes()).unwrap();
    craft_drawingml::xmlx::parse(read(&bytes, "META-INF/manifest.xml").as_bytes()).unwrap();
    assert!(content.contains("Hello &amp; &lt;ODF&gt;"), "{content}");
    assert!(content.contains("<draw:image xlink:href=\"Pictures/media"));
    assert!(content.contains("<presentation:notes>") && content.contains("Say <text:s text:c=\"1\"/>hi"));
    assert!(read(&bytes, "META-INF/manifest.xml").contains("image/png"));
    assert!(read(&bytes, "styles.xml").contains("fo:page-width=\"33.867cm\""));
}

#[test]
fn master_graphics_transitions_and_crops() {
    let mut p = new_deck();
    let master = std::sync::Arc::make_mut(&mut p.masters[0]);
    master.shapes.push(Shape {
        id: craft_pptx::ShapeId(900),
        name: "Logo bar".into(),
        xfrm: Some(Xfrm::new(0.0, 500.0, 960.0, 40.0)),
        ..Default::default()
    });
    let png = transparent_png();
    let media = p.add_media("dot.png", "image/png", png).unwrap();
    let sl = std::sync::Arc::make_mut(&mut p.slides[0]);
    sl.transition = Some(craft_pptx::anim::Transition {
        kind: "wipe".into(),
        option: "d".into(),
        duration_ms: 2000,
        advance_after_ms: Some(3500),
        ..Default::default()
    });
    sl.shapes.push(Shape {
        id: craft_pptx::ShapeId(501),
        xfrm: Some(Xfrm::new(10.0, 10.0, 50.0, 50.0)),
        kind: ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, crop: [0.5, 0.0, 0.0, 0.0], ..Default::default() } },
        ..Default::default()
    });
    let bytes = export_odp(&p).unwrap();
    let content = read(&bytes, "content.xml");
    let styles = read(&bytes, "styles.xml");
    assert!(styles.contains("draw:name=\"Logo bar\""), "the master's graphic is on its master page");
    assert!(!content.contains("Logo bar"), "and not copied onto the slide");
    assert!(content.contains("smil:type=\"barWipe\" smil:subtype=\"topToBottom\""), "{content}");
    assert!(content.contains("presentation:transition-speed=\"slow\"") && content.contains("presentation:duration=\"PT3.500S\""));
    assert!(content.contains("fo:clip=\"rect(0.000cm, 0.000cm, 0.000cm, 0.013cm)\""), "half of a 0.75 pt picture");
    let sl = std::sync::Arc::make_mut(&mut p.slides[0]);
    sl.show_master_shapes = false;
    assert!(read(&export_odp(&p).unwrap(), "content.xml").contains("presentation:background-objects-visible=\"false\""));
}

#[test]
fn ink_media_and_picture_fills() {
    use craft_pptx::{InkStroke, MediaClip, ShapeId};
    let mut p = new_deck();
    let png = p.add_media("dot.png", "image/png", transparent_png()).unwrap();
    let clip = p.add_media("clip.mp4", "video/mp4", vec![0; 8]).unwrap();
    let sl = std::sync::Arc::make_mut(&mut p.slides[0]);
    sl.shapes.push(Shape {
        id: ShapeId(601),
        xfrm: Some(Xfrm::new(10.0, 10.0, 100.0, 100.0)),
        kind: ShapeKind::Ink {
            strokes: vec![InkStroke { points: vec![(10.0, 10.0, 1.0), (60.0, 80.0, 1.0)], width: 3.0, highlighter: true, ..Default::default() }],
        },
        ..Default::default()
    });
    sl.shapes.push(Shape {
        id: ShapeId(602),
        xfrm: Some(Xfrm::new(200.0, 10.0, 160.0, 90.0)),
        kind: ShapeKind::Media(MediaClip { media: clip, video: true, loop_play: true, volume: 0.5, ..Default::default() }),
        ..Default::default()
    });
    sl.shapes.push(Shape {
        id: ShapeId(603),
        xfrm: Some(Xfrm::new(400.0, 10.0, 100.0, 100.0)),
        fill: Some(craft_pptx::style::Fill::Picture(craft_pptx::style::PictureFill { media: png, ..Default::default() })),
        ..Default::default()
    });
    let bytes = export_odp(&p).unwrap();
    let content = read(&bytes, "content.xml");
    let styles = read(&bytes, "styles.xml");
    assert!(content.contains("<draw:polyline ") && content.contains("svg:stroke-opacity=\"50%\""), "{content}");
    assert!(
        content.contains("<draw:plugin ") && content.contains("Media/") && content.contains("draw:name=\"Loop\" draw:value=\"true\""),
        "{content}"
    );
    assert!(styles.contains("<draw:fill-image ") && content.contains("draw:fill=\"bitmap\""), "{styles}");
    assert!(read(&bytes, "META-INF/manifest.xml").contains("video/mp4"));
}

/// `new_deck` with `shape` on its slide.
fn deck_with(shape: Shape) -> Presentation {
    let mut p = new_deck();
    std::sync::Arc::make_mut(&mut p.slides[0]).shapes.push(shape);
    p
}

fn lost(p: &Presentation, kind: Kind) -> Vec<String> {
    export_odp_report(p, kind).expect("export").1
}

#[test]
fn a_flat_document_says_what_it_cannot_hold() {
    use craft_pptx::MediaClip;
    use craft_pptx::style::PictureFill;
    let mut p = new_deck();
    let png = p.add_media("dot.png", "image/png", transparent_png()).unwrap();
    let clip = p.add_media("clip.mp4", "video/mp4", vec![0; 8]).unwrap();
    let with = |shape: Shape| {
        let mut p = p.clone();
        let shape = Shape { id: ShapeId(700), xfrm: Some(Xfrm::new(10.0, 10.0, 90.0, 90.0)), ..shape };
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes.push(shape);
        (lost(&p, Kind::Presentation).is_empty(), lost(&p, Kind::Flat).is_empty())
    };
    let fill = PictureFill { media: png, ..Default::default() };
    assert_eq!(with(Shape { fill: Some(Fill::Picture(fill.clone())), ..Default::default() }), (true, false));
    assert_eq!(
        with(Shape { kind: ShapeKind::Media(MediaClip { media: clip, video: true, ..Default::default() }), ..Default::default() }),
        (true, false)
    );
    assert_eq!(with(Shape { kind: ShapeKind::Picture { fill }, ..Default::default() }), (true, true), "a picture goes inline");
}

#[test]
fn padding_around_a_picture_is_reported() {
    use craft_pptx::style::PictureFill;
    let mut p = new_deck();
    let media = p.add_media("dot.png", "image/png", transparent_png()).unwrap();
    let mut with = |crop: [f64; 4]| {
        let kind = ShapeKind::Picture { fill: PictureFill { media, crop, ..Default::default() } };
        let shape = Shape { id: ShapeId(700), xfrm: Some(Xfrm::new(10.0, 10.0, 90.0, 90.0)), kind, ..Default::default() };
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes = vec![shape];
        lost(&p, Kind::Presentation)
    };
    assert!(with([0.2, 0.0, 0.0, 0.1]).is_empty());
    assert!(!with([-0.5, 0.0, 0.0, 0.0]).is_empty());
    assert!(!with([0.2, -0.5, 0.0, 0.0]).is_empty());
}

#[test]
fn animation_sounds_and_rewinding_are_reported() {
    use craft_pptx::anim::Animation;
    let mut p = new_deck();
    let sound = p.add_media("ding.wav", "audio/wav", vec![0; 8]).unwrap();
    let shape = p.slides[0].shapes[0].id;
    let mut with = |a: Animation| {
        std::sync::Arc::make_mut(&mut p.slides[0]).animations = vec![Animation { shape, ..a }];
        lost(&p, Kind::Presentation).is_empty()
    };
    assert!(with(Animation::default()));
    assert!(!with(Animation { sound: Some(sound), ..Default::default() }));
    assert!(!with(Animation { rewind: true, ..Default::default() }));

    let mut lines = Animation { shape, effect: "no such effect".into(), ..Default::default() };
    let mut count = |a: &Animation| {
        std::sync::Arc::make_mut(&mut p.slides[0]).animations = vec![a.clone()];
        lost(&p, Kind::Presentation).len()
    };
    let effect = count(&lines);
    lines.rewind = true;
    assert!(count(&lines) > effect, "also beside an effect that is lost itself");
}

#[test]
fn paragraph_builds_keep_their_delay() {
    use craft_pptx::anim::{Animation, TextBuild};
    let mut p = new_deck();
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    slide.shapes[0].text = Some(TextBody::from_text("One\nTwo\nThree"));
    slide.animations = vec![Animation { shape: slide.shapes[0].id, delay_ms: 100, text_build: TextBuild::ByParagraph, ..Default::default() }];
    let back = import(&export_odp(&p).unwrap()).unwrap();
    let a = &back.slides[0].animations;
    assert!(a.len() == 1 && a[0].text_build == TextBuild::ByParagraph && a[0].delay_ms == 100, "{a:?}");
}

#[test]
fn custom_shows_find_slides_with_commas_in_their_names() {
    let mut p = new_deck();
    std::sync::Arc::make_mut(&mut p.slides[0]).name = "Intro,Demo".into();
    let slides = vec![p.slides[0].id];
    assert_eq!(import(&export_odp(&p).unwrap()).unwrap().slides[0].name, "Intro,Demo", "kept where no show lists it");
    p.custom_shows.push(craft_pptx::CustomShow { name: "Short".into(), slides });
    let back = import(&export_odp(&p).unwrap()).unwrap();
    assert_eq!(back.custom_shows[0].slides, [back.slides[0].id]);
}

/// The caller's table look reaches tables on masters, and yields to what the text itself says.
#[test]
fn table_looks_reach_masters_and_yield_to_the_text() {
    use craft_pptx::style::ColorRef;
    use craft_pptx::table::{Cell, Row, Table};
    let (blue, red) = (Rgba::rgb(0, 0, 255), Rgba::rgb(255, 0, 0));
    let mut own = TextBody::from_text("own");
    own.paragraphs[0].def_props.fill = Some(Fill::solid(ColorRef::rgb(red)));
    own.paragraphs[0].def_props.bold = Some(false);
    let cells = vec![Cell { text: TextBody::from_text("plain"), ..Default::default() }, Cell { text: own, ..Default::default() }];
    let table = Table { cols: vec![100.0; 2], rows: vec![Row { height: 30.0, cells }], ..Default::default() };
    let shape = Shape { id: ShapeId(800), xfrm: Some(Xfrm::new(10.0, 10.0, 200.0, 30.0)), kind: ShapeKind::Table(table), ..Default::default() };
    let look = |_: &Presentation, _: &craft_pptx::Slide, _: &Shape, _: usize, _: usize| {
        Some(CellLook { text: Some(blue), bold: true, ..Default::default() })
    };
    let mut options = Options::default();
    options.cell_look = Some(&look);

    let back = import(&craft_odp::export(&deck_with(shape.clone()), &options).unwrap().bytes).unwrap();
    let ShapeKind::Table(t) = &back.slides[0].shapes.iter().find(|s| matches!(s.kind, ShapeKind::Table(_))).unwrap().kind else { panic!() };
    let props = |c: usize| &t.rows[0].cells[c].text.paragraphs[0].runs[0].props;
    let solid = |c| Some(Fill::solid(ColorRef::rgb(c)));
    assert_eq!((&props(0).fill, props(0).bold), (&solid(blue), Some(true)));
    assert_eq!((&props(1).fill, props(1).bold.unwrap_or(false)), (&solid(red), false));

    let mut p = new_deck();
    std::sync::Arc::make_mut(&mut p.masters[0]).shapes.push(shape);
    let styles = read(&craft_odp::export(&p, &options).unwrap().bytes, "styles.xml");
    assert!(styles.contains("<table:table>") && styles.contains("#0000ff"), "{styles}");
}

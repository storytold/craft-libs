//! What the writer puts in the package.

use std::io::{Cursor, Read};

use craft_pptx::text::TextBody;
use craft_pptx::{Shape, ShapeKind, Xfrm};

use crate::common::{export_odp, new_deck};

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

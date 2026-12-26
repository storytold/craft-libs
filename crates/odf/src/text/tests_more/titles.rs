//! A picture's or chart's title (`svg:title`) beside its description (`svg:desc`): two strings,
//! written apart and read apart (storytold/wordcraft#7220).

use crate::text::tests::{NS_T, entry, zip_of};
use crate::text::{export, import};
use craft_wordmodel::para::{AltText, Float, InlineObject, OBJ, Run};
use craft_wordmodel::{Document, Paragraph};

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(4, 4, image::Rgb([30, 200, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A document of one paragraph holding `object(media)` after a word, `media` a picture in it.
fn doc_with(object: impl FnOnce(String) -> InlineObject) -> Document {
    let mut d = Document::new();
    let media = d.add_media(png(), "png");
    let mut p = Paragraph::new();
    p.text = format!("See {OBJ}");
    p.objects.push(object(media));
    p.runs = vec![Run { len: 4, props: Default::default() }, Run { len: OBJ.len_utf8(), props: Default::default() }];
    d.body = vec![craft_wordmodel::para_block(p)];
    d
}

fn picture(title: &str, descr: &str, decorative: bool) -> Document {
    doc_with(|media| InlineObject::Image {
        media,
        w: 50.0,
        h: 20.0,
        alt: descr.into(),
        float: Float { alt: AltText { title: title.into(), decorative, ..Default::default() }, ..Default::default() },
        crop: [0.0; 4],
        fx: Default::default(),
        ole: None,
    })
}

fn chart(title: &str, descr: &str) -> Document {
    use craft_wordmodel::chart::{ChartSpec, ChartType};
    use craft_wordmodel::graphic::{Graphic, GraphicKind};
    let graphic = Graphic {
        kind: GraphicKind::Chart,
        w: 300.0,
        h: 180.0,
        chart: Some(std::sync::Arc::new(ChartSpec::sample(ChartType::Bar))),
        ..Default::default()
    };
    doc_with(|_| InlineObject::Graphic {
        w: 300.0,
        h: 180.0,
        alt: descr.into(),
        float: Float { alt: AltText { title: title.into(), ..Default::default() }, ..Default::default() },
        graphic: std::sync::Arc::new(graphic),
    })
}

/// The title and description of the document's first picture or chart.
fn title_and_description(d: &Document) -> (String, String) {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| &p.objects)
        .find_map(|o| match o {
            InlineObject::Image { alt, float, .. } | InlineObject::Graphic { alt, float, .. } => Some((float.alt.title.clone(), alt.clone())),
            _ => None,
        })
        .expect("a picture or chart")
}

#[test]
fn a_picture_in_line_is_saved_with_its_title_and_its_description() {
    let saved = export(&picture("Crop <title>", "Three color bands", false)).unwrap();
    let content = entry(&saved, "content.xml");
    // The title comes first, as a frame's schema orders them.
    assert!(content.contains("<svg:title>Crop &lt;title&gt;</svg:title><svg:desc>Three color bands</svg:desc>"), "{content}");
    assert_eq!(title_and_description(&import(&saved).unwrap()), ("Crop <title>".to_string(), "Three color bands".to_string()));
    // The title is all that it adds: the picture is placed and styled as one without a title.
    let plain = entry(&export(&picture("", "Three color bands", false)).unwrap(), "content.xml");
    assert_eq!(content.replace("<svg:title>Crop &lt;title&gt;</svg:title>", ""), plain);
}

#[test]
fn a_title_alone_is_saved_and_does_not_become_the_description() {
    let saved = export(&picture("Crop title", "", false)).unwrap();
    let content = entry(&saved, "content.xml");
    assert!(content.contains("<svg:title>Crop title</svg:title>") && !content.contains("<svg:desc>"), "{content}");
    assert_eq!(title_and_description(&import(&saved).unwrap()), ("Crop title".to_string(), String::new()));
}

#[test]
fn a_decorative_picture_is_saved_without_its_title() {
    let content = entry(&export(&picture("Crop title", "Three color bands", true)).unwrap(), "content.xml");
    assert!(!content.contains("<svg:title>") && !content.contains("<svg:desc>"), "{content}");
}

#[test]
fn a_chart_is_saved_with_its_title_and_its_description() {
    let saved = export(&chart("Sales", "Bars by quarter")).unwrap();
    let content = entry(&saved, "content.xml");
    assert!(content.contains("<svg:title>Sales</svg:title><svg:desc>Bars by quarter</svg:desc>"), "{content}");
    assert_eq!(title_and_description(&import(&saved).unwrap()), ("Sales".to_string(), "Bars by quarter".to_string()));
}

#[test]
fn a_frame_read_with_a_title_and_a_description_keeps_them_apart() {
    const NS_D: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let open = |frame: &str| {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:frame {frame} svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/><svg:title> A dot </svg:title><svg:desc>One pixel of our own.</svg:desc></draw:frame>Text beside.</text:p></office:text></office:body></office:document-content>"#
        );
        import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/a.png", &png())])).unwrap()
    };
    // In line and floating alike.
    for frame in [r#"text:anchor-type="as-char""#, r#"text:anchor-type="paragraph""#] {
        assert_eq!(title_and_description(&open(frame)), ("A dot".to_string(), "One pixel of our own.".to_string()), "{frame}");
    }
}

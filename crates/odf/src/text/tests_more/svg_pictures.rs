//! A picture a frame offers only as an SVG (ODF 1.3 §10.4.4 `draw:image`), which WordCraft
//! doesn't draw, is still the paragraph's picture: an edit beside it leaves it in the saved file.
//!
//! The samples are written here for the purpose.

use std::io::Cursor;

use crate::text::tests::{NS_T, content_of, zip_of};
use crate::text::{export, import};
use craft_wordmodel::Pos;

const NS_D: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
const SVG: &[u8] = br##"<?xml version="1.0" encoding="UTF-8"?>
<!-- a sample drawn for this test -->
<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20"><rect width="40" height="20" fill="#336699"/></svg>"##;

fn png() -> Vec<u8> {
    let mut png = Cursor::new(Vec::new());
    image::RgbImage::new(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

/// A paragraph of text and a frame holding `images` in line, a paragraph of text alone, and one
/// with a PNG picture.
fn package(images: &str) -> Vec<u8> {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>Plain picture<draw:frame draw:name="Art" text:anchor-type="as-char" svg:width="1in" svg:height="0.5in">{images}</draw:frame></text:p><text:p>Text alone.</text:p><text:p><draw:frame draw:name="Dots" text:anchor-type="as-char" svg:width="1in" svg:height="0.5in"><draw:image xlink:href="Pictures/dots.png" xlink:type="simple"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("Pictures/art.svg", SVG),
        ("Pictures/dots.png", &png()),
    ])
}

/// The bytes of each picture the first paragraph of `saved`'s text links, in order.
fn first_paragraphs_pictures(saved: &[u8]) -> Vec<Vec<u8>> {
    let content = content_of(saved);
    let para = content.split("<text:p").nth(1).unwrap_or_default();
    let para = para.split("</text:p>").next().unwrap_or_default();
    let mut z = crate::Package::open(saved, &crate::Limits::DEFAULT).unwrap();
    para.split("<draw:image ")
        .skip(1)
        .map(|image| {
            let href = image.split("xlink:href=\"").nth(1).and_then(|h| h.split('"').next()).unwrap();
            z.read(href.trim_start_matches("./")).unwrap().unwrap_or_else(|| panic!("{href} is in the package"))
        })
        .collect()
}

const SVG_ALONE: &str = r#"<draw:image xlink:href="Pictures/art.svg" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#;

#[test]
fn editing_text_beside_an_svg_picture_leaves_the_picture() {
    let mut d = import(&package(SVG_ALONE)).unwrap();
    d.insert_text(&Pos::body(0, 0), "Edited ", &Default::default()).unwrap();
    let saved = export(&d).unwrap();
    let content = content_of(&saved);
    assert!(content.contains("Edited Plain picture"), "{content}");
    assert_eq!(first_paragraphs_pictures(&saved), [SVG.to_vec()], "{content}");
    // Still a picture of the frame's size, and declared as what it is.
    let para = content.split("</text:p>").next().unwrap();
    assert!(para.contains(r#"svg:width="72pt" svg:height="36pt""#), "{para}");
    let manifest = crate::text::tests::entry(&saved, "META-INF/manifest.xml");
    assert!(manifest.contains(r#"manifest:media-type="image/svg+xml""#), "{manifest}");
    // The other picture is as it was.
    assert!(content.contains(r#"xlink:href="Pictures/dots.png""#), "{content}");
    // And it is there after another open, edit and save.
    let mut again = import(&saved).unwrap();
    again.insert_text(&Pos::body(0, 0), "Twice ", &Default::default()).unwrap();
    assert_eq!(first_paragraphs_pictures(&export(&again).unwrap()), [SVG.to_vec()]);
}

#[test]
fn an_unedited_paragraph_with_an_svg_picture_is_written_as_read() {
    let d = import(&package(SVG_ALONE)).unwrap();
    let saved = export(&d).unwrap();
    let content = content_of(&saved);
    let frame =
        format!(r#"Plain picture<draw:frame draw:name="Art" text:anchor-type="as-char" svg:width="1in" svg:height="0.5in">{SVG_ALONE}</draw:frame>"#);
    assert!(content.contains(&frame), "{content}");
    // Under the name it had, and no other.
    let z = crate::Package::open(&saved, &crate::Limits::DEFAULT).unwrap();
    let svgs: Vec<&str> = z.names().filter(|n| n.ends_with(".svg")).collect();
    assert_eq!(svgs, ["Pictures/art.svg"]);
}

#[test]
fn an_svg_offered_with_a_picture_wordcraft_draws_leaves_that_one_the_picture() {
    // Offered in order of preference: the vector first, a PNG for readers that can't draw it.
    let both = format!(r#"{SVG_ALONE}<draw:image xlink:href="Pictures/dots.png" xlink:type="simple"/>"#);
    let mut d = import(&package(&both)).unwrap();
    d.insert_text(&Pos::body(0, 0), "Edited ", &Default::default()).unwrap();
    assert_eq!(first_paragraphs_pictures(&export(&d).unwrap()), [png()]);
}

#[test]
fn bytes_that_are_not_an_svg_are_not_a_picture() {
    for (name, other) in [
        ("xml", br#"<?xml version="1.0"?><!DOCTYPE note [<!ENTITY a "<svg>">]><note><svg/></note>"#.as_slice()),
        ("text", b"svg".as_slice()),
        ("unfinished", b"<?xml version=\"1.0\"".as_slice()),
        ("comment", b"<!-- <svg> ".as_slice()),
        ("empty", b"".as_slice()),
    ] {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>Plain picture<draw:frame text:anchor-type="as-char" svg:width="1in" svg:height="0.5in"><draw:image xlink:href="Pictures/other"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
        );
        let mut d = import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/other", other)])).unwrap();
        d.insert_text(&Pos::body(0, 0), "Edited ", &Default::default()).unwrap();
        assert!(first_paragraphs_pictures(&export(&d).unwrap()).is_empty(), "{name}");
    }
}

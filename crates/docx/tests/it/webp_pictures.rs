//! A WebP picture is saved as PNG with the same pixels: readers of the file without WebP support
//! showed it as missing, and the Word 2003 XML writer, which holds no WebP, dropped it. A WebP that
//! doesn't decode is saved as it was. Original synthetic pictures, generated in code.
use craft_wordmodel::{CharProps, Document, InlineObject, Pos};
use std::io::Read;
use std::sync::Arc;

/// A 3×2 picture with distinct colours and a see-through pixel.
fn pixels() -> image::RgbaImage {
    let mut picture = image::RgbaImage::new(3, 2);
    for (x, y, p) in picture.enumerate_pixels_mut() {
        *p = image::Rgba([40 + 70 * x as u8, 200 - 90 * y as u8, 120, if (x, y) == (2, 1) { 0 } else { 255 }]);
    }
    picture
}

fn webp() -> Vec<u8> {
    let mut out = Vec::new();
    pixels().write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::WebP).unwrap();
    assert!(out.starts_with(b"RIFF") && &out[8..12] == b"WEBP");
    out
}

fn with_picture(media: &str, bytes: Vec<u8>) -> Document {
    let mut doc = Document::new();
    doc.media.insert(media.into(), Arc::new(bytes));
    let picture = InlineObject::Image {
        media: media.into(),
        w: 30.0,
        h: 20.0,
        alt: String::new(),
        float: Default::default(),
        crop: [0.0; 4],
        ole: None,
        fx: Default::default(),
    };
    doc.insert_object(&Pos::body(0, 0), picture, &CharProps::default()).unwrap();
    doc
}

fn parts(bytes: &[u8]) -> Vec<String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect()
}

fn part(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = Vec::new();
    z.by_name(name).unwrap().read_to_end(&mut out).unwrap();
    out
}

#[test]
fn a_webp_picture_is_saved_as_png_with_the_same_pixels() {
    let saved = craft_docx::write(&with_picture("photo.webp", webp())).unwrap();
    let names = parts(&saved);
    let media: Vec<&String> = names.iter().filter(|n| n.starts_with("word/media/")).collect();
    assert_eq!(media.len(), 1, "{names:?}");
    assert!(media[0].ends_with(".png"), "{names:?}");
    let png = part(&saved, media[0]);
    assert_eq!(image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().to_rgba8(), pixels(), "the same pixels, alpha kept");

    let file = media[0].trim_start_matches("word/");
    let rels = String::from_utf8(part(&saved, "word/_rels/document.xml.rels")).unwrap();
    assert!(rels.contains(&format!(r#"Target="{file}""#)), "the drawing's relationship names the PNG: {rels}");
    let types = String::from_utf8(part(&saved, "[Content_Types].xml")).unwrap();
    assert!(types.contains(r#"Extension="png" ContentType="image/png""#) && !types.contains("image/webp"), "{types}");

    // Read back, the picture is the PNG.
    let back = craft_docx::read(&saved).unwrap();
    let p = back.body[0].as_para().unwrap();
    let Some(InlineObject::Image { media, .. }) = p.objects.first() else { panic!("the picture is read back") };
    assert_eq!(back.media.get(media).unwrap().as_slice(), png.as_slice());
}

#[test]
fn a_webp_picture_is_kept_in_word_2003_xml() {
    let xml = String::from_utf8(craft_docx::write_wordml2003(&with_picture("photo.webp", webp())).unwrap()).unwrap();
    assert_eq!(xml.matches("<w:binData ").count(), 1, "the picture's data is in the file");
    assert!(xml.contains(".png\""), "named as the PNG it is");
}

#[test]
fn a_webp_that_does_not_decode_is_saved_as_it_was() {
    let mut damaged = webp();
    let len = damaged.len();
    damaged[20..len].iter_mut().for_each(|b| *b = 0x5A);
    let saved = craft_docx::write(&with_picture("photo.webp", damaged.clone())).unwrap();
    assert_eq!(part(&saved, "word/media/photo.webp"), damaged);
}

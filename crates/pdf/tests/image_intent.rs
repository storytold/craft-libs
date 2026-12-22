//! An image's rendering intent is written as its `/Intent` (krilla patch 24).
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use backend::geom::Size;
use backend::image::{Image, RenderingIntent};
use backend::page::PageSettings;
use craft_pdf::write::{Metadata, Writer, backend};

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack.windows(needle.len()).filter(|w| *w == needle).count()
}

fn draw(images: &[Image]) -> Vec<u8> {
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(100.0, 100.0).unwrap());
    let mut surface = page.surface();
    let size = Size::from_wh(10.0, 10.0).unwrap();
    for image in images {
        surface.draw_image(image.clone(), size);
    }
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

fn opaque() -> Image {
    Image::from_rgba8([200, 200, 200, 255].repeat(4), 2, 2)
}

#[test]
fn only_an_image_given_an_intent_carries_one() {
    let image = opaque();
    let pdf = draw(&[image.clone(), image.with_rendering_intent(Some(RenderingIntent::Saturation))]);

    // Opaque, so no soft mask: one image XObject per draw.
    assert_eq!(count(&pdf, b"/Subtype/Image"), 2, "the intent keeps the two draws apart");
    assert_eq!(count(&pdf, b"/Intent"), 1, "the image without an intent has no /Intent");
}

#[test]
fn each_intent_is_written_with_its_own_name() {
    let cases: [(Option<RenderingIntent>, &[u8]); 4] = [
        (Some(RenderingIntent::Perceptual), b"/Intent/Perceptual"),
        (Some(RenderingIntent::RelativeColorimetric), b"/Intent/RelativeColorimetric"),
        (Some(RenderingIntent::Saturation), b"/Intent/Saturation"),
        (Some(RenderingIntent::AbsoluteColorimetric), b"/Intent/AbsoluteColorimetric"),
    ];
    for (intent, name) in cases {
        let pdf = draw(&[opaque().with_rendering_intent(intent)]);
        assert_eq!(count(&pdf, name), 1, "{intent:?} is written as {}", String::from_utf8_lossy(name));
    }
    let pdf = draw(&[opaque().with_rendering_intent(None)]);
    assert_eq!(count(&pdf, b"/Intent"), 0, "None writes no /Intent");
}

/// The dictionary (the text before `stream`) of each image XObject in `pdf`.
fn image_dicts(pdf: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut rest = pdf;
    while let Some(end) = rest.windows(6).position(|w| w == b"endobj") {
        let obj = &rest[..end];
        let dict = obj.windows(6).position(|w| w == b"stream").map_or(obj, |s| &obj[..s]);
        if count(dict, b"/Subtype/Image") > 0 {
            out.push(dict);
        }
        rest = &rest[end + 6..];
    }
    out
}

#[test]
fn the_soft_mask_of_an_image_with_an_intent_has_none() {
    let image = Image::from_rgba8([200, 40, 40, 128].repeat(4), 2, 2);
    let pdf = draw(&[image.with_rendering_intent(Some(RenderingIntent::Perceptual))]);

    let (masks, colour): (Vec<_>, Vec<_>) = image_dicts(&pdf).into_iter().partition(|d| count(d, b"/DeviceGray") > 0);
    assert!(!masks.is_empty() && !colour.is_empty(), "a colour image and its DeviceGray soft mask");
    assert!(colour.iter().all(|d| count(d, b"/Intent/Perceptual") == 1), "the colour image carries the intent");
    assert!(masks.iter().all(|d| count(d, b"/Intent") == 0), "the soft mask carries none");
}

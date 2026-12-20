//! An image's rendering intent is written as its `/Intent` (krilla patch 23).
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use backend::geom::Size;
use backend::image::{Image, RenderingIntent};
use backend::page::PageSettings;
use craft_pdf::write::{Metadata, Writer, backend};

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack.windows(needle.len()).filter(|w| *w == needle).count()
}

#[test]
fn only_an_image_given_an_intent_carries_one() {
    let image = Image::from_rgba8([200, 200, 200, 255].repeat(4), 2, 2);
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(100.0, 100.0).unwrap());
    let mut surface = page.surface();
    let size = Size::from_wh(10.0, 10.0).unwrap();
    surface.draw_image(image.clone(), size);
    surface.draw_image(image.with_rendering_intent(RenderingIntent::Saturation), size);
    surface.finish();
    page.finish();
    let pdf = writer.finish().unwrap();

    // Opaque, so no soft mask: one image XObject per draw.
    assert_eq!(count(&pdf, b"/Subtype/Image"), 2, "the intent keeps the two draws apart");
    assert_eq!(count(&pdf, b"/Intent"), 1, "the image without an intent has no /Intent");
    assert_eq!(count(&pdf, b"/Intent/Saturation"), 1);
}

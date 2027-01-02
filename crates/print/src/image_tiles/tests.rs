//! Synthetic scan samples provide an independent check of pixel placement and bytes.

use std::borrow::Cow;
use std::sync::Arc;

use craft_pdf::cos::{Dict, Document, Object, SaveOptions, Stream, write_full};
use craft_ui::testing::trial;

use super::{DOWNSAMPLED_ABOVE, samples, spool_copy};
use crate::Cancel;

fn pixel(x: u32, y: u32) -> u8 {
    ((x + 3 * y) % 251) as u8
}

fn source(width: u32, height: u32, remap: bool) -> Vec<u8> {
    let mut doc = Document::new_empty();
    let pages = doc.get(doc.root().unwrap()).as_dict().unwrap().reference(b"Pages").unwrap();
    let mut image = Dict::new();
    image.set("Subtype", Object::name("Image"));
    image.set("Width", Object::Int(i64::from(width)));
    image.set("Height", Object::Int(i64::from(height)));
    image.set("ColorSpace", Object::name("DeviceGray"));
    image.set("BitsPerComponent", Object::Int(8));
    let samples: Vec<_> = (0..height).flat_map(|y| (0..width).map(move |x| pixel(x, y))).collect();
    let image = doc.add(Object::Stream(Stream::flate(image, &samples)));
    let mut objects = Dict::new();
    objects.set("Scan", Object::Ref(image));
    let mut resources = Dict::new();
    resources.set("XObject", Object::Dict(objects));
    if remap {
        let mut spaces = Dict::new();
        spaces.set("DefaultGray", Object::name("DeviceGray"));
        resources.set("ColorSpace", Object::Dict(spaces));
    }
    let contents = doc.add(Object::Stream(Stream::flate(Dict::new(), b"q 200 0 0 300 0 0 cm /Scan Do Q")));
    let mut page = Dict::new();
    page.set("Type", Object::name("Page"));
    page.set("Parent", Object::Ref(pages));
    page.set("MediaBox", Object::Array([0, 0, 200, 300].map(Object::Int).to_vec()));
    page.set("Contents", Object::Ref(contents));
    page.set("Resources", Object::Dict(resources));
    let page = doc.add(page);
    doc.update_dict(pages, |d| {
        d.set("Count", Object::Int(1));
        d.set("Kids", Object::Array(vec![Object::Ref(page)]));
    })
    .unwrap();
    write_full(&doc, &SaveOptions::default()).unwrap()
}

#[trial]
fn large_scans_keep_original_samples_and_every_edge_pixel() {
    // At 2001 pixels across, the only column needs no overlap or clipping on the right.
    let pdf = source(2001, 2100, false);
    let copy = spool_copy(&pdf, &Cancel::new()).unwrap();
    assert!(matches!(copy, Cow::Owned(_)));
    let tiled = Document::open(Arc::new(copy.into_owned())).unwrap();
    let form = tiled
        .scan_objects()
        .find_map(|(_, object)| match object.as_ref() {
            Object::Stream(stream) if stream.dict.name(b"Subtype") == Some(b"Form") => Some(stream.clone()),
            _ => None,
        })
        .unwrap();
    let content = String::from_utf8(form.decoded().unwrap()).unwrap();
    assert_eq!(content.matches("re W n").count(), 1);
    assert!(content.contains(" 1 0."), "the first tile's clip spans the full width: {content}");
    let resources = tiled.dict(form.dict.get(b"Resources").unwrap()).unwrap();
    let objects = tiled.dict(resources.get(b"XObject").unwrap()).unwrap();
    for (name, y) in [(b"T0", 0), (b"T1", 2000)] {
        let tile = tiled.resolve(objects.get(name).unwrap());
        let Object::Stream(tile) = tile.as_ref() else { panic!("expected an image tile") };
        let width = tile.dict.int(b"Width").unwrap() as u32;
        let height = tile.dict.int(b"Height").unwrap() as u32;
        assert!(u64::from(width) * u64::from(height) <= DOWNSAMPLED_ABOVE);
        assert_eq!(width, 2001);
        let samples = tile.decoded().unwrap();
        assert_eq!(samples[0], pixel(0, y));
        assert_eq!(samples[2000], pixel(2000, y));
        assert_eq!(samples.last().copied(), Some(pixel(2000, y + height - 1)));
    }
}

#[trial]
fn remapped_device_color_keeps_the_original_pdf() {
    let pdf = source(2001, 2100, true);
    assert!(matches!(spool_copy(&pdf, &Cancel::new()).unwrap(), Cow::Borrowed(bytes) if bytes == pdf));
}

#[trial]
fn cancelled_jobs_stop_image_preparation() {
    let cancel = Cancel::new();
    assert!(cancel.cancel());
    assert!(spool_copy(b"unused", &cancel).is_err());
}

#[trial]
fn contradictory_jpeg_color_transforms_leave_the_source_samples_untouched() {
    // A synthetic JPEG header whose Adobe APP14 marker declares YCbCr.
    let jpeg = b"\xff\xd8\xff\xee\0\x0eAdobe\0\x64\0\0\0\0\x01\xff\xda";
    let doc = Document::new_empty();
    let mut image = Dict::new();
    image.set("Filter", Object::name("DCTDecode"));
    let stream = Stream::from_raw(image.clone(), jpeg.to_vec());
    assert_eq!(samples::ycc_encoded(&doc, &stream), Some(true));
    let mut parms = Dict::new();
    parms.set("ColorTransform", Object::Int(0));
    image.set("DecodeParms", Object::Dict(parms));
    let stream = Stream::from_raw(image, jpeg.to_vec());
    assert_eq!(samples::ycc_encoded(&doc, &stream), None);
}

/// Empty and malformed input keeps its original bytes: no panic, and nothing is tiled.
#[trial]
fn empty_and_malformed_input_keeps_the_original() {
    let cancel = Cancel::new();
    for bytes in [&b""[..], &b"not a pdf"[..]] {
        assert!(matches!(spool_copy(bytes, &cancel).unwrap(), Cow::Borrowed(b) if b == bytes));
    }
}

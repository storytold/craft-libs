//! The macOS pasteboard types: the types and data each part of a write goes under, and the MIME type each type is
//! read as. Plain names and bytes, so the mapping is tested on every platform.

use std::borrow::Cow;

#[cfg(feature = "clipboard-system")]
use super::plan::Plan;
use super::plan::{Content, Part, Picture};
#[cfg(feature = "drag-out-system")]
use super::types::RGBA8;
#[cfg(feature = "clipboard-system")]
use super::types::{ClipFormat, URI_LIST};
use super::types::{ClipboardImage, EPS, HTML, MATHML, PDF, PNG, RTF, SVG, TEXT, app_type_name};

/// RTF's pasteboard type (`NSPasteboardTypeRTF`, whose extern static needs `unsafe` to read,
/// which this crate forbids). The other standard types are named the same way.
pub(super) const RTF_TYPE: &str = "public.rtf";
/// SVG's pasteboard type (the `public.svg-image` uniform type).
pub(super) const SVG_TYPE: &str = "public.svg-image";
/// PDF's pasteboard type (`NSPasteboardTypePDF`).
pub(super) const PDF_TYPE: &str = "com.adobe.pdf";
/// The type some PDF-writing apps (Preview among them) put a PDF under. Read only.
#[cfg(feature = "clipboard-system")]
pub(super) const APPLE_PDF_TYPE: &str = "Apple PDF pasteboard type";
/// PNG's pasteboard type (`NSPasteboardTypePNG`).
pub(super) const PNG_TYPE: &str = "public.png";
/// TIFF's pasteboard type (`NSPasteboardTypeTIFF`), the bitmap type every macOS app reads.
pub(super) const TIFF_TYPE: &str = "public.tiff";
/// Text's pasteboard type (`NSPasteboardTypeString`).
pub(super) const TEXT_TYPE: &str = "public.utf8-plain-text";
/// HTML's pasteboard type (`NSPasteboardTypeHTML`).
pub(super) const HTML_TYPE: &str = "public.html";
/// EPS's pasteboard type (the `com.adobe.encapsulated-postscript` uniform type). Read only.
pub(super) const EPS_TYPE: &str = "com.adobe.encapsulated-postscript";
/// The MathML types (W3C MathML 3 §6.2.4): presentation markup, and the generic type for
/// readers that only know that one.
pub(super) const MATHML_TYPES: [&str; 2] = ["public.mathml.presentation", "public.mathml"];

/// The pasteboard type the bytes of `mime` ([`SVG`], [`PDF`], [`PNG`], [`EPS`] or an app type) go under. An app type
/// goes under its registered [`ClipFormat`](super::types::ClipFormat)'s `macos` type.
pub(super) fn pasteboard_type(mime: &str) -> Option<&'static str> {
    match mime {
        SVG => Some(SVG_TYPE),
        PDF => Some(PDF_TYPE),
        PNG => Some(PNG_TYPE),
        EPS => Some(EPS_TYPE),
        mime => app_type_name(mime, |format| format.macos),
    }
}

/// The pasteboard types a read of `mime` takes its bytes from, the first one held first.
#[cfg(feature = "clipboard-system")]
pub(super) fn read_types(mime: &str) -> Vec<&str> {
    match mime {
        PDF => vec![PDF_TYPE, APPLE_PDF_TYPE],
        mime => pasteboard_type(mime).into_iter().collect(),
    }
}

/// The MIME type a pasteboard type is read as, for `formats`; `None` for types nothing reads. A registered app type's
/// pasteboard type is read as its MIME type.
#[cfg(feature = "clipboard-system")]
pub(super) fn mime(name: &str) -> Option<&'static str> {
    match name {
        TEXT_TYPE => Some(TEXT),
        HTML_TYPE => Some(HTML),
        PNG_TYPE | TIFF_TYPE => Some(PNG),
        SVG_TYPE => Some(SVG),
        PDF_TYPE | APPLE_PDF_TYPE => Some(PDF),
        EPS_TYPE => Some(EPS),
        "public.file-url" => Some(URI_LIST),
        RTF_TYPE => Some(RTF),
        name if MATHML_TYPES.contains(&name) => Some(MATHML),
        name => ClipFormat::of_macos(name).map(|format| format.mime),
    }
}

/// Whether one of the pasteboard types `names` is read as the MIME type `wanted`, however long the list is.
#[cfg(feature = "clipboard-system")]
pub(super) fn any_read_as(mut names: impl Iterator<Item = String>, wanted: &str) -> bool {
    names.any(|name| mime(&name) == Some(wanted))
}

/// What a pasteboard type is set to.
#[derive(Debug, PartialEq)]
pub(super) enum Item<'a> {
    /// A string (`setString:forType:`).
    String(Cow<'a, str>),
    /// Bytes (`setData:forType:`).
    Data(Cow<'a, [u8]>),
}

/// The types of every part of a write, in the caller's order of the flavours they come from: a bitmap's PNG and TIFF
/// can come from different flavours, and an app that takes the first type it knows must find the preferred one first.
#[cfg(feature = "clipboard-system")]
pub(super) fn plan_items<'a>(plan: &'a Plan<'_>) -> Vec<(usize, &'a str, Item<'a>)> {
    let mut all: Vec<_> = plan.parts.iter().flat_map(items).collect();
    all.sort_by_key(|&(index, ..)| index);
    all
}

/// The pasteboard types one part of a write goes under, in the order they are set, each with its data and the index
/// of the flavour it comes from. A bitmap goes as the caller's PNG and as a TIFF of its pixels; copied files go as
/// file URL items of their own, so they give none.
#[cfg(feature = "clipboard-system")]
pub(super) fn items<'a>(part: &'a Part<'_>) -> Vec<(usize, &'a str, Item<'a>)> {
    let names = match &part.content {
        Content::Bytes { mime, .. } => byte_type_names(mime),
        Content::Picture(_) => vec![PNG_TYPE, TIFF_TYPE],
        Content::Files(_) => Vec::new(),
    };
    names.into_iter().filter_map(|name| item(part, name).map(|(index, item)| (index, name, item))).collect()
}

/// The pasteboard types a write puts the caller's bytes of `mime` under, in the order they are set. None for a bitmap,
/// for copied files and for a type a write does not offer.
fn byte_type_names(mime: &str) -> Vec<&'static str> {
    match mime {
        TEXT => vec![TEXT_TYPE],
        HTML => vec![HTML_TYPE],
        MATHML => MATHML_TYPES.to_vec(),
        RTF => vec![RTF_TYPE],
        PNG | EPS => Vec::new(),
        mime => pasteboard_type(mime).into_iter().collect(),
    }
}

/// The pasteboard types a flavor of `mime` can be offered under before its bytes are made, in the order a write sets
/// them. A PNG gives a TIFF too when the app has a decoder for it (`decodes`).
#[cfg(feature = "drag-out-system")]
pub(super) fn type_names(mime: &str, decodes: bool) -> Vec<&'static str> {
    match mime {
        PNG if decodes => vec![PNG_TYPE, TIFF_TYPE],
        PNG => vec![PNG_TYPE],
        RGBA8 => vec![TIFF_TYPE],
        mime => byte_type_names(mime),
    }
}

/// What the pasteboard type `name` is set to by `part`, and the index of the flavor it comes from. `None` when the
/// part does not go under that type. Only that type's data is made.
pub(super) fn item<'a>(part: &'a Part<'_>, name: &str) -> Option<(usize, Item<'a>)> {
    match &part.content {
        Content::Bytes { mime, data } => {
            if !byte_type_names(mime).contains(&name) {
                return None;
            }
            let item = match *mime {
                TEXT | MATHML => Item::String(String::from_utf8_lossy(data)),
                // Some readers take `public.html` as Latin-1 unless the document declares its charset.
                HTML => Item::String(Cow::Owned(format!(
                    r#"<html><head><meta http-equiv="content-type" content="text/html; charset=utf-8"></head><body>{}</body></html>"#,
                    String::from_utf8_lossy(data)
                ))),
                _ => Item::Data(Cow::Borrowed(*data)),
            };
            Some((part.index, item))
        }
        Content::Picture(Picture { pixels, png }) => match name {
            PNG_TYPE => png.map(|(index, png)| (index, Item::Data(Cow::Borrowed(png)))),
            TIFF_TYPE => pixels.as_ref().and_then(|(index, pixels)| Some((*index, Item::Data(Cow::Owned(tiff(pixels)?))))),
            _ => None,
        },
        Content::Files(_) => None,
    }
}

/// `pixels` as an uncompressed TIFF with straight alpha, at 72 pixels per inch. `None` for an image that isn't
/// whole or is too large for a TIFF.
pub(super) fn tiff(pixels: &ClipboardImage) -> Option<Vec<u8>> {
    use craft_tiff::writer::{IfdBuilder, ImageData, TiffWriter};
    use craft_tiff::{ByteOrder, Value, tags};
    // Photometric RGB, one strip, chunky samples, and the fourth sample as unassociated alpha.
    const RGB: u16 = 2;
    const UNASSOCIATED_ALPHA: u16 = 2;
    const INCH: u16 = 2;
    if !pixels.is_whole() {
        return None;
    }
    let mut ifd = IfdBuilder::new();
    ifd.set(tags::IMAGE_WIDTH, Value::Long(vec![pixels.width]))
        .set(tags::IMAGE_LENGTH, Value::Long(vec![pixels.height]))
        .set(tags::BITS_PER_SAMPLE, Value::Short(vec![8; 4]))
        .set(tags::COMPRESSION, Value::Short(vec![1]))
        .set(tags::PHOTOMETRIC, Value::Short(vec![RGB]))
        .set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![4]))
        .set(tags::X_RESOLUTION, Value::Rational(vec![(72, 1)]))
        .set(tags::Y_RESOLUTION, Value::Rational(vec![(72, 1)]))
        .set(tags::PLANAR_CONFIGURATION, Value::Short(vec![1]))
        .set(tags::RESOLUTION_UNIT, Value::Short(vec![INCH]))
        .set(tags::EXTRA_SAMPLES, Value::Short(vec![UNASSOCIATED_ALPHA]))
        .set_image(ImageData::Strips { rows_per_strip: pixels.height, strips: vec![pixels.rgba.clone()] });
    TiffWriter::new(ByteOrder::Little, false).write(&[ifd]).ok()
}

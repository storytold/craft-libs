//! The Windows clipboard formats each part of a write goes under, with their bytes. Plain numbers, names and bytes,
//! so the mapping is tested on every platform.

use std::borrow::Cow;

use super::{Content, Picture, wrap_cf_html};
use crate::clipboard::dib::{CF_DIB, CF_DIBV5, dibv5, opaque_bmp, png as encode_png};
use crate::clipboard::types::{HTML, MATHML, RTF, SVG, TEXT};

/// `CF_UNICODETEXT`'s format number.
pub(super) const CF_UNICODETEXT: u32 = 13;
/// RTF's registered format.
pub(super) const RTF_FORMAT: &str = "Rich Text Format";
/// HTML's registered format (CF_HTML).
pub(super) const HTML_FORMAT: &str = "HTML Format";
/// The encoded picture's registered format.
pub(super) const PNG_FORMAT: &str = "PNG";
/// SVG markup's registered format, named by its MIME type as browsers and drawing programs name it.
pub(super) const SVG_FORMAT: &str = SVG;
/// The clipboard format names for MathML that Windows programs read (W3C MathML 3 §6.2.4; Office
/// reads and writes both).
pub(super) const MATHML_FORMATS: [&str; 2] = ["MathML", "MathML Presentation"];

/// A clipboard format: a standard one by its number, or a registered one by its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format<'a> {
    Standard(u32),
    Registered(&'a str),
}

/// UTF-16LE text with its terminating NUL, as Windows text formats hold it.
fn utf16(text: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(text).encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

/// The formats one part of a write goes under, in the order they are set, each with its bytes. A PDF has no
/// standard Windows format, and copied files are written by arboard (`CF_HDROP`), so both give none. A bitmap's
/// `PNG` is the caller's, else its pixels encoded; its pixels also go as `CF_DIBV5` and, over white, as `CF_DIB`,
/// for apps that read a bitmap's alpha as black.
pub(super) fn formats<'a>(content: &'a Content<'_>) -> Vec<(Format<'a>, Cow<'a, [u8]>)> {
    match content {
        Content::Bytes { mime, data } => match *mime {
            TEXT => vec![(Format::Standard(CF_UNICODETEXT), Cow::Owned(utf16(data)))],
            HTML => vec![(Format::Registered(HTML_FORMAT), Cow::Owned(wrap_cf_html(&String::from_utf8_lossy(data))))],
            // NUL-terminated, as is usual.
            RTF => vec![(Format::Registered(RTF_FORMAT), Cow::Owned(data.iter().copied().chain(std::iter::once(0)).collect()))],
            MATHML => {
                let bytes = utf16(data);
                MATHML_FORMATS.into_iter().map(|name| (Format::Registered(name), Cow::Owned(bytes.clone()))).collect()
            }
            SVG => vec![(Format::Registered(SVG_FORMAT), Cow::Borrowed(*data))],
            _ => Vec::new(),
        },
        Content::Picture(Picture { pixels, png: given }) => {
            let png = given.map(Cow::Borrowed).or_else(|| pixels.as_ref().and_then(encode_png).map(Cow::Owned));
            let dibv5 = pixels.as_ref().and_then(dibv5);
            // The BMP file without its 14-byte file header is the DIB.
            let opaque = pixels.as_ref().and_then(opaque_bmp).and_then(|bmp| bmp.get(14..).map(<[u8]>::to_vec));
            [
                png.map(|png| (Format::Registered(PNG_FORMAT), png)),
                dibv5.map(|dib| (Format::Standard(CF_DIBV5), Cow::Owned(dib))),
                opaque.map(|dib| (Format::Standard(CF_DIB), Cow::Owned(dib))),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        Content::Files(_) => Vec::new(),
    }
}

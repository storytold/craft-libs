//! The Windows clipboard formats each part of a write goes under, with their bytes. Plain numbers, names and bytes,
//! so the mapping is tested on every platform.

use std::borrow::Cow;
use std::path::PathBuf;

use super::{Content, Part, Plan, wrap_cf_html};
use crate::clipboard::dib::{CF_DIB, CF_DIBV5, dibv5, opaque_bmp, png as encode_png};
use crate::clipboard::types::{ClipFormat, EMF, HTML, MATHML, PDF, RTF, SVG, TEXT, app_type_name, is_app_type};

/// `CF_UNICODETEXT`'s format number.
pub(super) const CF_UNICODETEXT: u32 = 13;
/// `CF_HDROP`'s format number: a file list.
pub(super) const CF_HDROP: u32 = 15;
/// RTF's registered format.
pub(super) const RTF_FORMAT: &str = "Rich Text Format";
/// HTML's registered format (CF_HTML).
pub(super) const HTML_FORMAT: &str = "HTML Format";
/// The encoded picture's registered format.
pub(super) const PNG_FORMAT: &str = "PNG";
/// SVG markup's registered format, named by its MIME type as browsers and drawing programs name it.
pub(super) const SVG_FORMAT: &str = SVG;
/// The registered formats PDF goes under, the one Adobe apps read first: its name, then its MIME type.
pub(super) const PDF_FORMATS: [&str; 2] = ["Portable Document Format", PDF];
/// The clipboard format names for MathML that Windows programs read (W3C MathML 3 §6.2.4; Office
/// reads and writes both).
pub(super) const MATHML_FORMATS: [&str; 2] = ["MathML", "MathML Presentation"];

/// The registered format an app type goes under: the registered [`ClipFormat`]'s `windows` name, else the MIME type.
pub(super) fn app_format(mime: &str) -> &str {
    app_type_name(mime, |format| format.windows)
}

/// The app type a registered format name is read as: the MIME type of the registered [`ClipFormat`] of that name.
/// An unregistered app type's name is its MIME type already.
pub(super) fn app_mime(name: &str) -> Option<&'static str> {
    ClipFormat::of_windows(name).map(|format| format.mime)
}

/// A clipboard format: a standard one by its number, or a registered one by its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format<'a> {
    Standard(u32),
    Registered(&'a str),
    /// An enhanced metafile (`CF_ENHMETAFILE`), which the clipboard holds as a handle made from the EMF file's bytes.
    EnhMetafile,
}

/// UTF-16LE text with its terminating NUL, as Windows text formats hold it.
fn utf16(text: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(text).encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

/// A file list as `CF_HDROP` holds it: a `DROPFILES` header (the offset of the names, a drop point, the point's
/// client-area flag, and the flag for UTF-16 names), then every path in UTF-16 with backslashes, each ended by a NUL,
/// and one more NUL.
fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut names: Vec<u16> = Vec::new();
    for path in paths {
        names.extend(path.to_string_lossy().replace('/', "\\").encode_utf16());
        names.push(0);
    }
    names.push(0);
    let header = [super::DROPFILES_SIZE as u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes);
    header.chain(names.into_iter().flat_map(u16::to_le_bytes)).collect()
}

/// The formats of every part of a write, in the caller's order of the flavours they come from: a bitmap's formats can
/// come from different flavours, and an app that takes the first format it knows must find the preferred one first.
pub(super) fn plan_formats<'a>(plan: &'a Plan<'_>) -> Vec<(usize, Format<'a>, Cow<'a, [u8]>)> {
    let mut all: Vec<_> = plan.parts.iter().flat_map(formats).collect();
    all.sort_by_key(|&(index, ..)| index);
    all
}

/// The formats one part of a write goes under, in the order they are set, each with its bytes and the index of the
/// flavour they come from. A bitmap's `PNG` is the caller's
/// when it is the bitmap's PNG ([`given_png`](super::Picture::given_png)), else its pixels encoded; its pixels also
/// go as `CF_DIBV5` and, over white, as `CF_DIB`, for apps that read a bitmap's alpha as black.
pub(super) fn formats<'a>(part: &'a Part<'_>) -> Vec<(usize, Format<'a>, Cow<'a, [u8]>)> {
    let index = part.index;
    match &part.content {
        Content::Bytes { mime, data } => match *mime {
            TEXT => vec![(index, Format::Standard(CF_UNICODETEXT), Cow::Owned(utf16(data)))],
            HTML => vec![(index, Format::Registered(HTML_FORMAT), Cow::Owned(wrap_cf_html(&String::from_utf8_lossy(data))))],
            // NUL-terminated, as is usual.
            RTF => vec![(index, Format::Registered(RTF_FORMAT), Cow::Owned(data.iter().copied().chain(std::iter::once(0)).collect()))],
            MATHML => {
                let bytes = utf16(data);
                MATHML_FORMATS.into_iter().map(|name| (index, Format::Registered(name), Cow::Owned(bytes.clone()))).collect()
            }
            SVG => vec![(index, Format::Registered(SVG_FORMAT), Cow::Borrowed(*data))],
            PDF => PDF_FORMATS.into_iter().map(|name| (index, Format::Registered(name), Cow::Borrowed(*data))).collect(),
            EMF => vec![(index, Format::EnhMetafile, Cow::Borrowed(*data))],
            mime if is_app_type(mime) => vec![(index, Format::Registered(app_format(mime)), Cow::Borrowed(*data))],
            _ => Vec::new(),
        },
        Content::Picture(picture) => {
            let png = match picture.given_png() {
                Some((index, png)) => Some((index, Cow::Borrowed(png))),
                None => picture.pixels.as_ref().and_then(|(index, pixels)| Some((*index, Cow::Owned(encode_png(pixels)?)))),
            };
            let dibs = picture.pixels.iter().flat_map(|(index, pixels)| {
                // The BMP file without its 14-byte file header is the DIB.
                let opaque = opaque_bmp(pixels).and_then(|bmp| bmp.get(14..).map(<[u8]>::to_vec));
                [
                    dibv5(pixels).map(|dib| (*index, Format::Standard(CF_DIBV5), Cow::Owned(dib))),
                    opaque.map(|dib| (*index, Format::Standard(CF_DIB), Cow::Owned(dib))),
                ]
            });
            png.map(|(index, png)| (index, Format::Registered(PNG_FORMAT), png)).into_iter().chain(dibs.flatten()).collect()
        }
        Content::Files(paths) => vec![(index, Format::Standard(CF_HDROP), Cow::Owned(drop_files(paths)))],
    }
}

//! What a clipboard write or a drag offers: the parts made of the caller's flavors, before a platform maps them to its
//! own names and bytes. No system crates.

use std::path::PathBuf;

use super::backend::Decode;
use super::convert::{parse_uri_list, rgba8_image};
use super::types::{ClipboardImage, EMF, Flavor, HTML, MATHML, PDF, PNG, RGBA8, RTF, SVG, TEXT, URI_LIST, is_app_type};

/// The flavours a write carries as the caller's own bytes, under each platform's names for them.
const BYTE_TYPES: [&str; 7] = [TEXT, HTML, RTF, MATHML, SVG, PDF, EMF];

/// What one part of a write holds.
pub(super) enum Content<'a> {
    /// The bytes of one of [`BYTE_TYPES`] or of an app type, as the caller gave them.
    Bytes { mime: &'a str, data: &'a [u8] },
    /// The bitmap.
    Picture(Picture<'a>),
    /// Copied files: the local paths of the first file list that names any.
    Files(Vec<PathBuf>),
}

/// The bitmap a write offers: its pixels, for the formats made from pixels, and the caller's PNG as it is, each with
/// the index of the flavour it comes from. At least one of the two is there.
pub(super) struct Picture<'a> {
    pub(super) pixels: Option<(usize, ClipboardImage)>,
    pub(super) png: Option<(usize, &'a [u8])>,
}

impl<'a> Picture<'a> {
    /// The caller's PNG and its index when it is the bitmap's PNG: when it comes no later than the pixels (pixels
    /// decoded from it have its index). Otherwise a platform with one PNG type makes it from the pixels.
    #[cfg(any(not(target_os = "macos"), all(test, feature = "clipboard-system")))]
    pub(super) fn given_png(&self) -> Option<(usize, &'a [u8])> {
        self.png.filter(|&(index, _)| self.pixels.as_ref().is_none_or(|&(pixels, _)| index <= pixels))
    }
}

/// The paths that name an existing file or directory, made absolute, in their order. A path to nothing would leave
/// the clipboard pointing at nothing, so it is not offered. A path is kept as the caller gave it, not resolved, so a
/// copied symbolic link pastes as the link (X11 resolves the paths it serves itself, as it always has), and Windows
/// keeps its ordinary `C:\` form, which `canonicalize` replaces with a `\\?\` one that `CF_HDROP` readers don't take.
fn existing_files(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.iter().filter(|path| path.exists()).filter_map(|path| std::path::absolute(path).ok()).collect()
}

/// One part of a write, with the index in the caller's flavours of the first flavour it comes from.
pub(super) struct Part<'a> {
    pub(super) index: usize,
    pub(super) content: Content<'a>,
}

/// What a write puts on the clipboard: a part for the first flavour of each type the platforms carry (app types
/// among them, matched in any letter case), in the caller's order (the first is the one the caller prefers). The bitmap is one part, made of the first PNG and the first
/// pixels (an [`RGBA8`] flavour, or a PNG the app's decoder reads), at the place of the first of the two; each
/// platform format made from it counts as written from the flavour of its own source. Only
/// `file:` URIs of existing files become files; a list that names none is left out, as is a flavour of any other type or with no bytes
/// (empty text excepted).
///
/// Each platform maps every part to its own names and bytes in one place: `pasteboard::items` (macOS),
/// `win_formats::formats` (Windows) and `unix::offer_part` (Wayland and X11).
pub(super) struct Plan<'a> {
    pub(super) parts: Vec<Part<'a>>,
}

/// Reads a PNG's pixels for a [`Plan`]. `None` when it can't.
pub(super) type ReadPng<'a> = dyn Fn(&[u8]) -> Option<ClipboardImage> + 'a;

impl<'a> Plan<'a> {
    /// The plan of `flavors`, with the app's PNG decoder.
    pub(super) fn new(flavors: impl IntoIterator<Item = &'a Flavor> + Clone, decode: Option<&Decode>) -> Self {
        Self::with_reader(flavors, decode.map(|decode| decode as &ReadPng<'_>))
    }

    /// The plan of `flavors`, with `decode` to read a PNG.
    pub(super) fn with_reader(flavors: impl IntoIterator<Item = &'a Flavor> + Clone, decode: Option<&ReadPng<'_>>) -> Self {
        // A flavour with no bytes is not offered (a clipboard can't hold an empty block); empty text is, as the copy of
        // nothing.
        let offered = || flavors.clone().into_iter().enumerate().filter(|(_, flavor)| !flavor.data.is_empty() || flavor.mime == TEXT);
        let mut parts: Vec<Part<'a>> = Vec::new();
        for (index, flavor) in offered() {
            let mime = &*flavor.mime;
            if (BYTE_TYPES.contains(&mime) || is_app_type(mime))
                && !parts.iter().any(|part| matches!(part.content, Content::Bytes { mime: held, .. } if held.eq_ignore_ascii_case(mime)))
            {
                parts.push(Part { index, content: Content::Bytes { mime, data: &flavor.data } });
            }
        }
        let mut png = offered().find(|(_, flavor)| flavor.mime == PNG).map(|(index, flavor)| (index, flavor.data.as_slice()));
        let mut png_rejected = false;
        let pixels = offered().find_map(|(index, flavor)| {
            let pixels = match &*flavor.mime {
                RGBA8 => rgba8_image(&flavor.data),
                PNG => {
                    let decoded = decode.and_then(|decode| decode(&flavor.data)).filter(ClipboardImage::is_whole);
                    png_rejected |= decode.is_some() && decoded.is_none() && png.is_some_and(|(png, _)| png == index);
                    decoded
                }
                _ => None,
            }?;
            pixels.is_whole().then_some((index, pixels))
        });
        // A PNG the app's decoder can't read is not a usable bitmap, so the bitmap is made of the pixels alone.
        if png_rejected {
            png = None;
        }
        if let Some(index) = png.map(|(index, _)| index).into_iter().chain(pixels.as_ref().map(|&(index, _)| index)).min() {
            parts.push(Part { index, content: Content::Picture(Picture { pixels, png }) });
        }
        let files = offered().find_map(|(index, flavor)| {
            let paths = (flavor.mime == URI_LIST).then(|| existing_files(parse_uri_list(&flavor.data, usize::MAX)))?;
            (!paths.is_empty()).then_some(Part { index, content: Content::Files(paths) })
        });
        parts.extend(files);
        parts.sort_by_key(|part| part.index);
        Self { parts }
    }

    /// The copied files and the index of their flavour.
    #[cfg(any(target_os = "macos", all(test, feature = "drag-out-system")))]
    pub(super) fn files(&self) -> Option<(usize, &[PathBuf])> {
        self.parts.iter().find_map(|part| match &part.content {
            Content::Files(paths) => Some((part.index, paths.as_slice())),
            _ => None,
        })
    }

    /// Whether the write holds a bitmap.
    #[cfg(all(unix, not(target_os = "macos")))]
    pub(super) fn has_picture(&self) -> bool {
        self.parts.iter().any(|part| matches!(part.content, Content::Picture(_)))
    }
}

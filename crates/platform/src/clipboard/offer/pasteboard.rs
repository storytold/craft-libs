//! The macOS pasteboard types and the MIME type each is read as. Plain names, so the mapping is
//! tested on every platform.

use crate::clipboard::types::{EPS, HTML, MATHML, PDF, PNG, RTF, SVG, TEXT, URI_LIST};

/// RTF's pasteboard type (`NSPasteboardTypeRTF`, whose extern static needs `unsafe` to read,
/// which this crate forbids). The other standard types are named the same way.
pub(super) const RTF_TYPE: &str = "public.rtf";
/// SVG's pasteboard type (the `public.svg-image` uniform type).
pub(super) const SVG_TYPE: &str = "public.svg-image";
/// PDF's pasteboard type (`NSPasteboardTypePDF`).
pub(super) const PDF_TYPE: &str = "com.adobe.pdf";
/// PNG's pasteboard type (`NSPasteboardTypePNG`).
pub(super) const PNG_TYPE: &str = "public.png";
/// EPS's pasteboard type (the `com.adobe.encapsulated-postscript` uniform type). Read only.
pub(super) const EPS_TYPE: &str = "com.adobe.encapsulated-postscript";
/// The MathML types (W3C MathML 3 §6.2.4): presentation markup, and the generic type for
/// readers that only know that one.
pub(super) const MATHML_TYPES: [&str; 2] = ["public.mathml.presentation", "public.mathml"];

/// The pasteboard type the bytes of `mime` ([`SVG`], [`PDF`], [`PNG`], [`EPS`]) go under.
pub(super) fn pasteboard_type(mime: &str) -> Option<&'static str> {
    match mime {
        SVG => Some(SVG_TYPE),
        PDF => Some(PDF_TYPE),
        PNG => Some(PNG_TYPE),
        EPS => Some(EPS_TYPE),
        _ => None,
    }
}

/// The MIME type a pasteboard type is read as, for `formats`; `None` for types nothing reads.
pub(super) fn mime(name: &str) -> Option<&'static str> {
    match name {
        "public.utf8-plain-text" => Some(TEXT),
        "public.html" => Some(HTML),
        PNG_TYPE | "public.tiff" => Some(PNG),
        SVG_TYPE => Some(SVG),
        PDF_TYPE => Some(PDF),
        EPS_TYPE => Some(EPS),
        "public.file-url" => Some(URI_LIST),
        RTF_TYPE => Some(RTF),
        name if MATHML_TYPES.contains(&name) => Some(MATHML),
        _ => None,
    }
}

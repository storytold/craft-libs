//! Bounded file kind detection and extension resolution shared by Craft applications.
//!
//! This crate identifies a format; it does not parse, validate, or decode the file.
//! Callers remain responsible for choosing which identified formats their product supports.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

/// A supported file family, independent of the application model that consumes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Eps,
    PostScript,
    Illustrator,
    Dxf,
    Svg,
    /// Gzip-compressed SVG. Kept distinct so writers do not place plain SVG under `.svgz`.
    Svgz,
    Png,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
    WebP,
    Heif,
    Tga,
    Ico,
    Pnm,
    Pcx,
    Xpm,
    Dds,
    Qoi,
    OpenExr,
    Hdr,
    Avif,
    Fits,
    Dpx,
    Jxl,
    Cineon,
    Dicom,
    Iff,
    /// JPEG-LS (ITU-T T.87). Its files start with the same `FF D8 FF` bytes as JPEG files.
    JpegLs,
    Ase,
    Psd,
    Affinity,
    Ora,
    Kra,
    Xcf,
    Pdn,
    Raw,
    Pcraft,
    Idml,
    DesignCraft,
    /// Legacy DesignCraft documents serialized as one JSON object.
    DesignCraftJson,
    Indd,
    Docx,
    /// Legacy OLE Compound File Word document; identified by its extension only.
    LegacyDoc,
    Rtf,
    Xlsx,
    TaggedText,
    Pptx,
    PlainText,
    Csv,
    Tsv,
    /// Legacy binary Excel workbooks, identified by extension only.
    LegacyExcel,
    Gcode,
    Studio,
    StencilCraft,
}

/// Availability of one operation in the current client's shared-format build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// The shared reader or writer is included in this build.
    Available,
    /// This format is known, but the corresponding shared operation is not implemented.
    Unsupported,
    /// The operation exists behind a Cargo feature that this client did not enable.
    BuildDisabled,
}

/// Shared reader/writer capability and sequence behavior for a known format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub read: Availability,
    pub write: Availability,
    /// Input may contain multiple frames/pages that the shared reader can expose individually.
    pub multiple_frames: bool,
    /// This format can be opened as an ordered sequence of files by an application adapter.
    pub file_sequence: bool,
}

const fn capability(feature: bool, read: bool, write: bool, multiple_frames: bool, file_sequence: bool) -> Capabilities {
    Capabilities { read: availability(feature, read), write: availability(feature, write), multiple_frames, file_sequence }
}

const fn availability(feature: bool, supported: bool) -> Availability {
    if !supported {
        Availability::Unsupported
    } else if feature {
        Availability::Available
    } else {
        Availability::BuildDisabled
    }
}

impl Format {
    /// Every known format, including formats whose reader or writer is not enabled in this build.
    pub const ALL: [Format; 57] = [
        Self::Pdf,
        Self::Eps,
        Self::PostScript,
        Self::Illustrator,
        Self::Dxf,
        Self::Svg,
        Self::Svgz,
        Self::Png,
        Self::Jpeg,
        Self::Bmp,
        Self::Gif,
        Self::Tiff,
        Self::WebP,
        Self::Heif,
        Self::Tga,
        Self::Ico,
        Self::Pnm,
        Self::Pcx,
        Self::Xpm,
        Self::Dds,
        Self::Qoi,
        Self::OpenExr,
        Self::Hdr,
        Self::Avif,
        Self::Fits,
        Self::Dpx,
        Self::Jxl,
        Self::Cineon,
        Self::Dicom,
        Self::Iff,
        Self::JpegLs,
        Self::Ase,
        Self::Psd,
        Self::Affinity,
        Self::Ora,
        Self::Kra,
        Self::Xcf,
        Self::Pdn,
        Self::Raw,
        Self::Pcraft,
        Self::Idml,
        Self::DesignCraft,
        Self::DesignCraftJson,
        Self::Indd,
        Self::Docx,
        Self::LegacyDoc,
        Self::Rtf,
        Self::Xlsx,
        Self::TaggedText,
        Self::Pptx,
        Self::PlainText,
        Self::Csv,
        Self::Tsv,
        Self::LegacyExcel,
        Self::Studio,
        Self::StencilCraft,
        Self::Gcode,
    ];

    /// Known extensions in lowercase form, in preferred-output order.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Pdf => &["pdf"],
            Self::Eps => &["eps"],
            Self::PostScript => &["ps"],
            Self::Illustrator => &["ai"],
            Self::Dxf => &["dxf"],
            Self::Svg => &["svg"],
            Self::Svgz => &["svgz"],
            Self::Png => &["png", "apng"],
            Self::Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
            Self::Bmp => &["bmp", "dib"],
            Self::Gif => &["gif"],
            Self::Tiff => &["tif", "tiff"],
            Self::WebP => &["webp"],
            Self::Heif => &["heic", "heif", "hif"],
            Self::Tga => &["tga", "icb", "vda", "vst"],
            Self::Ico => &["ico"],
            Self::Pnm => &["pnm", "pbm", "pgm", "ppm", "pam", "pfm"],
            Self::Pcx => &["pcx"],
            Self::Xpm => &["xpm"],
            Self::Dds => &["dds"],
            Self::Qoi => &["qoi"],
            Self::OpenExr => &["exr"],
            Self::Hdr => &["hdr"],
            Self::Avif => &["avif"],
            Self::Fits => &["fits", "fit", "fts"],
            Self::Dpx => &["dpx"],
            Self::Jxl => &["jxl"],
            Self::Cineon => &["cin"],
            Self::Dicom => &["dcm", "dicom", "dc3"],
            Self::Iff => &["iff", "lbm", "ilbm"],
            Self::JpegLs => &["jls"],
            Self::Ase => &["ase"],
            Self::Psd => &["psd", "psb", "psdt"],
            Self::Affinity => &["afdesign", "afphoto", "afpub", "af"],
            Self::Ora => &["ora"],
            Self::Kra => &["kra"],
            Self::Xcf => &["xcf"],
            Self::Pdn => &["pdn"],
            Self::Raw => &[
                "dng", "3fr", "ari", "arw", "bay", "cap", "cr2", "cr3", "dcs", "dcr", "drf", "eip", "erf", "fff", "gpr", "iiq", "k25", "kdc", "mdc",
                "mef", "mos", "mrw", "nef", "nrw", "obm", "orf", "pef", "ptx", "pxn", "r3d", "raf", "raw", "rwl", "rw2", "rwz", "sr2", "srf", "sti",
                "x3f",
            ],
            Self::Pcraft => &["pcraft"],
            Self::Idml => &["idml"],
            Self::DesignCraft => &["designcraft", "dcdoc"],
            Self::DesignCraftJson => &[],
            Self::Indd => &["indd", "indt"],
            Self::Docx => &["docx"],
            Self::LegacyDoc => &["doc"],
            Self::Rtf => &["rtf"],
            Self::Xlsx => &["xlsx"],
            Self::TaggedText => &[],
            Self::Pptx => &["pptx"],
            Self::PlainText => &["txt", "text", "md"],
            Self::Csv => &["csv"],
            Self::Tsv => &["tsv", "tab"],
            Self::LegacyExcel => &["xls", "xlsm"],
            Self::Studio => &["studio", "studio3"],
            Self::StencilCraft => &["stencilcraft"],
            Self::Gcode => &["gcode", "nc"],
        }
    }

    /// Preferred extension for creating a new file of this type, if one is defined.
    pub fn preferred_extension(self) -> Option<&'static str> {
        self.extensions().first().copied()
    }

    /// Registered MIME type, where the format has a stable MIME registration.
    pub fn mime_type(self) -> Option<&'static str> {
        Some(match self {
            Self::Pdf => "application/pdf",
            Self::Eps => "application/postscript",
            Self::PostScript => "application/postscript",
            Self::Illustrator => "application/illustrator",
            Self::Dxf => "image/vnd.dxf",
            Self::Svg | Self::Svgz => "image/svg+xml",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Bmp => "image/bmp",
            Self::Gif => "image/gif",
            Self::Tiff => "image/tiff",
            Self::WebP => "image/webp",
            Self::Heif => "image/heif",
            Self::Tga => "image/x-tga",
            Self::Ico => "image/vnd.microsoft.icon",
            Self::Pnm => "image/x-portable-anymap",
            Self::Pcx => "image/vnd.zbrush.pcx",
            Self::Xpm => "image/x-xpixmap",
            Self::Dds => "image/vnd-ms.dds",
            Self::Qoi => "image/qoi",
            Self::OpenExr => "image/x-exr",
            Self::Hdr => "image/vnd.radiance",
            Self::Avif => "image/avif",
            Self::Fits => "image/fits",
            Self::Dpx => "image/dpx",
            Self::Jxl => "image/jxl",
            Self::Cineon => "image/x-cineon",
            Self::Dicom => "application/dicom",
            Self::Iff => "image/ilbm",
            Self::JpegLs => "image/jls",
            Self::Ase => "application/x-adobe-swatch-exchange",
            Self::Psd => "image/vnd.adobe.photoshop",
            Self::Affinity => "application/x-affinity",
            Self::Ora => "image/openraster",
            Self::Kra => "application/x-krita",
            Self::Xcf => "image/x-xcf",
            Self::Pdn => "application/x-paint.net",
            Self::Raw => "image/x-camera-raw",
            Self::Pcraft => "application/vnd.photocraft+zip",
            Self::Idml => "application/vnd.adobe.indesign-idml-package",
            Self::DesignCraft => "application/vnd.designcraft+zip",
            Self::DesignCraftJson => "application/json",
            Self::Indd => "application/x-indesign",
            Self::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Self::LegacyDoc => "application/msword",
            Self::Rtf => "application/rtf",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::TaggedText => "text/plain",
            Self::Pptx => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            Self::PlainText => "text/plain",
            Self::Csv => "text/csv",
            Self::Tsv => "text/tab-separated-values",
            Self::LegacyExcel => "application/vnd.ms-excel",
            Self::Studio => "application/x-silhouette-studio",
            Self::StencilCraft => "application/vnd.stencilcraft+json",
            Self::Gcode => "text/x.gcode",
        })
    }

    /// The corresponding flat-raster codec, when this format is handled by `craft-image-codecs`.
    #[cfg(feature = "raster-codecs")]
    pub fn raster_codec(self) -> Option<craft_image_codecs::Format> {
        use craft_image_codecs::Format as Codec;
        Some(match self {
            Self::Png => Codec::Png,
            Self::Jpeg => Codec::Jpeg,
            Self::Bmp => Codec::Bmp,
            Self::Gif => Codec::Gif,
            Self::Tiff => Codec::Tiff,
            Self::WebP => Codec::WebP,
            Self::Heif => Codec::Heif,
            Self::Tga => Codec::Tga,
            Self::Ico => Codec::Ico,
            Self::Pnm => Codec::Pnm,
            Self::Pcx => Codec::Pcx,
            Self::Xpm => Codec::Xpm,
            Self::Dds => Codec::Dds,
            Self::Qoi => Codec::Qoi,
            Self::OpenExr => Codec::OpenExr,
            Self::Hdr => Codec::Hdr,
            Self::Avif => Codec::Avif,
            Self::Fits => Codec::Fits,
            Self::Dpx => Codec::Dpx,
            Self::Jxl => Codec::Jxl,
            Self::Cineon => Codec::Cineon,
            Self::Dicom => Codec::Dicom,
            Self::Iff => Codec::Iff,
            Self::JpegLs => Codec::JpegLs,
            _ => return None,
        })
    }

    /// Operations exposed by this build's shared parser/codec features.
    pub fn capabilities(self) -> Capabilities {
        #[cfg(feature = "raster-codecs")]
        if let Some(format) = self.raster_codec() {
            let codec = format.caps();
            let read = if codec.read {
                Availability::Available
            } else if matches!(self, Self::Heif) && !cfg!(feature = "heif") {
                Availability::BuildDisabled
            } else {
                Availability::Unsupported
            };
            let write = if codec.write {
                Availability::Available
            } else if matches!(self, Self::Avif) && !cfg!(feature = "avif") {
                Availability::BuildDisabled
            } else {
                Availability::Unsupported
            };
            return Capabilities { read, write, multiple_frames: codec.animation, file_sequence: false };
        }
        let raster = cfg!(feature = "raster-codecs");
        match self {
            Self::Png | Self::Jpeg | Self::Bmp | Self::Gif | Self::Tiff | Self::WebP => {
                capability(raster, true, true, matches!(self, Self::Png | Self::Gif | Self::WebP), false)
            }
            Self::Heif => Capabilities {
                read: availability(cfg!(feature = "heif"), true),
                write: Availability::Unsupported,
                multiple_frames: true,
                file_sequence: false,
            },
            Self::Avif => Capabilities {
                read: Availability::Unsupported,
                write: availability(cfg!(feature = "avif"), true),
                multiple_frames: false,
                file_sequence: false,
            },
            Self::Jxl => capability(raster, false, true, false, false),
            Self::Pcx | Self::Xpm | Self::Dicom => capability(raster, true, false, false, false),
            Self::Tga
            | Self::Ico
            | Self::Pnm
            | Self::Dds
            | Self::Qoi
            | Self::OpenExr
            | Self::Hdr
            | Self::Fits
            | Self::Dpx
            | Self::Cineon
            | Self::Iff
            | Self::JpegLs => capability(raster, true, true, false, false),
            Self::Pdf => capability(cfg!(feature = "pdf"), true, true, false, false),
            Self::Eps | Self::PostScript | Self::Illustrator => capability(cfg!(feature = "pdf"), true, false, false, false),
            Self::Svg | Self::Svgz => capability(cfg!(feature = "svg"), true, false, false, false),
            Self::Dxf | Self::Gcode => capability(cfg!(feature = "plotter"), true, false, false, false),
            Self::Ora => capability(cfg!(feature = "ora"), true, true, false, false),
            Self::Kra => capability(cfg!(feature = "kra"), true, false, false, false),
            Self::Xcf => capability(cfg!(feature = "xcf"), true, false, false, false),
            Self::Pdn => capability(cfg!(feature = "pdn"), true, false, false, false),
            Self::Raw => capability(cfg!(feature = "raw"), true, false, true, true),
            Self::Psd => capability(cfg!(feature = "psd"), true, true, false, false),
            Self::Affinity => capability(cfg!(feature = "affinity"), true, false, false, false),
            Self::Pcraft => capability(cfg!(feature = "pcraft"), true, true, false, false),
            Self::Ase => capability(cfg!(feature = "ase"), true, true, false, false),
            Self::Studio => capability(cfg!(feature = "stencilcraft"), true, false, false, false),
            Self::Idml | Self::Indd => capability(cfg!(feature = "designcraft"), true, false, false, false),
            Self::DesignCraft | Self::DesignCraftJson => capability(cfg!(feature = "designcraft"), true, true, false, false),
            Self::StencilCraft => capability(cfg!(feature = "stencilcraft"), true, true, false, false),
            Self::Docx
            | Self::LegacyDoc
            | Self::Rtf
            | Self::Xlsx
            | Self::Pptx
            | Self::TaggedText
            | Self::PlainText
            | Self::Csv
            | Self::Tsv
            | Self::LegacyExcel => capability(cfg!(feature = "office"), true, true, false, false),
        }
    }
}

/// Resolve a name and file bytes to a format. Strong signatures take precedence over
/// extension hints, and those over a PDF header that comes after other bytes. Only
/// format-specific bounded probes and extension tables live here.
pub fn detect(name: &str, bytes: &[u8]) -> Option<Format> {
    // Container identifiers are stronger than generic ZIP signatures and filenames. The shared
    // readers own their bounded, format-specific directory/mimetype probes.
    #[cfg(feature = "pcraft")]
    if craft_pcraft_bundle::is_pcraft_zip(bytes) {
        return Some(Format::Pcraft);
    }
    #[cfg(feature = "ora")]
    if craft_ora::is_ora(bytes) {
        return Some(Format::Ora);
    }
    #[cfg(feature = "kra")]
    if craft_kra::is_kra(bytes) {
        return Some(Format::Kra);
    }
    if craft_idml::is_idml(bytes) {
        return Some(Format::Idml);
    }
    if craft_zip::stored_mimetype(bytes) == Some(b"application/vnd.designcraft+zip") || designcraft_zip_has_document(bytes) {
        return Some(Format::DesignCraft);
    }
    if is_designcraft_json(bytes) {
        return Some(Format::DesignCraftJson);
    }
    if bytes.starts_with(&INDD_SIGNATURE) {
        return Some(Format::Indd);
    }
    if let Some(found) = craft_eps::sniff(bytes) {
        return Some(postscript_family(found));
    }
    if bytes.starts_with(b"8BPS") {
        return Some(Format::Psd);
    }
    if bytes.starts_with(b"ASEF") {
        return Some(Format::Ase);
    }
    if bytes.starts_with(b"PDN3") {
        return Some(Format::Pdn);
    }
    // OpenEXR's four-byte magic is its canonical signature (v2, section 2.1.1). Keep it in
    // the shared registry so file-handle importers can route without relying on a filename.
    if bytes.starts_with(&[0x76, 0x2f, 0x31, 0x01]) {
        return Some(Format::OpenExr);
    }
    if bytes.starts_with(b"gimp xcf ") || gzipped_xcf(name, bytes) {
        return Some(Format::Xcf);
    }
    // Several camera formats use TIFF containers. Ask the shared RAW parser before the generic
    // raster signature so TIFF-based RAW files reach the RAW adapter, while ordinary TIFF files
    // retain the raster classification.
    #[cfg(feature = "raw")]
    if craft_raw::probe(bytes).is_some() {
        return Some(Format::Raw);
    }
    if bytes.starts_with(b"\0\xffKA") {
        return Some(Format::Affinity);
    }
    // The short `.af` alias is accepted only as an explicit Affinity filename. Treating it as
    // a generic image based on unrelated pixel bytes makes misspelled native documents appear
    // to open successfully as flat previews.
    if extension(name).is_some_and(|ext| ext.eq_ignore_ascii_case("af")) {
        return Some(Format::Affinity);
    }
    if let Some(raster) = raster_signature(name, bytes) {
        return Some(raster);
    }
    if bytes.starts_with(b"silhouette04;") || bytes.starts_with(b"silhouette05;") {
        return Some(Format::Studio);
    }
    let tagged = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    if tagged.starts_with(b"<ASCII-") || tagged.starts_with(b"<UNICODE-") || tagged.starts_with(b"<ANSI-") {
        return Some(Format::TaggedText);
    }
    if bytes.trim_ascii_start().starts_with(b"{\\rtf") {
        return Some(Format::Rtf);
    }
    if craft_svg::sniff::is_svgz(bytes)
        && let Ok(text) = craft_svg::svgz::text(bytes, 64 * 1024 * 1024)
        && craft_svg::sniff::is_svg(text.as_bytes())
    {
        return Some(Format::Svgz);
    }
    if craft_svg::sniff::is_svg(bytes) {
        return Some(Format::Svg);
    }
    if let Some(ext) = extension(name)
        && let Some(format) = from_extension(ext)
    {
        return Some(format);
    }
    let head = bytes.get(..4096).unwrap_or(bytes);
    if dxf_ascii_prefix(head) || head.starts_with(b"AutoCAD Binary DXF\r\n\x1a\0") {
        return Some(Format::Dxf);
    }
    // Last: a PDF header after other bytes is the weakest evidence here.
    craft_eps::sniff(bytes.get(pdf_offset(bytes)?..)?).map(postscript_family)
}

/// The format of an EPS, PostScript or PDF file: an Illustrator file is one of these too.
fn postscript_family(found: craft_eps::Sniffed) -> Format {
    match (found.kind, found.illustrator) {
        (_, true) => Format::Illustrator,
        (craft_eps::Kind::Pdf, _) => Format::Pdf,
        (craft_eps::Kind::Eps, _) => Format::Eps,
        (craft_eps::Kind::PostScript, _) => Format::PostScript,
    }
}

/// Bytes of a file's start in which [`pdf_offset`] looks for a PDF's `%PDF-` header. Readers
/// differ in how far they look: this is the detector's limit, and that of `craft-pdf`'s `cos`
/// reader.
pub const PDF_HEADER_WINDOW: usize = 1024;

/// Where the PDF starts in a PDF file, or in a PDF-based Illustrator file: 0, or further in when
/// a mail or download tool wrote a byte-order mark or lines of its own before the `%PDF-`
/// header. PDF readers open such a file, and count its offsets from the header or from the
/// file's start.
///
/// A header after other bytes counts only when it starts a line: the first `%PDF-` of the file,
/// whole within the first [`PDF_HEADER_WINDOW`] bytes, followed by a version (`1.7`), and right
/// after a line ending or after nothing but a byte-order mark, white space and NUL bytes. That
/// is narrower than what a PDF reader accepts once it is told the file is a PDF: text that
/// mentions the header mid-line is not a PDF file. `None` too for a file that starts as
/// PostScript, EPS, a ZIP or a tar, which can store a PDF first. Other signatures are not looked at:
/// [`detect`] says what a file is, and takes one for a PDF by a late header only when nothing
/// else, its name included, says more.
pub fn pdf_offset(bytes: &[u8]) -> Option<usize> {
    const HEADER: &[u8] = b"%PDF-";
    const BOM: &[u8] = b"\xef\xbb\xbf";
    if bytes.starts_with(HEADER) {
        return Some(0);
    }
    if bytes.starts_with(b"%!") || bytes.starts_with(&craft_eps::DOS_MAGIC) {
        return None;
    }
    // The first one, as `craft-pdf`'s `cos` reader takes it: a later one is not the file's header.
    let at = bytes.get(..PDF_HEADER_WINDOW).unwrap_or(bytes).windows(HEADER.len()).position(|w| w == HEADER)?;
    // An archive's first file can be a PDF with a line of its own before its header: a ZIP's
    // start and a tar's `ustar` before the header mean the header is that file's.
    if bytes.starts_with(b"PK\x03\x04") || (at >= 262 && bytes.get(257..262) == Some(b"ustar")) {
        return None;
    }
    let (before, rest) = bytes.split_at_checked(at)?;
    let version = matches!(rest.get(HEADER.len()..HEADER.len() + 3), Some([major, b'.', minor]) if major.is_ascii_digit() && minor.is_ascii_digit());
    let starts_line =
        matches!(before.last(), Some(b'\n' | b'\r')) || before.strip_prefix(BOM).unwrap_or(before).iter().all(|b| b.is_ascii_whitespace() || *b == 0);
    (version && starts_line).then_some(at)
}

#[cfg(test)]
mod tests;

/// DesignCraft's older ZIPs predate their leading `mimetype`; they are identified by the
/// `document.json` member. The directory is bounded before it is indexed and no entry is inflated.
fn designcraft_zip_has_document(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"PK") {
        return false;
    }
    craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: 100_000, max_total_bytes: 0 })
        .is_ok_and(|archive| archive.contains("document.json"))
}

/// Read only a bounded prefix, stopping as soon as the model's required top-level keys have
/// appeared. This distinguishes legacy DesignCraft JSON from arbitrary JSON without decoding the
/// document or walking its arrays and assets.
fn is_designcraft_json(bytes: &[u8]) -> bool {
    const LIMIT: usize = 1 << 20;
    const REQUIRED: u16 = (1 << 10) - 1;
    const KEYS: [&str; 10] = ["title", "settings", "spreads", "parents", "layers", "stories", "styles", "swatches", "sections", "next_id"];

    struct Probe;
    impl<'de> serde::de::Visitor<'de> for Probe {
        type Value = bool;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a DesignCraft document object")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut found = 0u16;
            while let Some(key) = map.next_key::<String>()? {
                if let Some(index) = KEYS.iter().position(|candidate| *candidate == key) {
                    found |= 1 << index;
                }
                map.next_value::<serde::de::IgnoredAny>()?;
                if found == REQUIRED {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }

    use serde::de::DeserializeSeed;
    struct Seed;
    impl<'de> DeserializeSeed<'de> for Seed {
        type Value = bool;
        fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_map(Probe)
        }
    }

    let prefix = bytes.get(..bytes.len().min(LIMIT)).unwrap_or(bytes);
    let mut deserializer = serde_json::Deserializer::from_slice(prefix);
    Seed.deserialize(&mut deserializer).unwrap_or(false)
}

/// Resolve a file extension to a family, case-insensitively.
pub fn from_extension(ext: &str) -> Option<Format> {
    let ext = ext.trim_start_matches('.');
    Format::ALL.into_iter().find(|format| format.extensions().iter().any(|candidate| candidate.eq_ignore_ascii_case(ext)))
}

const INDD_SIGNATURE: [u8; 16] = [0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7, 0xFE, 0x74, 0xB7, 0x1D];

fn extension(name: &str) -> Option<&str> {
    Some(name.rsplit(['/', '\\']).next()?.rsplit_once('.')?.1)
}

fn gzipped_xcf(name: &str, bytes: &[u8]) -> bool {
    let lower = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    bytes.starts_with(&[0x1f, 0x8b]) && (lower.ends_with(".xcf.gz") || lower.ends_with(".xcfgz"))
}

fn dxf_ascii_prefix(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines().map(str::trim);
    matches!((lines.next(), lines.next(), lines.next(), lines.next()), (Some("0"), Some("SECTION"), Some("2"), Some(section)) if matches!(section, "HEADER" | "CLASSES" | "TABLES" | "BLOCKS" | "ENTITIES" | "OBJECTS"))
}

fn raster_signature(name: &str, bytes: &[u8]) -> Option<Format> {
    let head = bytes.get(..16).unwrap_or(bytes);
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if head.starts_with(b"\xff\xd8\xff") {
        return Some(match jpeg_frame(bytes) {
            JpegFrame::Ls => Format::JpegLs,
            JpegFrame::Other => Format::Jpeg,
            JpegFrame::Unknown if extension(name).is_some_and(|ext| ext.eq_ignore_ascii_case("jls")) => Format::JpegLs,
            JpegFrame::Unknown => Format::Jpeg,
        });
    }
    if head.starts_with(b"BM") {
        return Some(Format::Bmp);
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(Format::Gif);
    }
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") || head.starts_with(b"II+\0") || head.starts_with(b"MM\0+") {
        return Some(Format::Tiff);
    }
    if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        return Some(Format::WebP);
    }
    // Reuse the codec's bounded ftyp brand probe rather than treating every ISO-BMFF
    // container as HEIF. In particular, AVIF takes precedence over generic HEIF brands.
    #[cfg(feature = "raster-codecs")]
    if head.get(4..8) == Some(b"ftyp") {
        match craft_image_codecs::detect(bytes) {
            Some(craft_image_codecs::Format::Avif) => return Some(Format::Avif),
            Some(craft_image_codecs::Format::Heif) => return Some(Format::Heif),
            _ => {}
        }
    }
    None
}

/// What the marker segments after a JPEG start-of-image marker lead to.
#[derive(Debug, PartialEq, Eq)]
enum JpegFrame {
    /// An SOF55 frame header (`FF F7`, ITU-T T.87): JPEG-LS.
    Ls,
    /// Another frame header, a scan header, an end-of-image marker, or a byte that is not a
    /// marker where one should be.
    Other,
    /// The bytes, or the probe's first 1 MiB, end before a frame or scan header.
    Unknown,
}

/// Walk the marker segments from the start-of-image marker to the first frame or scan header.
/// Only the first 1 MiB is read, and each step moves forward at least one byte. The walk follows
/// `jpeg_frame_from` in craft-image-codecs, which a build without the `raster-codecs` feature does
/// not link.
fn jpeg_frame(bytes: &[u8]) -> JpegFrame {
    const LIMIT: usize = 1 << 20;
    let bytes = bytes.get(..bytes.len().min(LIMIT)).unwrap_or(bytes);
    let mut pos = 2;
    loop {
        let (Some(&prefix), Some(&marker)) = (bytes.get(pos), bytes.get(pos + 1)) else {
            return if bytes.get(pos).is_none_or(|&prefix| prefix == 0xFF) { JpegFrame::Unknown } else { JpegFrame::Other };
        };
        if prefix != 0xFF {
            return JpegFrame::Other;
        }
        match marker {
            0xF7 => return JpegFrame::Ls,
            // `FF 00` is a stuffed zero, not a marker.
            0x00 | 0xDA | 0xD9 => return JpegFrame::Other,
            // A DRI segment (`FF DD`) may come before an SOF55 frame header, so it is skipped
            // by its length below.
            0xC0..=0xCF | 0xDB | 0xDC | 0xDE | 0xDF => return JpegFrame::Other,
            // A fill byte, or a marker without a length.
            0xFF => pos += 1,
            0x01 | 0xD0..=0xD7 => pos += 2,
            _ => {
                let Some(length) = bytes.get(pos + 2..pos + 4).map(|length| usize::from(u16::from_be_bytes([length[0], length[1]]))) else {
                    return JpegFrame::Unknown;
                };
                pos += 2 + length;
            }
        }
    }
}

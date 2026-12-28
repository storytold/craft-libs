//! The starting point for reading PDF files.

use crate::PdfData;
use crate::object::{Object, ObjectIdentifier};
use crate::page::Pages;
use crate::page::cached::CachedPages;
use crate::reader::Reader;
use crate::sync::Arc;
use crate::xref::{XRef, XRefError, cut_off_update_follows, fallback_controlled, root_xref_controlled};
use alloc::vec::Vec;

pub use crate::crypto::DecryptionError;
use crate::metadata::Metadata;

/// Immutable limits for decoding one PDF's streams.
///
/// These limits apply to ordinary stream expansion (Flate, LZW and RunLength), including
/// object and xref streams. Known-size image pixels and incremental page content keep their
/// separate budgets. In particular, a bare Flate page read through `Page::content_reader`
/// (also used by interpretation and rasterization) is decoded incrementally under its content
/// budget, not this ordinary materialization limit. `Page::page_stream` materializes that
/// same stream and does use this limit, so the two paths can produce different lengths.
/// These limits do not impose a total document memory or execution-time limit.
///
/// The image limits bound one image `XObject`, inline image or mask of known size: the bytes its
/// last Flate, LZW or RunLength filter or its JPEG 2000 decoder may produce, and the pixels the
/// interpreter decodes, whatever its filters. Their defaults are 1 GiB and 2^28 pixels. A
/// JPEG 2000 decoder may produce up to 64 MiB even when the byte limit is lower
/// ([`Self::with_max_decoded_image`]). A caller that can hold larger images raises the limits;
/// where pointers are narrower than 64 bits, a raise is clamped to the default.
///
/// A caller can also raise them for the images whose encoded data is long enough
/// ([`Self::with_decoded_image_raise`], [`Self::with_image_pixels_raise`]), so a short stream that
/// declares a huge size keeps the lower limit, however long the rest of the file is.
///
/// An inline image of a content stream has its document's limits without a raise, in the
/// interpreter and in `Page::operations` and `Page::typed_operations`. A content iterator that a
/// caller makes from bytes gives its inline images the default limits until its
/// `set_decode_limits` is called; the interpreter keeps limits set that way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    max_decoded_stream: usize,
    max_decoded_image: u64,
    max_image_pixels: u64,
    decoded_image_raise: Raise,
    image_pixels_raise: Raise,
}

/// How far the length of an image's encoded data raises one of its limits: `per_byte` for each
/// byte, up to `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Raise {
    per_byte: u64,
    max: u64,
}

impl Raise {
    const NONE: Self = Self { per_byte: 0, max: 0 };

    /// The limit of an image with `encoded_len` bytes of data whose limit is otherwise `limit`.
    fn apply(self, limit: u64, encoded_len: usize) -> u64 {
        let encoded_len = u64::try_from(encoded_len).unwrap_or(u64::MAX);
        limit.max(encoded_len.saturating_mul(self.per_byte).min(self.max))
    }
}

impl DecodeLimits {
    /// The existing limits: 256 MiB for an ordinary stream, 1 GiB and 2^28 pixels for an image.
    pub const DEFAULT: Self = Self {
        max_decoded_stream: crate::filter::MAX_DECODED_STREAM,
        max_decoded_image: crate::filter::MAX_DECODED_IMAGE,
        max_image_pixels: crate::filter::MAX_IMAGE_PIXELS,
        decoded_image_raise: Raise::NONE,
        image_pixels_raise: Raise::NONE,
    };

    /// Lower the maximum expanded bytes per ordinary stream. Requests above the existing
    /// 256 MiB ceiling are clamped; zero permits no ordinary materialized expansion.
    /// This does not lower the separate incremental page-content budget.
    pub const fn with_max_decoded_stream(self, max: usize) -> Self {
        Self { max_decoded_stream: if max < self.max_decoded_stream { max } else { self.max_decoded_stream }, ..self }
    }

    /// The maximum expanded bytes per ordinary stream.
    pub const fn max_decoded_stream(self) -> usize {
        self.max_decoded_stream
    }

    /// Set the most bytes the last Flate, LZW or RunLength filter of an image of known size may
    /// produce, lower or (with 64-bit pointers) higher than the 1 GiB default. The filter also
    /// stops at twice the image's own pixel bytes. A JPEG 2000 image that decodes to
    /// more than its limit is refused. Its limit is twice its pixel bytes, with a depth below 8
    /// counted as 8, when its dictionary has both a color space and a bit depth, and otherwise
    /// `max`; it is at most `max`, and never below 64 MiB. With 32-bit pointers the ordinary
    /// stream limit takes the place of `max` when either entry is missing, and the depth counts
    /// as it is.
    pub const fn with_max_decoded_image(self, max: u64) -> Self {
        Self { max_decoded_image: narrow_clamp(max, crate::filter::MAX_DECODED_IMAGE), ..self }
    }

    /// The most bytes the last Flate, LZW or RunLength filter of an image of known size may
    /// produce, before any raise for the length of the image's data ([`Self::for_image_data`]).
    /// [`Self::with_max_decoded_image`] says how it applies to a JPEG 2000 image.
    pub const fn max_decoded_image(self) -> u64 {
        self.max_decoded_image
    }

    /// Set the most pixels an image or mask may have for the interpreter to decode it, lower or
    /// (with 64-bit pointers) higher than the 2^28 default, up to 2^32. A larger image is
    /// skipped with an image decode warning.
    pub const fn with_max_image_pixels(self, max: u64) -> Self {
        Self { max_image_pixels: clamp_pixels(max), ..self }
    }

    /// The most pixels an image or mask may have for the interpreter to decode it, before any raise
    /// for the length of the image's data ([`Self::for_image_data`]).
    pub const fn max_image_pixels(self) -> u64 {
        self.max_image_pixels
    }

    /// Let an image go past [`Self::max_decoded_image`] when its own encoded data is long enough:
    /// to `per_byte` bytes for each byte of that data, and at most `max` bytes in all. The raise
    /// never lowers the limit, and a `per_byte` or `max` of 0 (the default) raises nothing.
    /// `max` is clamped as in [`Self::with_max_decoded_image`].
    pub const fn with_decoded_image_raise(self, per_byte: u64, max: u64) -> Self {
        Self { decoded_image_raise: Raise { per_byte, max: narrow_clamp(max, crate::filter::MAX_DECODED_IMAGE) }, ..self }
    }

    /// Let an image or mask go past [`Self::max_image_pixels`] when its own encoded data is long
    /// enough: to `per_byte` pixels for each byte of that data, and at most `max` pixels in all.
    /// The raise never lowers the limit, and a `per_byte` or `max` of 0 (the default) raises nothing.
    /// `max` is clamped as in [`Self::with_max_image_pixels`].
    pub const fn with_image_pixels_raise(self, per_byte: u64, max: u64) -> Self {
        Self { image_pixels_raise: Raise { per_byte, max: clamp_pixels(max) }, ..self }
    }

    /// The limits of one image whose encoded data is `encoded_len` bytes long, as it is stored in
    /// the file: [`Self::max_decoded_image`] and [`Self::max_image_pixels`] of the result include
    /// what that length raises them to, and the result has no raise of its own.
    #[must_use]
    pub fn for_image_data(self, encoded_len: usize) -> Self {
        Self {
            max_decoded_image: self.decoded_image_raise.apply(self.max_decoded_image, encoded_len),
            max_image_pixels: self.image_pixels_raise.apply(self.max_image_pixels, encoded_len),
            decoded_image_raise: Raise::NONE,
            image_pixels_raise: Raise::NONE,
            ..self
        }
    }
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The most pixels [`DecodeLimits::with_max_image_pixels`] sets: the sample and byte counts of
/// such an image (up to 32 components of 4 bytes) fit a 64-bit `usize`.
const MAX_RAISED_IMAGE_PIXELS: u64 = 1 << 32;

/// `max` pixels within what a caller may set on this target.
const fn clamp_pixels(max: u64) -> u64 {
    let max = if max > MAX_RAISED_IMAGE_PIXELS { MAX_RAISED_IMAGE_PIXELS } else { max };
    narrow_clamp(max, crate::filter::MAX_IMAGE_PIXELS)
}

/// `max`, or `default` when `max` is higher and pointers are narrower than 64 bits: the sizes
/// derived from a larger image overflow `usize` there.
const fn narrow_clamp(max: u64, default: u64) -> u64 {
    if usize::BITS < 64 && max > default { default } else { max }
}

/// A PDF file.
pub struct Pdf {
    xref: Arc<XRef>,
    header_version: PdfVersion,
    pages: CachedPages,
    data: PdfData,
    /// PdfCraft patch: (hayro-syntax (45)) see [`Pdf::rebuilt_unlinked_update`].
    rebuilt_unlinked_update: bool,
}

/// An error that occurred while loading a PDF file.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LoadPdfError {
    /// An error occurred while processing an encrypted document.
    Decryption(DecryptionError),
    /// The PDF was invalid or could not be parsed due to some other unknown reason.
    Invalid,
}

/// Failure of a cancellable open. Existing loading errors retain their original type.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CancellableLoadError {
    /// The caller requested cancellation while opening the document.
    Cancelled,
    /// The document could not be loaded.
    Load(LoadPdfError),
}

#[allow(clippy::len_without_is_empty)]
impl Pdf {
    /// Try to read the given PDF file.
    ///
    /// Returns `Err` if it was unable to read it.
    pub fn new(data: impl Into<PdfData>) -> Result<Self, LoadPdfError> {
        Self::new_with_password(data, "")
    }

    /// Try to read the given PDF file with a password.
    ///
    /// Returns `Err` if it was unable to read it or if the password is incorrect.
    pub fn new_with_password(data: impl Into<PdfData>, password: &str) -> Result<Self, LoadPdfError> {
        Self::new_with_password_and_limits(data, password, DecodeLimits::default())
    }

    /// Try to read a PDF using document-local stream expansion limits.
    pub fn new_with_limits(data: impl Into<PdfData>, limits: DecodeLimits) -> Result<Self, LoadPdfError> {
        Self::new_with_password_and_limits(data, "", limits)
    }

    /// Try to read a PDF with a password and document-local stream expansion limits.
    /// The same immutable limits apply during initial xref parsing, repair and later reads.
    pub fn new_with_password_and_limits(data: impl Into<PdfData>, password: &str, limits: DecodeLimits) -> Result<Self, LoadPdfError> {
        Self::load(data.into(), password, limits, None)
    }

    /// Open with cooperative cancellation, retaining the existing password and decode policies.
    /// The callback is owned by `cancel`, runs on this thread, and is not retained by a loaded
    /// PDF. A true result stays latched for this open and never starts a repair pass.
    pub fn new_with_password_limits_and_cancel(
        data: impl Into<PdfData>,
        password: &str,
        limits: DecodeLimits,
        cancel: &crate::Cancellation,
    ) -> Result<Self, CancellableLoadError> {
        let control = crate::cancel::Control::new(cancel);
        let _scope = crate::cancel::Scope(control.clone());
        if control.check().is_none() {
            return Err(CancellableLoadError::Cancelled);
        }
        let result = Self::load(data.into(), password, limits, Some(control.clone()));
        if control.check().is_none() {
            Err(CancellableLoadError::Cancelled)
        } else {
            result.map_err(CancellableLoadError::Load)
        }
    }

    fn load(data: PdfData, password: &str, limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Result<Self, LoadPdfError> {
        let password = password.as_bytes();
        let version = find_version(data.as_ref()).unwrap_or(PdfVersion::Pdf10);
        // PdfCraft patch: (hayro-syntax (43)) a last update cut off before its trailer is read by
        // rebuilding the table from object headers, the latest definition of each object
        // winning, as the document model reads such a file. Only when that finds no page is the
        // older table the last `startxref` names read instead (a file cut short in the middle of
        // the update, whose new page tree names pages that are not there).
        // The table the last `startxref` names is read first either way: a wrong password is
        // refused through it, and the rebuilt table must be encrypted exactly when it is, so a
        // rebuild that missed the encryption dictionary is not taken.
        let root = root_xref_controlled(data.clone(), password, limits, control.clone());
        if let Err(XRefError::Encryption(e)) = root {
            return Err(LoadPdfError::Decryption(e));
        }
        let root_encrypted = root.as_ref().ok().map(|(x, _)| x.has_decryptor());
        // PdfCraft patch: (hayro-syntax (45)) said of the file whichever table is kept, as
        // `pdfcraft-cos` says it under the same conditions.
        let rebuilt_unlinked_update = root.as_ref().is_ok_and(|(_, rebuilt)| *rebuilt);
        if cut_off_update_follows(data.as_ref())
            && let Some(xref) = fallback_controlled(data.clone(), password, limits, control.clone())
                .filter(|x| root_encrypted.is_none_or(|e| e == x.has_decryptor()))
        {
            let xref = Arc::new(xref);
            crate::cancel::check(control.as_ref()).ok_or(LoadPdfError::Invalid)?;
            if let Some(pages) = CachedPages::new(xref.clone())
                && !pages.get().is_empty()
            {
                return Ok(Self {
                    xref,
                    header_version: version,
                    pages,
                    data,
                    rebuilt_unlinked_update,
                });
            }
        }
        let xref = match root {
            Ok((x, _)) => x,
            Err(e) => match e {
                XRefError::Unknown => {
                    crate::cancel::check(control.as_ref()).ok_or(LoadPdfError::Invalid)?;
                    fallback_controlled(data.clone(), password, limits, control.clone()).ok_or(LoadPdfError::Invalid)?
                }
                XRefError::Encryption(e) => return Err(LoadPdfError::Decryption(e)),
            },
        };
        let xref = Arc::new(xref);

        crate::cancel::check(control.as_ref()).ok_or(LoadPdfError::Invalid)?;
        // PdfCraft patch (59): a page tree that leads to no page gives way to the page
        // dictionaries found by scanning, as an unreadable one does.
        let pages = CachedPages::new_or_scan(xref.clone()).ok_or(LoadPdfError::Invalid)?;

        Ok(Self { xref, header_version: version, pages, data, rebuilt_unlinked_update })
    }

    /// Return this document's immutable stream expansion limits.
    pub fn decode_limits(&self) -> DecodeLimits {
        self.xref.decode_limits()
    }

    /// PdfCraft patch: (hayro-syntax (45)) whether the newest cross-reference section has no
    /// `/Prev`, so the page tree in the revisions before it could only be found by rebuilding the
    /// table from the file's objects.
    pub fn rebuilt_unlinked_update(&self) -> bool {
        self.rebuilt_unlinked_update
    }

    /// Return the number of objects present in the PDF file.
    pub fn len(&self) -> usize {
        self.xref.len()
    }

    /// Return an iterator over all objects defined in the PDF file.
    pub fn objects(&self) -> impl IntoIterator<Item = Object<'_>> {
        self.xref.objects()
    }

    /// Read every in-use object from a small, single-revision PDF with a classic xref table.
    ///
    /// Returns `None` for unsupported storage, malformed object framing, exceeded limits or
    /// cancellation. The entry limit counts parsed xref entries. The byte limit covers the
    /// whole file. Objects are read without resolving references, repairing the table or decoding
    /// streams. Consumers must check nested values and references for their own proof.
    /// Cancellation is checked between object reads and before returning the complete list.
    pub fn bounded_direct_objects(
        &self,
        max_entries: usize,
        max_bytes: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<(ObjectIdentifier, Object<'_>)>> {
        self.xref.bounded_direct_objects(max_entries, max_bytes, cancelled)
    }

    /// Return the version of the PDF file.
    pub fn version(&self) -> PdfVersion {
        self.xref
            .trailer_data()
            .version
            .unwrap_or(self.header_version)
    }

    /// Return the underlying data of the PDF file.
    pub fn data(&self) -> &PdfData {
        &self.data
    }

    /// Return the pages of the PDF file.
    pub fn pages(&self) -> &Pages<'_> {
        self.pages.get()
    }

    /// Return the xref of the PDF file.
    pub fn xref(&self) -> &XRef {
        &self.xref
    }

    /// Return the metadata in the document information dictionary of the document.
    pub fn metadata(&self) -> &Metadata {
        self.xref.metadata()
    }

    /// Return the document information dictionary resolved through the final trailer and xref.
    pub fn info(&self) -> Option<crate::object::Dict<'_>> {
        self.xref.info_id().and_then(|id| self.xref.get(id))
    }

    /// Whether the resolved trailer declares the document encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.xref.is_encrypted()
    }
}

fn find_version(data: &[u8]) -> Option<PdfVersion> {
    let data = &data[..data.len().min(2000)];
    let mut r = Reader::new(data);

    while r.forward_tag(b"%PDF-").is_none() {
        r.read_byte()?;
    }

    PdfVersion::from_bytes(r.tail()?)
}

/// The version of a PDF document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PdfVersion {
    /// PDF 1.0.
    Pdf10,
    /// PDF 1.1.
    Pdf11,
    /// PDF 1.2.
    Pdf12,
    /// PDF 1.3.
    Pdf13,
    /// PDF 1.4.
    Pdf14,
    /// PDF 1.5.
    Pdf15,
    /// PDF 1.6.
    Pdf16,
    /// PDF 1.7.
    Pdf17,
    /// PDF 2.0.
    Pdf20,
}

impl PdfVersion {
    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<Self> {
        match bytes.get(..3)? {
            b"1.0" => Some(Self::Pdf10),
            b"1.1" => Some(Self::Pdf11),
            b"1.2" => Some(Self::Pdf12),
            b"1.3" => Some(Self::Pdf13),
            b"1.4" => Some(Self::Pdf14),
            b"1.5" => Some(Self::Pdf15),
            b"1.6" => Some(Self::Pdf16),
            b"1.7" => Some(Self::Pdf17),
            b"2.0" => Some(Self::Pdf20),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::pdf::{Pdf, PdfVersion};
    use alloc::vec::Vec;

    #[test]
    fn issue_49() {
        let _ = Pdf::new(Vec::new());
    }

    fn version_pdf(header: &str, catalog_version: &str) -> Vec<u8> {
        alloc::format!(
            "%PDF-{header}\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R {catalog_version} >>\nendobj\n\
             2 0 obj\n<< /Type /Pages /Count 1 /Kids [3 0 R] >>\nendobj\n\
             3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>\nendobj\n\
             trailer\n<< /Root 1 0 R >>\n%%EOF\n"
        )
        .into_bytes()
    }

    #[test]
    fn pdf_version_header() {
        let pdf = Pdf::new(version_pdf("1.7", "")).unwrap();
        assert_eq!(pdf.version(), PdfVersion::Pdf17);
    }

    #[test]
    fn pdf_version_catalog() {
        let pdf = Pdf::new(version_pdf("1.3", "/Version /1.4")).unwrap();
        assert_eq!(pdf.version(), PdfVersion::Pdf14);
    }
}

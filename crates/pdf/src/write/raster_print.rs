//! A small PDF writer for print output: pages of a given size in points, each with raster images
//! placed on it, tagged with their ICC profile (`ICCBased`) so the numbers mean the same colour in
//! every reader and RIP, Flate-compressed (lossless) at 8 or 16 bits per component, or carried as
//! JPEG (`DCTDecode`) where small files matter more than exact samples. Optionally an output intent:
//! the printing condition (the printer / paper profile) the file was made for, as PDF/X readers
//! expect it in the catalog. Profiles shared by several images are written once.
//!
//! The file is PDF 1.6 (16-bit images need 1.5): classic cross-reference table, no object streams,
//! deterministic (no dates or IDs), so the same pages always give the same bytes.
//!
//! Encoded JPEG and Flate payloads are copied, not decoded or verified against declared
//! dimensions. Callers own their encoding validity and ICC/profile-channel compatibility.
//! An output intent describes a printing condition; this API does not certify PDF/X (see
//! [`super::pdfx`] for that).
//! Byte limits bound accounted input and emitted output, not peak process memory or
//! caller-owned image construction. This is not the streaming slideshow writer.
//!
//! Sources: ISO 32000-1:2008 (§7.3 objects, §7.5 file structure, §8.6.5.5 ICCBased colour spaces,
//! §8.9 images, §14.11.5 output intents). Own design.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::io::Write as _;
use std::sync::Arc;

/// Pages per document: a print job beyond this is a mistake, not a book.
pub const MAX_PAGES: usize = 1000;
/// Images per page.
pub const MAX_IMAGES_PER_PAGE: usize = 256;
/// Largest page side in points (200 inches): more than any printer's roll.
pub const MAX_PAGE_POINTS: f64 = 14_400.0;
/// Largest image, in pixels per side.
pub const MAX_IMAGE_SIDE: u32 = 65_535;
// The compatibility limit implemented by Acrobat for PDF 1.6's page UserUnit.
const MAX_USER_UNIT: f64 = 75_000.0;
const MAX_OBJECT_NUMBER: usize = 8_388_607;
const MAX_CLASSIC_XREF_OFFSET: u64 = 9_999_999_999;

/// Serialization budgets; input records already belong to the caller. These are not a
/// process-wide peak-memory guarantee. Repeated references count toward the input budget.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub input_bytes: usize,
    pub output_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self { input_bytes: 512 * 1024 * 1024, output_bytes: 512 * 1024 * 1024 }
    }
}

/// How an image's samples are stored.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageData {
    /// Interleaved samples, `bits` (8 or 16) per component, 16-bit values big-endian: compressed
    /// losslessly in the file.
    Raw { bits: u8, samples: Vec<u8> },
    /// A baseline JPEG stream, copied into the file as it is.
    Jpeg(Vec<u8>),
    /// Samples already compressed with zlib (see [`PdfImage::deflated`]), `bits` per component.
    Flate { bits: u8, data: Vec<u8> },
}

/// A raster image and the colour space its samples are in.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfImage {
    pub width: u32,
    pub height: u32,
    /// Components per pixel: 1 (grey), 3 (RGB) or 4 (CMYK).
    pub channels: u8,
    pub data: ImageData,
    /// The ICC profile the samples are in; without one the image is device colour.
    pub icc: Option<Arc<Vec<u8>>>,
}

impl PdfImage {
    /// An image from interleaved 16-bit samples.
    pub fn from_u16(width: u32, height: u32, channels: u8, samples: &[u16], icc: Option<Arc<Vec<u8>>>) -> PdfImage {
        let bytes = samples.iter().flat_map(|v| v.to_be_bytes()).collect();
        PdfImage { width, height, channels, data: ImageData::Raw { bits: 16, samples: bytes }, icc }
    }

    /// The same image with its samples compressed now (checked first), so a long print doesn't
    /// hold every page's uncompressed samples until the file is written.
    pub fn deflated(self) -> Result<PdfImage, String> {
        self.check()?;
        if matches!(&self.data, ImageData::Raw { samples, .. } if samples.len() > Limits::default().input_bytes) {
            return Err("PDF input byte limit exceeded".into());
        }
        let data = match self.data {
            ImageData::Raw { bits, samples } => ImageData::Flate { bits, data: deflate(&samples, Limits::default().output_bytes)? },
            other => other,
        };
        Ok(PdfImage { data, ..self })
    }

    fn check(&self) -> Result<(), String> {
        if self.width > MAX_IMAGE_SIDE || self.height > MAX_IMAGE_SIDE {
            return Err(format!("an image of {} × {} pixels can't be written", self.width, self.height));
        }
        self.check_samples()
    }

    /// Whether the samples are what the size, components and depth say.
    pub(super) fn check_samples(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 {
            return Err(format!("an image of {} × {} pixels can't be written", self.width, self.height));
        }
        if !matches!(self.channels, 1 | 3 | 4) {
            return Err(format!("images have 1, 3 or 4 components, not {}", self.channels));
        }
        match &self.data {
            ImageData::Raw { bits, samples } => {
                if !matches!(bits, 8 | 16) {
                    return Err(format!("images have 8 or 16 bits per component, not {bits}"));
                }
                let want = u128::from(self.width) * u128::from(self.height) * u128::from(self.channels) * u128::from(bits / 8);
                if samples.len() as u128 != want {
                    return Err(format!("the image needs {want} bytes of samples, not {}", samples.len()));
                }
            }
            ImageData::Jpeg(data) => {
                if !data.starts_with(&[0xFF, 0xD8]) {
                    return Err("the image isn't a JPEG stream".into());
                }
            }
            ImageData::Flate { bits, data } => {
                if !matches!(bits, 8 | 16) || data.is_empty() {
                    return Err("a compressed image has 8 or 16 bits per component and some data".into());
                }
            }
        }
        Ok(())
    }
}

/// Where an image goes on its page, in points from the page's bottom-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// One page: its size in points and the images on it, drawn in order (later ones on top).
#[derive(Clone, Debug, PartialEq)]
pub struct PdfPage {
    pub width: f64,
    pub height: f64,
    pub images: Vec<(PdfImage, Placement)>,
}

/// A rendered sheet, with its paper size independent of the raster sampling grid.
#[derive(Debug)]
pub struct RgbaSheet {
    /// Physical width and height in points, in print orientation.
    pub size_points: [f64; 2],
    /// Number of sampled columns and rows.
    pub size_pixels: [u32; 2],
    /// Row-major, premultiplied RGBA8 from the renderer, top row first.
    pub rgba: Vec<u8>,
}

/// Composites complete premultiplied RGBA8 pixels on white paper. With `grayscale`, applies
/// Rec. 601 luma to the opaque result. An app can call this before converting to a printer profile.
pub fn over_white(rgba: &mut [u8], grayscale: bool) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let gap = 255 - u32::from(px[3]);
        let (r, g, b) = ((u32::from(px[0]) + gap).min(255), (u32::from(px[1]) + gap).min(255), (u32::from(px[2]) + gap).min(255));
        let (r, g, b) = if grayscale {
            let y = (299 * r + 587 * g + 114 * b) / 1000;
            (y, y, y)
        } else {
            (r, g, b)
        };
        *px = [r as u8, g as u8, b as u8, 255];
    }
}

/// The printing condition the document is made for (PDF/X-style output intent).
#[derive(Clone, Debug, PartialEq)]
pub struct OutputIntent {
    /// The printer / paper profile.
    pub icc: Arc<Vec<u8>>,
    /// Its components: 1, 3 or 4.
    pub channels: u8,
    /// A name for the condition (the profile's description).
    pub condition: String,
}

/// Document-level settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfInfo {
    pub title: Option<String>,
    pub output_intent: Option<OutputIntent>,
    /// Application name, not a PDF/X conformance claim.
    pub producer: String,
}

fn finite(v: f64) -> bool {
    v.is_finite()
}

/// A number as PDF writes it: up to four decimals, no exponent, no trailing zeros.
fn num(v: f64) -> String {
    let s = format!("{:.4}", if finite(v) { v } else { 0.0 });
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

/// A text string: plain ASCII as a literal string, anything else as UTF-16BE with a byte order mark.
pub(super) fn text(s: &str) -> String {
    if s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('(');
        for c in s.chars() {
            if matches!(c, '(' | ')' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(')');
        out
    } else {
        super::pdf_unicode_string(s)
    }
}

pub(super) struct Writer {
    out: Vec<u8>,
    offsets: Vec<usize>,
    limit: usize,
}
impl Writer {
    /// A file of PDF version `version` of at most `limit` bytes.
    pub(super) fn new(version: &str, limit: usize) -> Result<Self, String> {
        let mut w = Writer { out: Vec::new(), offsets: Vec::new(), limit };
        w.put(format!("%PDF-{version}\n").as_bytes())?;
        w.put(b"%\xE2\xE3\xCF\xD3\n")?;
        Ok(w)
    }
    fn put(&mut self, bytes: &[u8]) -> Result<(), String> {
        let end = self.out.len().checked_add(bytes.len()).ok_or("PDF output size overflow")?;
        if end > self.limit {
            return Err("PDF output byte limit exceeded".into());
        }
        self.out.try_reserve(bytes.len()).map_err(|_| "PDF output allocation failed")?;
        self.out.extend_from_slice(bytes);
        Ok(())
    }
    pub(super) fn reserve(&mut self) -> Result<usize, String> {
        if self.offsets.len() >= MAX_OBJECT_NUMBER {
            return Err("PDF object number limit exceeded".into());
        }
        self.offsets.try_reserve(1).map_err(|_| "PDF object allocation failed")?;
        self.offsets.push(0);
        Ok(self.offsets.len())
    }
    pub(super) fn object(&mut self, id: usize, dict: &str, stream: Option<&[u8]>) -> Result<(), String> {
        let pos = self.out.len();
        if pos as u64 > MAX_CLASSIC_XREF_OFFSET {
            return Err("PDF cross-reference offset limit exceeded".into());
        }
        *self.offsets.get_mut(id.checked_sub(1).ok_or("invalid PDF object")?).ok_or("invalid PDF object")? = pos;
        self.put(format!("{id} 0 obj\n{dict}").as_bytes())?;
        if let Some(data) = stream {
            self.put(b"\nstream\n")?;
            self.put(data)?;
            self.put(b"\nendstream")?;
        }
        self.put(b"\nendobj\n")
    }
    /// The cross-reference table and the trailer, with `extra` entries after its `/Info`.
    pub(super) fn finish(mut self, catalog: usize, info: usize, extra: &str) -> Result<Vec<u8>, String> {
        let xref = self.out.len();
        let size = self.offsets.len().checked_add(1).ok_or("PDF cross-reference count overflow")?;
        let rows = size.checked_mul(20).ok_or("PDF cross-reference size overflow")?;
        if rows > self.limit.saturating_sub(xref) {
            return Err("PDF output byte limit exceeded".into());
        }
        let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for offset in &self.offsets {
            table.push_str(&format!("{offset:010} 00000 n \n"));
        }
        table.push_str(&format!("trailer\n<< /Size {size} /Root {catalog} 0 R /Info {info} 0 R{extra} >>\nstartxref\n{xref}\n%%EOF\n"));
        self.put(table.as_bytes())?;
        Ok(self.out)
    }
}

fn deflate(data: &[u8], max: usize) -> Result<Vec<u8>, String> {
    deflate_at(data, max, 6)
}

/// `data` compressed at `level` into at most `max` bytes.
pub(super) fn deflate_at(data: &[u8], max: usize, level: u32) -> Result<Vec<u8>, String> {
    struct Sink {
        bytes: Vec<u8>,
        max: usize,
    }
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > self.max.saturating_sub(self.bytes.len()) {
                return Err(std::io::Error::other("PDF compressed byte limit exceeded"));
            }
            self.bytes.try_reserve(bytes.len()).map_err(std::io::Error::other)?;
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Sink { bytes: Vec::new(), max }, flate2::Compression::new(level));
    encoder.write_all(data).map_err(|e| e.to_string())?;
    Ok(encoder.finish().map_err(|e| e.to_string())?.bytes)
}

/// Write a document. Errors name the first page or image that can't be written.
pub fn write(pages: &[PdfPage], info: &PdfInfo) -> Result<Vec<u8>, String> {
    write_with_limits(pages, info, Limits::default())
}

pub(super) fn account(input: &mut usize, bytes: usize, limit: usize) -> Result<(), String> {
    *input = input.checked_add(bytes).ok_or("PDF input size overflow")?;
    if *input > limit {
        return Err("PDF input byte limit exceeded".into());
    }
    Ok(())
}

fn info_bytes(info: &PdfInfo, limit: usize) -> Result<usize, String> {
    let mut input = 0;
    account(&mut input, info.producer.len(), limit)?;
    account(&mut input, info.title.as_ref().map_or(0, String::len), limit)?;
    if let Some(intent) = &info.output_intent {
        account(&mut input, intent.icc.len(), limit)?;
        account(&mut input, intent.condition.len(), limit)?;
    }
    Ok(input)
}

/// Writes an image-only PDF from rendered sheets, in iterator order. Each sheet is composited
/// on white, compressed and serialized before the iterator produces the next one. Paper sizes
/// and their sampling resolutions can differ. The writer copies no objects from the source PDF.
pub fn write_rgba_sheets(sheets: impl IntoIterator<Item = Result<RgbaSheet, String>>, grayscale: bool, info: &PdfInfo) -> Result<Vec<u8>, String> {
    write_rgba_sheets_with_limits(sheets, grayscale, info, Limits::default())
}

/// Writes rendered sheets with explicit byte budgets. `input_bytes` bounds one uncompressed
/// RGBA sheet as well as total compressed image bytes and metadata. `output_bytes` bounds the
/// entire serialized PDF. Page count is bounded by these budgets and PDF object IDs.
pub fn write_rgba_sheets_with_limits(
    sheets: impl IntoIterator<Item = Result<RgbaSheet, String>>,
    grayscale: bool,
    info: &PdfInfo,
    limits: Limits,
) -> Result<Vec<u8>, String> {
    let mut input = info_bytes(info, limits.input_bytes)?;
    let pages = sheets.into_iter().enumerate().map(|(index, sheet)| {
        let number = index.checked_add(1).ok_or("PDF page number overflow")?;
        let limit = limits.output_bytes.min(limits.input_bytes.saturating_sub(input));
        let result = sheet.and_then(|sheet| rgba_page(sheet, grayscale, limits.input_bytes, limit));
        let (page, user_unit, bytes) = result.map_err(|error| format!("page {number}: {error}"))?;
        account(&mut input, bytes, limits.input_bytes)?;
        Ok((page, user_unit))
    });
    serialize(pages, info, limits)
}

fn rgba_page(sheet: RgbaSheet, grayscale: bool, input_limit: usize, compressed_limit: usize) -> Result<(PdfPage, f64, usize), String> {
    let RgbaSheet { size_points: [width_pt, height_pt], size_pixels: [sample_width, sample_height], mut rgba } = sheet;
    if ![width_pt, height_pt].into_iter().all(|side| side.is_finite() && side > 0.0) {
        return Err("the sheet needs finite, positive physical dimensions".into());
    }
    let unit = (width_pt.max(height_pt) / MAX_PAGE_POINTS).ceil().max(1.0);
    let (width, height) = (width_pt / unit, height_pt / unit);
    if unit > MAX_USER_UNIT || width < 0.0001 || height < 0.0001 {
        return Err(format!("the sheet size {width_pt} × {height_pt} pt is outside the PDF page dimensions"));
    }
    if ![sample_width, sample_height].into_iter().all(|side| (1..=MAX_IMAGE_SIDE).contains(&side)) {
        return Err(format!("a raster of {sample_width} × {sample_height} pixels can't be written"));
    }
    let expected = u64::from(sample_width) * u64::from(sample_height) * 4;
    if rgba.len() as u64 != expected {
        return Err(format!("the raster needs {expected} RGBA bytes, but received {}", rgba.len()));
    }
    if rgba.len() > input_limit {
        return Err("the uncompressed raster exceeds the PDF input byte limit".into());
    }

    over_white(&mut rgba, grayscale);
    let channels = if grayscale { 1 } else { 3 };
    for (pixel, offset) in (0..rgba.len()).step_by(4).enumerate() {
        rgba.copy_within(offset..offset + channels, pixel * channels);
    }
    rgba.truncate(rgba.len() / 4 * channels);
    let data = deflate(&rgba, compressed_limit)?;
    let bytes = data.len();
    let image =
        PdfImage { width: sample_width, height: sample_height, channels: channels as u8, data: ImageData::Flate { bits: 8, data }, icc: None };
    let placement = Placement { x: 0.0, y: 0.0, width, height };
    Ok((PdfPage { width, height, images: vec![(image, placement)] }, unit, bytes))
}

/// Write with explicit total input and serialized output budgets. ICC bytes are opaque:
/// callers validate their profile semantics; resources are keyed by bytes AND channels.
pub fn write_with_limits(pages: &[PdfPage], info: &PdfInfo, limits: Limits) -> Result<Vec<u8>, String> {
    let mut input = info_bytes(info, limits.input_bytes)?;

    if pages.is_empty() {
        return Err("there are no pages to write".into());
    }
    if pages.len() > MAX_PAGES {
        return Err(format!("a document holds at most {MAX_PAGES} pages"));
    }
    for (n, page) in pages.iter().enumerate() {
        let n = n + 1;
        if !(finite(page.width) && finite(page.height))
            || page.width <= 0.0
            || page.height <= 0.0
            || page.width > MAX_PAGE_POINTS
            || page.height > MAX_PAGE_POINTS
        {
            return Err(format!("page {n} has no usable size"));
        }
        if page.images.len() > MAX_IMAGES_PER_PAGE {
            return Err(format!("page {n} has more than {MAX_IMAGES_PER_PAGE} images"));
        }
        for (image, at) in &page.images {
            let bytes = match &image.data {
                ImageData::Raw { samples, .. } => samples.len(),
                ImageData::Jpeg(data) | ImageData::Flate { data, .. } => data.len(),
            };
            account(&mut input, bytes, limits.input_bytes)?;
            if let Some(icc) = &image.icc {
                account(&mut input, icc.len(), limits.input_bytes)?;
            }
            image.check().map_err(|e| format!("page {n}: {e}"))?;
            if ![at.x, at.y, at.width, at.height].into_iter().all(finite) || at.width <= 0.0 || at.height <= 0.0 {
                return Err(format!("page {n}: an image has no usable placement"));
            }
        }
    }
    serialize(pages.iter().map(|page| Ok((page, 1.0))), info, limits)
}

fn serialize<P: Borrow<PdfPage>>(pages: impl Iterator<Item = Result<(P, f64), String>>, info: &PdfInfo, limits: Limits) -> Result<Vec<u8>, String> {
    if let Some(intent) = &info.output_intent
        && !matches!(intent.channels, 1 | 3 | 4)
    {
        return Err("the output intent's profile has 1, 3 or 4 components".into());
    }

    let mut w = Writer::new("1.6", limits.output_bytes)?;
    let catalog = w.reserve()?;
    let pages_id = w.reserve()?;
    let info_id = w.reserve()?;

    // ICC profiles, each written once (keyed by content) with its component count
    let mut profiles: HashMap<(Arc<Vec<u8>>, u8), usize> = HashMap::new();
    let mut profile = |w: &mut Writer, icc: &Arc<Vec<u8>>, n: u8| -> Result<usize, String> {
        if let Some(&id) = profiles.get(&(Arc::clone(icc), n)) {
            return Ok(id);
        }
        let id = w.reserve()?;
        let data = deflate(icc, limits.output_bytes)?;
        let alternate = match n {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        w.object(id, &format!("<< /N {n} /Alternate {alternate} /Filter /FlateDecode /Length {} >>", data.len()), Some(&data))?;
        profiles.try_reserve(1).map_err(|_| "PDF profile allocation failed")?;
        profiles.insert((Arc::clone(icc), n), id);
        Ok(id)
    };

    let intent_id = info.output_intent.as_ref().map(|intent| profile(&mut w, &intent.icc, intent.channels)).transpose()?;

    let mut kids = Vec::new();
    for page in pages {
        let (page, user_unit) = page?;
        let page = page.borrow();
        let page_id = w.reserve()?;
        let mut xobjects = String::new();
        let mut content = String::new();
        for (k, (image, at)) in page.images.iter().enumerate() {
            let space = match &image.icc {
                Some(icc) => format!("[/ICCBased {} 0 R]", profile(&mut w, icc, image.channels)?),
                None => match image.channels {
                    1 => "/DeviceGray".into(),
                    4 => "/DeviceCMYK".into(),
                    _ => "/DeviceRGB".into(),
                },
            };
            let id = w.reserve()?;
            let (bits, filter, data): (u8, &str, std::borrow::Cow<[u8]>) = match &image.data {
                ImageData::Raw { bits, samples } => (*bits, "/FlateDecode", deflate(samples, limits.output_bytes)?.into()),
                ImageData::Flate { bits, data } => (*bits, "/FlateDecode", data.as_slice().into()),
                ImageData::Jpeg(jpeg) => (8, "/DCTDecode", jpeg.as_slice().into()),
            };
            w.object(
                id,
                &format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {space} /BitsPerComponent {bits} /Filter {filter} /Length {} >>",
                    image.width,
                    image.height,
                    data.len()
                ),
                Some(&data),
            )?;
            xobjects.push_str(&format!("/Im{k} {id} 0 R "));
            content.push_str(&format!("q {} 0 0 {} {} {} cm /Im{k} Do Q\n", num(at.width), num(at.height), num(at.x), num(at.y)));
        }
        let content_id = w.reserve()?;
        let stream = deflate(content.as_bytes(), limits.output_bytes)?;
        w.object(content_id, &format!("<< /Filter /FlateDecode /Length {} >>", stream.len()), Some(&stream))?;
        let user_unit = if user_unit > 1.0 { format!(" /UserUnit {}", num(user_unit)) } else { String::new() };
        w.object(
            page_id,
            &format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}]{user_unit} /Resources << /XObject << {xobjects}>> >> /Contents {content_id} 0 R >>",
                num(page.width),
                num(page.height)
            ),
            None,
        )?;
        kids.try_reserve(1).map_err(|_| "PDF page allocation failed")?;
        kids.push(format!("{page_id} 0 R"));
    }
    if kids.is_empty() {
        return Err("there are no pages to write".into());
    }
    w.object(pages_id, &format!("<< /Type /Pages /Count {} /Kids [{}] >>", kids.len(), kids.join(" ")), None)?;

    let intents = match (&info.output_intent, intent_id) {
        (Some(intent), Some(id)) => format!(
            " /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Custom) /Info {} /DestOutputProfile {id} 0 R >>]",
            text(&intent.condition)
        ),
        _ => String::new(),
    };
    w.object(catalog, &format!("<< /Type /Catalog /Pages {pages_id} 0 R{intents} >>"), None)?;
    let title = info.title.as_deref().map(|t| format!(" /Title {}", text(t))).unwrap_or_default();
    w.object(info_id, &format!("<< /Producer {}{title} >>", text(&info.producer)), None)?;
    w.finish(catalog, info_id, "")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The body of object `id` (dictionary and raw stream bytes), found through the xref table.
    fn object(pdf: &[u8], id: usize) -> (String, Vec<u8>) {
        // byte offsets: the streams are binary, so search the bytes, not a lossy string
        let start = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
        let tail = std::str::from_utf8(&pdf[start..]).unwrap();
        let xref: usize = tail.lines().next().unwrap().trim().parse().unwrap();
        let table = std::str::from_utf8(&pdf[xref..]).unwrap();
        let line = table.lines().nth(2 + id).unwrap();
        let offset: usize = line[..10].parse().unwrap();
        let head = format!("{id} 0 obj\n");
        assert_eq!(&pdf[offset..offset + head.len()], head.as_bytes(), "xref entry for {id}");
        let rest = &pdf[offset + head.len()..];
        let end = rest.windows(7).position(|w| w == b"\nendobj").unwrap();
        let body = &rest[..end];
        match body.windows(8).position(|w| w == b"\nstream\n") {
            Some(p) => {
                let data = &body[p + 8..body.len() - "\nendstream".len()];
                (String::from_utf8_lossy(&body[..p]).into_owned(), data.to_vec())
            }
            None => (String::from_utf8_lossy(body).into_owned(), vec![]),
        }
    }

    fn inflate(data: &[u8]) -> Vec<u8> {
        {
            use std::io::Read;
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(data).read_to_end(&mut out).unwrap();
            out
        }
    }

    /// Object ids of every image XObject, in file order.
    fn images(pdf: &[u8]) -> Vec<usize> {
        let s = String::from_utf8_lossy(pdf);
        s.match_indices(" 0 obj\n<< /Type /XObject /Subtype /Image").map(|(i, _)| s[..i].rsplit('\n').next().unwrap().parse().unwrap()).collect()
    }

    fn reference(dict: &str, key: &str) -> usize {
        let at = dict.find(key).unwrap() + key.len();
        dict[at..].trim_start().split(' ').next().unwrap().parse().unwrap()
    }

    fn srgb() -> Arc<Vec<u8>> {
        Arc::new(b"opaque RGB profile fixture".to_vec())
    }

    fn page(images: Vec<(PdfImage, Placement)>) -> PdfPage {
        PdfPage { width: 612.0, height: 792.0, images }
    }

    fn full(w: f64, h: f64) -> Placement {
        Placement { x: 0.0, y: 0.0, width: w, height: h }
    }

    #[test]
    fn a_16_bit_icc_image_round_trips() {
        let samples: Vec<u16> = (0..2 * 3 * 3).map(|i| (i * 3851) as u16).collect();
        let img = PdfImage::from_u16(3, 2, 3, &samples, Some(srgb()));
        let pdf = write(&[page(vec![(img, full(612.0, 792.0))])], &PdfInfo::default()).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.6\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let ids = images(&pdf);
        assert_eq!(ids.len(), 1);
        let (dict, data) = object(&pdf, ids[0]);
        assert!(dict.contains("/Width 3 /Height 2") && dict.contains("/BitsPerComponent 16") && dict.contains("/FlateDecode"), "{dict}");
        let back: Vec<u16> = inflate(&data).chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
        assert_eq!(back, samples);
        let (profile, icc) = object(&pdf, reference(&dict, "/ICCBased"));
        assert!(profile.contains("/N 3") && profile.contains("/Alternate /DeviceRGB"), "{profile}");
        assert_eq!(inflate(&icc), *srgb());
    }

    #[test]
    fn pages_sizes_placements_and_a_shared_profile() {
        let px = |v: u16| PdfImage::from_u16(1, 1, 3, &[v, v, v], Some(srgb()));
        let at = Placement { x: 36.0, y: 72.5, width: 288.0, height: 216.0 };
        let pages = [page(vec![(px(1), at), (px(2), full(612.0, 792.0))]), PdfPage { width: 841.89, height: 595.28, images: vec![(px(3), at)] }];
        let pdf = write(&pages, &PdfInfo::default()).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.contains("/Type /Pages /Count 2"), "two pages");
        assert!(s.contains("/MediaBox [0 0 612 792]") && s.contains("/MediaBox [0 0 841.89 595.28]"));
        // the sRGB profile is written once for all three images
        assert_eq!(s.matches("/N 3 /Alternate").count(), 1);
        let first: Vec<_> = images(&pdf).iter().map(|&id| reference(&object(&pdf, id).0, "/ICCBased")).collect();
        assert!(first.windows(2).all(|w| w[0] == w[1]), "{first:?}");
        // placements reach the content streams
        let contents: Vec<String> = s
            .match_indices("/Contents ")
            .map(|(i, _)| s[i + 10..].split(' ').next().unwrap().parse::<usize>().unwrap())
            .map(|id| String::from_utf8(inflate(&object(&pdf, id).1)).unwrap())
            .collect();
        assert_eq!(contents[0], "q 288 0 0 216 36 72.5 cm /Im0 Do Q\nq 612 0 0 792 0 0 cm /Im1 Do Q\n");
        assert_eq!(write(&pages, &PdfInfo::default()).unwrap(), pdf, "deterministic");
    }

    #[test]
    fn output_intent_and_title() {
        let cmyk_like = srgb();
        let info = PdfInfo {
            title: Some("Garden – prints (2)".into()),
            producer: "Fixture".into(),
            output_intent: Some(OutputIntent { icc: cmyk_like.clone(), channels: 3, condition: "Glossy (Photo) \\ test".into() }),
        };
        let img = PdfImage::from_u16(1, 1, 3, &[0, 0, 0], Some(cmyk_like));
        let pdf = write(&[page(vec![(img, full(10.0, 10.0))])], &info).unwrap();
        let (catalog, _) = object(&pdf, 1);
        assert!(catalog.contains("/OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX"), "{catalog}");
        assert!(catalog.contains("/Info (Glossy \\(Photo\\) \\\\ test)"), "{catalog}");
        // the intent and the image share one profile object
        let dest = reference(&catalog, "/DestOutputProfile");
        assert_eq!(reference(&object(&pdf, images(&pdf)[0]).0, "/ICCBased"), dest);
        let (info_dict, _) = object(&pdf, 3);
        assert!(info_dict.contains("/Title <FEFF"), "non-ASCII titles are UTF-16: {info_dict}");
        assert!(info_dict.contains("2013"), "the en dash: {info_dict}");
    }

    #[test]
    fn cmyk_grey_jpeg_and_device_images() {
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xD9];
        let imgs = vec![
            (
                PdfImage { width: 1, height: 1, channels: 4, data: ImageData::Raw { bits: 8, samples: vec![0, 10, 20, 30] }, icc: None },
                full(1.0, 1.0),
            ),
            (PdfImage { width: 2, height: 1, channels: 1, data: ImageData::Raw { bits: 8, samples: vec![0, 255] }, icc: None }, full(1.0, 1.0)),
            (PdfImage { width: 4, height: 4, channels: 3, data: ImageData::Jpeg(jpeg.clone()), icc: None }, full(1.0, 1.0)),
        ];
        let pdf = write(&[page(imgs)], &PdfInfo::default()).unwrap();
        let ids = images(&pdf);
        let dicts: Vec<_> = ids.iter().map(|&id| object(&pdf, id)).collect();
        assert!(dicts[0].0.contains("/ColorSpace /DeviceCMYK") && dicts[0].0.contains("/BitsPerComponent 8"));
        assert!(dicts[1].0.contains("/ColorSpace /DeviceGray"));
        assert!(dicts[2].0.contains("/DCTDecode") && dicts[2].0.contains("/DeviceRGB"));
        assert_eq!(dicts[2].1, jpeg, "JPEG streams are copied as they are");
    }

    #[test]
    fn compressing_early_writes_the_same_file() {
        let samples: Vec<u16> = (0..4 * 3 * 3).map(|i| (i * 977) as u16).collect();
        let raw = PdfImage::from_u16(4, 3, 3, &samples, Some(srgb()));
        let early = raw.clone().deflated().unwrap();
        assert!(matches!(early.data, ImageData::Flate { bits: 16, .. }));
        let at = full(100.0, 75.0);
        let a = write(&[page(vec![(raw, at)])], &PdfInfo::default()).unwrap();
        let b = write(&[page(vec![(early, at)])], &PdfInfo::default()).unwrap();
        assert_eq!(a, b);
        let mut short = PdfImage::from_u16(4, 3, 3, &samples, None);
        short.width = 5;
        assert!(short.deflated().is_err(), "checked before compressing");
    }

    #[test]
    fn hostile_documents_are_errors() {
        let ok = || PdfImage::from_u16(1, 1, 3, &[1, 2, 3], None);
        let at = full(10.0, 10.0);
        let bad = |pages: Vec<PdfPage>| write(&pages, &PdfInfo::default()).is_err();
        assert!(bad(vec![]));
        assert!(bad(vec![PdfPage { width: f64::NAN, height: 10.0, images: vec![] }]));
        assert!(bad(vec![PdfPage { width: -1.0, height: 10.0, images: vec![] }]));
        assert!(bad(vec![PdfPage { width: 1e9, height: 10.0, images: vec![] }]));
        assert!(bad(vec![page(vec![(ok(), Placement { x: f64::INFINITY, ..at })])]));
        assert!(bad(vec![page(vec![(ok(), Placement { width: 0.0, ..at })])]));
        let mut short = ok();
        short.data = ImageData::Raw { bits: 16, samples: vec![0; 5] };
        assert!(bad(vec![page(vec![(short, at)])]));
        let mut empty = ok();
        empty.width = 0;
        assert!(bad(vec![page(vec![(empty, at)])]));
        let mut odd = ok();
        odd.channels = 2;
        assert!(bad(vec![page(vec![(odd, at)])]));
        let mut not_jpeg = ok();
        not_jpeg.data = ImageData::Jpeg(vec![1, 2, 3]);
        assert!(bad(vec![page(vec![(not_jpeg, at)])]));
        let too_many = (0..MAX_PAGES + 1).map(|_| page(vec![])).collect();
        assert!(bad(too_many));
        let info = PdfInfo {
            producer: String::new(),
            title: None,
            output_intent: Some(OutputIntent { icc: srgb(), channels: 2, condition: String::new() }),
        };
        assert!(write(&[page(vec![])], &info).is_err());
    }

    #[test]
    fn numbers_and_strings() {
        assert_eq!(num(612.0), "612");
        assert_eq!(num(72.5), "72.5");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(f64::NAN), "0");
        assert_eq!(num(1.0 / 3.0), "0.3333");
        assert_eq!(text("a(b)c\\"), "(a\\(b\\)c\\\\)");
        assert_eq!(text("é"), "<FEFF00E9>");
    }
    #[test]
    fn distinct_profiles_and_component_counts_are_not_conflated() {
        let common = Arc::new(b"opaque profile A".to_vec());
        let different = Arc::new(b"opaque profile B".to_vec());
        let image = |channels, profile| PdfImage {
            width: 1,
            height: 1,
            channels,
            data: ImageData::Raw { bits: 8, samples: vec![7; channels as usize] },
            icc: Some(profile),
        };
        let pages = [page(vec![
            (image(3, common.clone()), full(1.0, 1.0)),
            (image(4, common.clone()), full(1.0, 1.0)),
            (image(3, different.clone()), full(1.0, 1.0)),
            (image(3, common.clone()), full(1.0, 1.0)),
        ])];
        let pdf = write(&pages, &PdfInfo::default()).unwrap();
        let refs: Vec<_> = images(&pdf).iter().map(|&id| reference(&object(&pdf, id).0, "/ICCBased")).collect();
        assert_ne!(refs[0], refs[1]);
        assert_ne!(refs[0], refs[2]);
        assert_eq!(refs[0], refs[3]);
        for (i, channels, bytes) in [(0, 3, common.as_slice()), (1, 4, common.as_slice()), (2, 3, different.as_slice())] {
            let (dict, data) = object(&pdf, refs[i]);
            assert!(dict.contains(&format!("/N {channels}")));
            assert_eq!(inflate(&data), bytes);
        }
    }

    #[test]
    fn gray_rgb_cmyk_raw_depths_preserve_samples() {
        for channels in [1, 3, 4] {
            for bits in [8, 16] {
                let bytes: Vec<u8> = (0..channels * (bits / 8)).collect();
                let image = PdfImage { width: 1, height: 1, channels, data: ImageData::Raw { bits, samples: bytes.clone() }, icc: None };
                let pdf = write(&[page(vec![(image, full(1.0, 1.0))])], &PdfInfo::default()).unwrap();
                let (dict, data) = object(&pdf, images(&pdf)[0]);
                assert!(dict.contains(&format!("/BitsPerComponent {bits}")));
                assert_eq!(inflate(&data), bytes);
            }
        }
    }

    #[test]
    fn input_and_output_budgets_fail_without_partial_success() {
        let image = PdfImage::from_u16(1, 1, 3, &[1, 2, 3], None);
        let pages = [page(vec![(image, full(1.0, 1.0))])];
        let info = PdfInfo::default();
        let expected = write(&pages, &info).unwrap();
        assert_eq!(write_with_limits(&pages, &info, Limits { input_bytes: 6, output_bytes: expected.len() }).unwrap(), expected);
        assert!(write_with_limits(&pages, &info, Limits { input_bytes: 5, output_bytes: expected.len() }).is_err());
        assert!(write_with_limits(&pages, &info, Limits { input_bytes: 6, output_bytes: expected.len() - 1 }).is_err());
        assert!(write_with_limits(&pages, &info, Limits { input_bytes: 6, output_bytes: 0 }).is_err());
    }

    #[test]
    fn rendered_sheets_keep_their_own_paper_and_sample_dimensions() {
        let sheets = [
            Ok(RgbaSheet { size_points: [612.0, 792.0], size_pixels: [3, 2], rgba: [20, 40, 60, 100].repeat(6) }),
            Ok(RgbaSheet { size_points: [864.0, 16_000.0], size_pixels: [1, 2], rgba: vec![0, 0, 0, 0, 190, 30, 55, 255] }),
        ];
        let pdf = write_rgba_sheets(sheets, false, &PdfInfo::default()).unwrap();
        let syntax = String::from_utf8_lossy(&pdf);
        assert!(syntax.contains("/Type /Pages /Count 2"), "both sheets are written");
        assert!(syntax.contains("/MediaBox [0 0 612 792] /Resources"));
        assert!(syntax.contains("/MediaBox [0 0 432 8000] /UserUnit 2 /Resources"), "the two PDF units recover 864 × 16000 pt");
        assert!(!syntax.contains("/Annots") && !syntax.contains("/Font") && !syntax.contains("/SMask"));
        let ids = images(&pdf);
        assert_eq!(ids.len(), 2);
        let first = object(&pdf, ids[0]);
        assert!(first.0.contains("/Width 3 /Height 2 /ColorSpace /DeviceRGB"));
        assert_eq!(inflate(&first.1), [175, 195, 215].repeat(6));
        let second = object(&pdf, ids[1]);
        assert!(second.0.contains("/Width 1 /Height 2 /ColorSpace /DeviceRGB"));
        assert_eq!(inflate(&second.1), [255, 255, 255, 190, 30, 55]);
        let placements: Vec<_> = syntax
            .match_indices("/Contents ")
            .map(|(index, _)| reference(&syntax[index..], "/Contents"))
            .map(|id| String::from_utf8(inflate(&object(&pdf, id).1)).unwrap())
            .collect();
        assert_eq!(placements, ["q 612 0 0 792 0 0 cm /Im0 Do Q\n", "q 432 0 0 8000 0 0 cm /Im0 Do Q\n"]);
    }

    #[test]
    fn rendered_gray_sheets_composite_on_white_before_luma() {
        let sheet = RgbaSheet { size_points: [612.0, 792.0], size_pixels: [2, 1], rgba: vec![0, 0, 0, 0, 60, 30, 10, 128] };
        let pdf = write_rgba_sheets([Ok(sheet)], true, &PdfInfo::default()).unwrap();
        let (dict, data) = object(&pdf, images(&pdf)[0]);
        assert!(dict.contains("/DeviceGray") && !dict.contains("/SMask"));
        assert_eq!(inflate(&data), [255, 163]);
    }

    fn tiny_sheet() -> RgbaSheet {
        RgbaSheet { size_points: [72.0, 72.0], size_pixels: [1, 1], rgba: vec![0, 0, 0, 0] }
    }

    #[test]
    fn rendered_sheet_count_can_exceed_the_legacy_page_limit() {
        let number = MAX_PAGES + 1;
        let pdf = write_rgba_sheets((0..number).map(|_| Ok(tiny_sheet())), true, &PdfInfo::default()).unwrap();
        assert!(object(&pdf, 2).0.contains(&format!("/Type /Pages /Count {number}")));
        assert_eq!(images(&pdf).len(), number);
        assert!(write(&vec![page(vec![]); number], &PdfInfo::default()).unwrap_err().contains(&MAX_PAGES.to_string()));
    }

    #[test]
    fn streamed_sheets_enforce_limits_and_report_the_first_failure() {
        let info = PdfInfo::default();
        let empty = write_rgba_sheets([], false, &info).unwrap_err();
        assert!(empty.contains("no pages"));
        let malformed = RgbaSheet { size_points: [72.0, 72.0], size_pixels: [1, 1], rgba: vec![0; 3] };
        assert!(write_rgba_sheets([Ok(malformed)], false, &info).unwrap_err().contains("needs 4 RGBA bytes"));
        let oversized = RgbaSheet { size_points: [72.0, 2.0 * MAX_PAGE_POINTS * MAX_USER_UNIT], size_pixels: [1, 1], rgba: vec![0; 4] };
        assert!(write_rgba_sheets([Ok(oversized)], false, &info).unwrap_err().contains("outside the PDF page dimensions"));
        let raw_limit = Limits { input_bytes: 3, output_bytes: 1024 };
        assert!(write_rgba_sheets_with_limits([Ok(tiny_sheet())], true, &info, raw_limit).unwrap_err().contains("uncompressed raster"));

        let one_image = deflate(&[255], 1024).unwrap().len();
        let limits = Limits { input_bytes: one_image, output_bytes: 4096 };
        let refused = write_rgba_sheets_with_limits([Ok(tiny_sheet()), Ok(tiny_sheet())], true, &info, limits).unwrap_err();
        assert!(refused.starts_with("page 2:") && refused.contains("byte limit"), "{refused}");
        let output = write_rgba_sheets([Ok(tiny_sheet())], true, &info).unwrap();
        let exact = Limits { input_bytes: one_image, output_bytes: output.len() };
        assert_eq!(write_rgba_sheets_with_limits([Ok(tiny_sheet())], true, &info, exact).unwrap(), output);
        let too_small = Limits { output_bytes: output.len() - 1, ..exact };
        assert!(write_rgba_sheets_with_limits([Ok(tiny_sheet())], true, &info, too_small).unwrap_err().contains("output byte limit"));

        let mut produced = 0;
        let sheets = (0..5).map(|index| {
            produced += 1;
            if index == 1 { Err("source sheet was cancelled".into()) } else { Ok(tiny_sheet()) }
        });
        assert_eq!(write_rgba_sheets(sheets, false, &info).unwrap_err(), "page 2: source sheet was cancelled");
        assert_eq!(produced, 2, "the writer did not request anything after the failed sheet");
    }
}

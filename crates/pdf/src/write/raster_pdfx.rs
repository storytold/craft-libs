//! PDF/X files (ISO 15930) of one flattened page: PDF/X-1a:2001, PDF/X-3:2002 and PDF/X-4.
//!
//! The page is one image, in the CMYK or gray of the printing condition or tagged with its own
//! ICC profile, with the trim and bleed boxes, the embedded output profile and the
//! identification the standard asks for. It has no text, so no font can be missing.
//!
//! The writer refuses what the page record alone shows the standard has no place for: device RGB,
//! an ICC-tagged image in PDF/X-1a, 16-bit samples in PDF 1.3, a trim box outside the page.
//! Profiles are opaque bytes here, as in [`super::print`]: the caller checks that the output
//! profile is a printer's, and that PDF/X-1a and PDF/X-3 get ICC version 2 (PDF 1.3 predates
//! version 4).
//!
//! Sources: ISO 15930-1, -3 and -7, ISO 32000-1:2008 (§14.11.2 page boxes, §14.11.5 output
//! intents, §14.4 file identifiers). Own design.

use jiff::Timestamp;
use jiff::tz::Offset;

use super::print::{ImageData, Limits, OutputIntent, PdfImage, Writer, account, deflate_at, text};
use crate::settings::Standard;

/// A page that is one image from edge to edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Width and height in points. The media and bleed boxes are the whole page.
    pub size: [f64; 2],
    /// The trim box in points from the page's bottom-left corner: left, bottom, right, top.
    pub trim: [f64; 4],
    pub image: PdfImage,
}

/// What the file says about itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// A PDF/X standard; others are refused.
    pub standard: Standard,
    /// The printing condition: a CMYK output profile.
    pub output_intent: OutputIntent,
    /// Not empty: every PDF/X file has a title.
    pub title: String,
    /// The application the page was made in.
    pub creator: String,
    /// The application, with its version, that writes the file.
    pub producer: String,
    /// When the file is written; both of its dates.
    pub created: Timestamp,
    /// The file identifier; two files with other content need different ones.
    pub id: [u8; 16],
}

/// `GTS_PDFXVersion`, in the Info dictionary and the XMP, and the PDF version of the file.
fn versions(standard: Standard) -> Result<(&'static str, &'static str), String> {
    match standard {
        Standard::PdfX1a => Ok(("PDF/X-1:2001", "1.3")),
        Standard::PdfX3 => Ok(("PDF/X-3:2002", "1.3")),
        Standard::PdfX4 => Ok(("PDF/X-4", "1.6")),
        _ => Err("the file needs a PDF/X standard".into()),
    }
}

/// A page box coordinate as the file writes it, to 0.01 pt.
pub fn box_number(v: f64) -> String {
    format!("{v:.2}")
}

/// `s` as the file writes it: with a space for each character XML has no place for, so the Info
/// dictionary and the XMP carry the same text.
pub fn info_text(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') { ' ' } else { c }).collect()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The XMP packet PDF/X-4 asks for: what the Info dictionary says, and the document ids.
fn xmp_packet(info: &Info, title: &str, version: &str, id: &str) -> String {
    let date = info.created.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string();
    let part = |a: usize, b: usize| id.get(a..b).unwrap_or("0");
    let doc_id = format!("uuid:{}-{}-{}-{}-{}", part(0, 8), part(8, 12), part(12, 16), part(16, 20), part(20, 32));
    let title = xml_escape(title);
    let creator = xml_escape(&info_text(&info.creator));
    let producer = xml_escape(&info_text(&info.producer));
    [
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>",
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
        " <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
        "  <rdf:Description rdf:about=\"\"",
        "    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"",
        "    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"",
        "    xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"",
        "    xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\"",
        "    xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\">",
        "   <dc:format>application/pdf</dc:format>",
        &format!("   <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>"),
        &format!("   <xmp:CreateDate>{date}</xmp:CreateDate>"),
        &format!("   <xmp:ModifyDate>{date}</xmp:ModifyDate>"),
        &format!("   <xmp:MetadataDate>{date}</xmp:MetadataDate>"),
        &format!("   <xmp:CreatorTool>{creator}</xmp:CreatorTool>"),
        &format!("   <pdf:Producer>{producer}</pdf:Producer>"),
        "   <pdf:Trapped>False</pdf:Trapped>",
        &format!("   <xmpMM:DocumentID>{doc_id}</xmpMM:DocumentID>"),
        &format!("   <xmpMM:InstanceID>{doc_id}</xmpMM:InstanceID>"),
        "   <xmpMM:VersionID>1</xmpMM:VersionID>",
        "   <xmpMM:RenditionClass>default</xmpMM:RenditionClass>",
        &format!("   <pdfxid:GTS_PDFXVersion>{version}</pdfxid:GTS_PDFXVersion>"),
        "  </rdf:Description>",
        " </rdf:RDF>",
        "</x:xmpmeta>",
        "<?xpacket end=\"w\"?>",
    ]
    .join("\n")
}

fn check(page: &Page, info: &Info) -> Result<(), String> {
    let name = info.standard.label();
    let [width, height] = page.size;
    // The largest number a PDF reader has to know is a single-precision one.
    let usable = |v: f64| v > 0.0 && v <= f64::from(f32::MAX);
    if !(usable(width) && usable(height)) {
        return Err("the page has no usable size".into());
    }
    // As written: a box that is positive only before rounding would be empty in the file.
    let written = |v: f64| box_number(v).parse::<f64>().ok().filter(|v| v.is_finite()).ok_or("the trim box has no usable size");
    let [x0, y0, x1, y1] = page.trim;
    let (x0, y0, x1, y1) = (written(x0)?, written(y0)?, written(x1)?, written(y1)?);
    if x0 < 0.0 || y0 < 0.0 || x1 <= x0 || y1 <= y0 || x1 > written(width)? || y1 > written(height)? {
        return Err("the trim box must be a rectangle inside the page".into());
    }
    // A PDF integer has 32 bits with its sign.
    if [page.image.width, page.image.height].iter().any(|side| i32::try_from(*side).is_err()) {
        return Err(format!("{name}: the image is larger than a PDF file can say"));
    }
    page.image.check_samples()?;
    if info_text(&info.title).trim().is_empty() {
        return Err(format!("{name}: the document needs a title"));
    }
    if !(0..=9999).contains(&Offset::UTC.to_datetime(info.created).year()) {
        return Err(format!("{name}: the creation date needs a year of four digits"));
    }
    if info.output_intent.channels != 4 {
        return Err(format!("{name}: the output profile must be CMYK"));
    }
    if page.image.icc.is_some() && info.standard == Standard::PdfX1a {
        return Err(format!("{name}: the image must be in the output condition, without a profile of its own"));
    }
    if page.image.icc.is_none() && page.image.channels == 3 {
        return Err(format!("{name}: an RGB image needs its ICC profile"));
    }
    let bits = match page.image.data {
        ImageData::Raw { bits, .. } | ImageData::Flate { bits, .. } => bits,
        ImageData::Jpeg(_) => 8,
    };
    if bits != 8 && info.standard.flattens() {
        return Err(format!("{name}: images have 8 bits per component"));
    }
    Ok(())
}

/// Writes `page` as a PDF/X file. Errors say what the standard, or a byte budget, refuses.
pub fn write(page: &Page, info: &Info, limits: Limits) -> Result<Vec<u8>, String> {
    let (version, pdf_version) = versions(info.standard)?;
    check(page, info)?;
    let image = &page.image;
    let mut input = 0;
    let samples = match &image.data {
        ImageData::Raw { samples, .. } => samples,
        ImageData::Jpeg(data) | ImageData::Flate { data, .. } => data,
    };
    let texts = [&info.title, &info.creator, &info.producer, &info.output_intent.condition].map(|text| text.len());
    for bytes in [samples.len(), image.icc.as_ref().map_or(0, |icc| icc.len()), info.output_intent.icc.len()].into_iter().chain(texts) {
        account(&mut input, bytes, limits.input_bytes)?;
    }
    // Level 3: level 1 writes static Huffman blocks only, which are much bigger on photos, and
    // the higher levels cost more time on a full page than they save.
    let pack = |data: &[u8]| deflate_at(data, limits.output_bytes, 3);

    let title = info_text(&info.title);
    let id: String = info.id.iter().map(|b| format!("{b:02x}")).collect();
    let mut w = Writer::new(pdf_version, limits.output_bytes)?;
    let (catalog, pages, page_id) = (w.reserve()?, w.reserve()?, w.reserve()?);
    let (contents, image_id, profile, info_id) = (w.reserve()?, w.reserve()?, w.reserve()?, w.reserve()?);
    let icc_id = image.icc.as_ref().map(|_| w.reserve()).transpose()?;
    let xmp_id = if info.standard == Standard::PdfX4 { Some(w.reserve()?) } else { None };

    let metadata = xmp_id.map(|id| format!(" /Metadata {id} 0 R")).unwrap_or_default();
    let condition = text(&info.output_intent.condition);
    // `Custom`: the embedded profile defines the condition. A registered name (FOGRA39, …) can't
    // be verified from a profile, and a wrong one would claim another press condition. No
    // `RegistryName`: it would say the identifier is an entry of that registry.
    w.object(
        catalog,
        &format!("<< /Type /Catalog /Pages {pages} 0 R{metadata} /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Custom) /OutputCondition {condition} /Info {condition} /DestOutputProfile {profile} 0 R >>] >>"),
        None,
    )?;
    w.object(pages, &format!("<< /Type /Pages /Kids [{page_id} 0 R] /Count 1 >>"), None)?;
    let [width, height] = page.size;
    let whole = format!("[0 0 {} {}]", box_number(width), box_number(height));
    let trim = page.trim.map(box_number).join(" ");
    w.object(
        page_id,
        &format!("<< /Type /Page /Parent {pages} 0 R /MediaBox {whole} /BleedBox {whole} /TrimBox [{trim}] /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {contents} 0 R >>"),
        None,
    )?;
    // An explicit white page, so every viewer and rasteriser shows paper, not transparency.
    let content = format!("q 1 g 0 0 {} {} re f Q\nq {width:.3} 0 0 {height:.3} 0 0 cm /Im0 Do Q\n", box_number(width), box_number(height));
    let data = pack(content.as_bytes())?;
    w.object(contents, &format!("<< /Filter /FlateDecode /Length {} >>", data.len()), Some(&data))?;

    let device = match image.channels {
        1 => "/DeviceGray",
        4 => "/DeviceCMYK",
        _ => "/DeviceRGB",
    };
    let space = icc_id.map_or_else(|| device.to_string(), |id| format!("[/ICCBased {id} 0 R]"));
    let (bits, filter, data): (u8, &str, std::borrow::Cow<[u8]>) = match &image.data {
        ImageData::Raw { bits, samples } => (*bits, "/FlateDecode", pack(samples)?.into()),
        ImageData::Flate { bits, data } => (*bits, "/FlateDecode", data.as_slice().into()),
        ImageData::Jpeg(data) => (8, "/DCTDecode", data.as_slice().into()),
    };
    w.object(
        image_id,
        &format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {space} /BitsPerComponent {bits} /Filter {filter} /Length {} >>",
            image.width,
            image.height,
            data.len()
        ),
        Some(&data),
    )?;
    drop(data);
    let data = pack(&info.output_intent.icc)?;
    w.object(profile, &format!("<< /N 4 /Filter /FlateDecode /Length {} >>", data.len()), Some(&data))?;

    let date = info.created.strftime("(D:%Y%m%d%H%M%S+00'00')");
    let conformance = if info.standard == Standard::PdfX1a { " /GTS_PDFXConformance (PDF/X-1a:2001)" } else { "" };
    w.object(
        info_id,
        &format!(
            "<< /Title {} /Creator {} /Producer {} /CreationDate {date} /ModDate {date} /Trapped /False /GTS_PDFXVersion ({version}){conformance} >>",
            text(&title),
            text(&info_text(&info.creator)),
            text(&info_text(&info.producer)),
        ),
        None,
    )?;
    if let (Some(id), Some(icc)) = (icc_id, &image.icc) {
        let data = pack(icc)?;
        w.object(id, &format!("<< /N {} /Alternate {device} /Filter /FlateDecode /Length {} >>", image.channels, data.len()), Some(&data))?;
    }
    if let Some(xmp) = xmp_id {
        // Unfiltered, so preflight tools and asset managers read it without decoding.
        let packet = xmp_packet(info, &title, version, &id);
        w.object(xmp, &format!("<< /Type /Metadata /Subtype /XML /Length {} >>", packet.len()), Some(packet.as_bytes()))?;
    }
    w.finish(catalog, info_id, &format!(" /ID [<{id}> <{id}>]"))
}

#[cfg(test)]
#[path = "raster_pdfx_tests.rs"]
mod tests;

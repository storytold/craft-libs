//! Read attached and detached Planetary Data System 3 camera images.
//!
//! For example, a Mars rover file can have a second header between the text
//! label and the first row. Follow the label's image pointer, preserving every
//! stored number, including missing-data codes. No calibration or display stretch.
//!
//! References: PDS Standards Reference v3.8, [§5.3.3.1](https://pds.nasa.gov/datastandards/pds3/standards/sr/Chapter05.pdf)
//! and [Appendix A.20](https://pds.nasa.gov/datastandards/pds3/standards/sr/AppendixA.pdf),
//! [MER Camera Software Interface Specification v4.0, §4](https://pds-imaging.jpl.nasa.gov/documentation/MER_camsis_v4_9-25-07.pdf).

use crate::{CodecError, Limits};
use std::borrow::Cow;
use std::collections::BTreeMap;

pub mod imq;
mod voyager;

/// Which coordinate changes fastest after each sample in the raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandStorage {
    /// Band, line, sample.
    BandSequential,
    /// Line, band, sample.
    LineInterleaved,
    /// Line, sample, band.
    SampleInterleaved,
}

/// Binary representation of each stored sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Encoding {
    U8,
    I16Be,
    I16Le,
    U16Be,
    U16Le,
    F32Le,
    F32Be,
}

impl Encoding {
    fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::F32Be | Self::F32Le => 4,
            _ => 2,
        }
    }
}

/// Camera measurements in file order. The label includes the terminating END line.
#[derive(Debug)]
pub struct Image<'a> {
    pub width: u32,
    pub height: u32,
    /// Number of spectral bands.
    pub bands: u32,
    pub storage: BandStorage,
    pub record_bytes: u32,
    /// Zero-based offset of the first image record (including any prefix).
    pub image_offset: usize,
    /// Offset given by the label. Differs only on verified Voyager ISS products
    /// whose pointer omits the two binary records. Report any difference.
    pub declared_offset: usize,
    /// On Voyager ISS, the non-fill part of each stored row, zero-based and end-exclusive.
    pub voyager_ranges: Option<Vec<std::ops::Range<usize>>>,
    pub line_suffix_bytes: u32,
    /// Reverse sample or line positions only for display, never in the raw array.
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub label: &'a str,
    /// Optional embedded header bytes. VICAR2 camera layouts are cross-checked.
    pub header: &'a [u8],
    /// Significant bits as declared by the product, if present.
    pub sample_bit_mask: Option<u16>,
    /// Stored sentinels such as missing and invalid values, before scaling.
    pub special_constants: Vec<f64>,
    /// Linear conversion for ordinary values: stored * scaling_factor + value_offset.
    pub scaling_factor: f64,
    pub value_offset: f64,
    /// Original number of non-image bytes before each line.
    pub line_prefix_bytes: u32,
    encoding: Encoding,
    raster: Cow<'a, [u8]>,
}

impl<'a> Image<'a> {
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Original sample bytes, without headers, line prefixes or suffixes.
    pub fn raster(&self) -> &[u8] {
        &self.raster
    }

    /// Stored values in file order (see [BandStorage]), without applying a bit mask, offset or scale.
    pub fn samples(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        self.raster.chunks_exact(self.encoding.bytes()).map(|s| match self.encoding {
            Encoding::F32Le => f64::from(f32::from_le_bytes([s[0], s[1], s[2], s[3]])),
            Encoding::F32Be => f64::from(f32::from_be_bytes([s[0], s[1], s[2], s[3]])),
            Encoding::U8 => f64::from(s[0]),
            Encoding::I16Be => f64::from(i16::from_be_bytes([s[0], s[1]])),
            Encoding::I16Le => f64::from(i16::from_le_bytes([s[0], s[1]])),
            Encoding::U16Be => f64::from(u16::from_be_bytes([s[0], s[1]])),
            Encoding::U16Le => f64::from(u16::from_le_bytes([s[0], s[1]])),
        })
    }
}

fn invalid(reason: &str) -> CodecError {
    CodecError::InvalidImage(format!("PDS3: {reason}"))
}

type Fields<'a> = BTreeMap<&'a str, &'a str>;

fn required<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a str, CodecError> {
    fields.get(key).copied().ok_or_else(|| invalid(&format!("missing {key}")))
}

fn number(fields: &Fields<'_>, key: &str) -> Result<u32, CodecError> {
    required(fields, key)?.parse().map_err(|_| invalid(&format!("invalid {key}")))
}

// Both kinds of pointer count from one. A file name or tuple would require a
// separate product and must never trigger filesystem access.
fn offset(value: &str, record: u64) -> Result<u64, CodecError> {
    let (value, unit) = value.strip_suffix("<BYTES>").map_or((value, record), |n| (n.trim_end(), 1));
    value
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| n.checked_mul(unit))
        .ok_or_else(|| invalid("expected an attached image pointer"))
}

fn mask(value: &str, bits: usize) -> Result<u16, CodecError> {
    value
        .strip_prefix("2#")
        .and_then(|s| s.strip_suffix('#'))
        .filter(|s| s.len() == bits && s.bytes().all(|b| matches!(b, b'0' | b'1')))
        .and_then(|s| u16::from_str_radix(s, 2).ok())
        .filter(|&m| m != 0)
        .ok_or_else(|| invalid("invalid sample bit mask"))
}

// Section 5.3.3.2. Only a quoted leaf (optionally with a one-based location).
fn detached_pointer(value: &str) -> Result<(&str, &str), CodecError> {
    let (quoted, position) = if let Some(pair) = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
        let (file, loc) = pair.split_once(',').ok_or_else(|| invalid("expected file and position"))?;
        (file.trim(), loc.trim())
    } else {
        (value, "1")
    };
    let name = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or_else(|| invalid("expected a quoted file name"))?;
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    if name.len() > 255
        || stem.is_empty()
        || name.ends_with('.')
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()))
    {
        return Err(invalid("invalid companion name"));
    }
    Ok((name, position))
}

/// Inspect a detached label without opening files. Resolve the returned name
/// within a trusted set of inputs. Use [decode_detached] to validate the data.
pub fn companion_name(label: &[u8]) -> Result<&str, CodecError> {
    let (_, fields) = parse_label(label, true)?;
    let (name, pos) = detached_pointer(required(&fields, "^IMAGE")?)?;
    offset(pos, u64::from(number(&fields, "RECORD_BYTES")?))?;
    Ok(name)
}

/// Read a single image in a named companion with a trusted whole-file
/// SHA-256. For example, Cassini ISS puts telemetry before the image and
/// a prefix before each row. The returned raster contains only sample bytes.
/// External structure definitions and paths are never opened.
pub fn decode_detached<'a>(label: &'a [u8], name: &str, file: &'a [u8], expected: &[u8; 32], limits: Limits) -> Result<Image<'a>, CodecError> {
    use sha2::{Digest, Sha256};
    let (text, fields) = parse_label(label, true)?;
    if Sha256::digest(file)[..] != expected[..] {
        return Err(invalid("companion SHA-256 mismatch"));
    }
    read_image(text, fields, file, Some(name), limits)
}

/// Decode an attached PDS3 product with explicit label and file record counts,
/// one uncompressed image at the end, and one tightly packed row per fixed
/// record. Accepts an optional contiguous IMAGE_HEADER. The label is limited
/// to 1 MiB. Other objects, detached labels and nonstandard row orders fail.
/// The byte limit applies to the stored sample array, even though it is borrowed.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Image<'_>, CodecError> {
    let (label, fields) = parse_label(bytes, false)?;
    read_image(label, fields, bytes, None, limits)
}

fn read_image<'a>(label: &'a str, fields: Fields<'a>, bytes: &'a [u8], name: Option<&str>, limits: Limits) -> Result<Image<'a>, CodecError> {
    if fields.contains_key("LINE_DISPLAY_DIRECTION") != fields.contains_key("SAMPLE_DISPLAY_DIRECTION") {
        return Err(invalid("incomplete display directions"));
    }
    let width = number(&fields, "LINE_SAMPLES")?;
    let height = number(&fields, "LINES")?;
    let bands = fields.get("BANDS").map(|_| number(&fields, "BANDS")).transpose()?.unwrap_or(1);
    if bands == 0 || (bands > 1 && !fields.contains_key("BAND_STORAGE_TYPE")) {
        return Err(invalid("expected an explicit band layout"));
    }
    let storage = match fields.get("BAND_STORAGE_TYPE").copied() {
        Some("LINE_INTERLEAVED") => BandStorage::LineInterleaved,
        Some("SAMPLE_INTERLEAVED") => BandStorage::SampleInterleaved,
        Some("BAND_SEQUENTIAL") | None => BandStorage::BandSequential,
        _ => return Err(invalid("unsupported band storage")),
    };
    let flip_horizontal = fields.get("SAMPLE_DISPLAY_DIRECTION") == Some(&"LEFT");
    let flip_vertical = fields.get("LINE_DISPLAY_DIRECTION") == Some(&"UP");
    let encoding = match (number(&fields, "SAMPLE_BITS")?, required(&fields, "SAMPLE_TYPE")?) {
        (8, "UNSIGNED_INTEGER" | "MSB_UNSIGNED_INTEGER" | "LSB_UNSIGNED_INTEGER") => Encoding::U8,
        // Cassini ISS uses this spelling for byte images. Require VICAR
        // FORMAT='BYTE' to confirm that these are unsigned samples.
        (8, "SUN_INTEGER") if name.is_some() && fields.get("HEADER_TYPE") == Some(&"VICAR2") => Encoding::U8,
        (16, "MSB_INTEGER" | "SUN_INTEGER") => Encoding::I16Be,
        (16, "LSB_INTEGER") => Encoding::I16Le,
        (16, "MSB_UNSIGNED_INTEGER") => Encoding::U16Be,
        (16, "LSB_UNSIGNED_INTEGER") => Encoding::U16Le,
        (32, "PC_REAL") => Encoding::F32Le,
        (32, "IEEE_REAL") => Encoding::F32Be,
        _ => return Err(invalid("unsupported sample representation")),
    };
    let size = encoding.bytes();
    limits.check_bytes(width, height, size as u64 * u64::from(bands))?;
    let record = u64::from(number(&fields, "RECORD_BYTES")?);
    let records = u64::from(number(&fields, "FILE_RECORDS")?);
    let location = |key: &str| {
        let mut pointer = required(&fields, key)?;
        if let Some(name) = name {
            let (file, position) = detached_pointer(pointer)?;
            if file != name {
                return Err(invalid("data file name mismatch"));
            }
            pointer = position;
        }
        offset(pointer, record)
    };
    let label_end = if name.is_some() { 0 } else { u64::from(number(&fields, "LABEL_RECORDS")?) * record };
    let declared = location("^IMAGE")?;
    let suffix = fields.get("LINE_SUFFIX_BYTES").map(|_| number(&fields, "LINE_SUFFIX_BYTES")).transpose()?.unwrap_or(0);
    let prefix = fields.get("LINE_PREFIX_BYTES").map(|_| number(&fields, "LINE_PREFIX_BYTES")).transpose()?.unwrap_or(0);
    let is_voyager = ["^VICAR_HEADER", "VICAR_HEADER", "^VICAR_EXTENSION_HEADER", "VICAR_EXTENSION_HEADER"].iter().any(|k| fields.contains_key(k));
    let mut voyager_ranges = None;
    let start = if is_voyager {
        if bands != 1
            || suffix != 0
            || storage != BandStorage::BandSequential
            || fields.contains_key("IMAGE_HEADER")
            || fields.contains_key("^IMAGE_HEADER")
            || location("^VICAR_HEADER")? != 0
            || location("^VICAR_EXTENSION_HEADER")? != 803 * 1024
        {
            return Err(invalid("unexpected Voyager header layout"));
        }
        voyager_ranges = Some(voyager::check(&fields, name.ok_or_else(|| invalid("expected Voyager companion"))?, bytes, declared)?);
        3072
    } else {
        declared
    };
    let sample_bit_mask = if is_voyager { Some(255) } else { fields.get("SAMPLE_BIT_MASK").map(|s| mask(s, size * 8)).transpose()? };
    // A CRISM line consists of one fixed record per band. In a single
    // interleaved record all bands share the prefix and suffix instead.
    let samples = u64::from(width) * size as u64;
    let extra = u64::from(prefix) + u64::from(suffix);
    let one_band = storage == BandStorage::BandSequential
        || (storage == BandStorage::LineInterleaved && record == samples + extra && (bands == 1 || extra == 0));
    let (payload, row_count) = if one_band {
        (samples, u64::from(height) * u64::from(bands))
    } else {
        (samples.checked_mul(u64::from(bands)).ok_or_else(|| invalid("row overflow"))?, u64::from(height))
    };
    let end = row_count.checked_mul(record).and_then(|n| start.checked_add(n)).ok_or_else(|| invalid("file size overflow"))?;
    let table = if is_voyager {
        1024
    } else if fields.contains_key("ROWNUM_TABLE") || fields.contains_key("^ROWNUM_TABLE") {
        if !one_band
            || storage != BandStorage::LineInterleaved
            || record == 0
            || extra != 0
            || location("^ROWNUM_TABLE")? != end
            || number(&fields, "ROWNUM_ROWS")? != bands
            || number(&fields, "ROWNUM_BYTES")? != 2
        {
            return Err(invalid("invalid detector row table"));
        }
        (2 * u64::from(bands)).div_ceil(record) * record
    } else {
        0
    };
    // Record counts are u32. Compare against the actual slice before narrowing
    // any offsets or subtracting the raster length.
    if record == 0
        || record.checked_sub(extra) != Some(payload)
        || records * record != bytes.len() as u64
        || end.checked_add(table) != Some(bytes.len() as u64)
        || label_end > MAX_LABEL as u64
        || (name.is_none() && label_end < label.len() as u64)
        || label_end > start
    {
        return Err(invalid("inconsistent image position, row size or file length"));
    }
    let mut header = &bytes[label_end as usize..start as usize];
    let mut binary_records = 0;
    if is_voyager {
        header = &header[..1024];
    } else if fields.contains_key("^IMAGE_HEADER") || fields.contains_key("IMAGE_HEADER") || !header.is_empty() {
        let length = number(&fields, "BYTES")? as usize;
        if location("^IMAGE_HEADER")? != label_end || length == 0 || length > header.len() {
            return Err(invalid("inconsistent embedded header"));
        }
        if length != header.len() {
            if name.is_none() || !header.starts_with(b"LBLSIZE") || !((header.len() - length) as u64).is_multiple_of(record) {
                return Err(invalid("unexpected data before image"));
            }
            binary_records = ((header.len() - length) as u64 / record) as u32;
            header = &header[..length];
        }
    }
    if (fields.contains_key("TELEMETRY_TABLE") || fields.contains_key("^TELEMETRY_TABLE"))
        && (binary_records == 0
            || location("^TELEMETRY_TABLE")? != header.len() as u64
            || number(&fields, "TELEMETRY_ROWS")? != binary_records
            || u64::from(number(&fields, "TELEMETRY_BYTES")?) != record)
    {
        return Err(invalid("inconsistent telemetry records"));
    }
    if (fields.contains_key("LINE_PREFIX_TABLE") || fields.contains_key("^LINE_PREFIX_TABLE"))
        && (prefix == 0
            || location("^LINE_PREFIX_TABLE")? != start
            || u64::from(number(&fields, "PREFIX_ROWS")?) != row_count
            || number(&fields, "PREFIX_BYTES")? != prefix
            || u64::from(number(&fields, "PREFIX_SUFFIX")?) + u64::from(prefix) != record)
    {
        return Err(invalid("inconsistent line prefix table"));
    }
    if !is_voyager && (header.starts_with(b"LBLSIZE") || fields.get("HEADER_TYPE").is_some_and(|v| v.trim_matches('"') == "VICAR2")) {
        if suffix != 0 || storage != BandStorage::BandSequential {
            return Err(invalid("unexpected VICAR band layout"));
        }
        let order = match encoding {
            Encoding::U8 => None,
            Encoding::I16Be => Some("HIGH"),
            Encoding::I16Le => Some("LOW"),
            _ => return Err(invalid("unsupported VICAR sample type")),
        };
        let product = fields.get("PRODUCT_ID").map(|v| v.trim_matches('"'));
        crate::pds_vicar::check(header, width, height, bands, order, product, (prefix, binary_records))?;
    }
    if name.is_none() && !bytes[label.len()..label_end as usize].iter().all(u8::is_ascii_whitespace) {
        return Err(invalid("unexpected data after label"));
    }
    let scalar = |key: &str| {
        fields.get(key).map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| invalid("invalid numeric image field"))).transpose()
    };
    let mut special_constants = Vec::new();
    for key in ["MISSING_CONSTANT", "INVALID_CONSTANT", "NOT_APPLICABLE_CONSTANT", "NULL", "UNKNOWN_CONSTANT", "SATURATION_CONSTANT"] {
        if let Some(mut value) = scalar(key)? {
            let range = match encoding {
                Encoding::U8 => 0.0..=255.0,
                Encoding::I16Be | Encoding::I16Le => -32768.0..=32767.0,
                Encoding::U16Be | Encoding::U16Le => 0.0..=65535.0,
                Encoding::F32Be | Encoding::F32Le => {
                    value = f64::from(value as f32);
                    f64::from(f32::MIN)..=f64::from(f32::MAX)
                }
            };
            if (size != 4 && value.fract() != 0.0) || !range.contains(&value) {
                return Err(invalid("invalid image sentinel"));
            }
            if !special_constants.contains(&value) {
                special_constants.push(value);
            }
        }
    }
    let rows = &bytes[start as usize..end as usize];
    let raster = if extra == 0 {
        Cow::Borrowed(rows)
    } else {
        let mut packed = Vec::with_capacity(rows.len() - extra as usize * row_count as usize);
        for row in rows.chunks_exact(record as usize) {
            packed.extend_from_slice(&row[prefix as usize..row.len() - suffix as usize]);
        }
        Cow::Owned(packed)
    };
    Ok(Image {
        width,
        height,
        bands,
        flip_horizontal,
        flip_vertical,
        label,
        header,
        sample_bit_mask,
        encoding,
        raster,
        line_prefix_bytes: prefix,
        line_suffix_bytes: suffix,
        storage,
        record_bytes: record as u32,
        image_offset: start as usize,
        declared_offset: declared as usize,
        voyager_ranges,
        special_constants,
        scaling_factor: scalar("SCALING_FACTOR")?.unwrap_or(1.0),
        value_offset: scalar("OFFSET")?.unwrap_or(0.0),
    })
}

// Opening quotes count as part of a value. Delimiters and newlines inside
// them are data, even when an IMQ note continues in another record.
fn unquoted(text: &str, mut quote: Option<u8>) -> impl Iterator<Item = (usize, u8)> {
    text.bytes().enumerate().filter(move |&(_, b)| {
        if let Some(q) = quote {
            if q == b {
                quote = None;
            }
            return false;
        }
        if matches!(b, b'"' | b'\'') {
            quote = Some(b);
        }
        true
    })
}

// ODL 12.4.1: a comment ends on the same line. Preserve the entire
// original label, including comments, for offsets and provenance.
fn assignment(input: &str) -> Result<(&str, &str), CodecError> {
    let mut brackets = [0; 16];
    let mut depth = 0;
    let mut started = false;
    for (i, b) in unquoted(input, None) {
        match b {
            b'\n' if started && depth == 0 => return Ok((input[..i].trim(), &input[i + 1..])),
            b'/' if input.as_bytes().get(i + 1) == Some(&b'*') => {
                let (comment, tail) = input[i + 2..].split_once('\n').ok_or_else(|| invalid("incomplete label comment"))?;
                if !started || depth != 0 || !comment.contains("*/") {
                    return Err(invalid("expected a complete value and trailing comment"));
                }
                return Ok((input[..i].trim(), tail));
            }
            b'(' | b'{' if depth < brackets.len() => {
                brackets[depth] = b;
                depth += 1;
            }
            b')' if depth > 0 && brackets[depth - 1] == b'(' => depth -= 1,
            b'}' if depth > 0 && brackets[depth - 1] == b'{' => depth -= 1,
            b'(' | b'{' | b')' | b'}' | b'=' => return Err(invalid("malformed label value")),
            _ => (),
        }
        started |= !b.is_ascii_whitespace();
    }
    Err(invalid("incomplete label value"))
}

const MAX_LABEL: usize = 1 << 20;

enum Scope<'a> {
    File,
    Group(&'a str),
    Object(&'a str),
    Column(&'a str),
    AfterImageFile,
    Housekeeping,
    Ancillary,
    Finished,
}

fn parse_label(bytes: &[u8], detached: bool) -> Result<(&str, Fields<'_>), CodecError> {
    if detached && bytes.len() > MAX_LABEL {
        return Err(invalid("oversized detached label"));
    }
    let prefix = &bytes[..bytes.len().min(MAX_LABEL)];
    let end = prefix.iter().position(|b| !(b.is_ascii_graphic() || b.is_ascii_whitespace() || *b == b' ')).unwrap_or(prefix.len());
    let text = std::str::from_utf8(&prefix[..end]).map_err(|_| invalid("non-ASCII label"))?;
    let mut rest = text;
    let mut fields = Fields::new();
    let mut scope = Scope::File;
    let mut in_file = false;
    loop {
        let (line, tail) = rest.split_once('\n').ok_or_else(|| invalid("incomplete or oversized label"))?;
        // Only classify blank lines and END here. Scan the original
        // assignment below so quotes and offsets remain intact.
        let line = line.split_once("/*").filter(|(_, comment)| comment.contains("*/")).map_or(line, |(head, _)| head).trim();
        if line.is_empty() {
            rest = tail;
            continue;
        }
        if line == "END" && !in_file && matches!(scope, Scope::File | Scope::AfterImageFile | Scope::Finished) {
            if !fields.contains_key("IMAGE") || !fields.contains_key("RECORD_TYPE") {
                return Err(invalid("expected fixed records and an IMAGE object"));
            }
            if detached && (bytes.len() != text.len() || !tail.trim().is_empty() || fields.contains_key("LABEL_RECORDS")) {
                return Err(invalid("expected a standalone detached label"));
            }
            return Ok((&text[..text.len() - tail.len()], fields));
        }
        let (name, input) = rest.split_once('=').filter(|(k, _)| !k.contains('\n')).ok_or_else(|| invalid("expected a label assignment"))?;
        let key = name.trim();
        if key.is_empty() || key.len() > 128 || !key.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"_^:".contains(&b)) {
            return Err(invalid("unsupported keyword syntax"));
        }

        let (value, remaining) = assignment(input)?;
        rest = remaining;
        if fields.is_empty() && (key, value) != ("PDS_VERSION_ID", "PDS3") {
            return Err(CodecError::UnknownFormat);
        }
        let keep = match (&scope, key) {
            // CRISM targeted products wrap the image and row index in one
            // FILE, followed by a separate housekeeping table. Never resolve
            // the housekeeping file or its external column definitions.
            (Scope::File, "OBJECT")
                if detached
                    && !in_file
                    && value == "FILE"
                    && !fields.contains_key("IMAGE")
                    && !fields.contains_key("^IMAGE")
                    && !fields.contains_key("RECORD_TYPE") =>
            {
                in_file = true;
                continue;
            }
            (Scope::File, "END_OBJECT") if in_file && value == "FILE" && fields.contains_key("IMAGE") && fields.contains_key("ROWNUM_TABLE") => {
                scope = Scope::AfterImageFile;
                in_file = false;
                continue;
            }
            (Scope::AfterImageFile, "OBJECT") if value == "FILE" => {
                scope = Scope::Housekeeping;
                continue;
            }
            (Scope::Housekeeping, "^TRDR_HK_TABLE" | "RECORD_TYPE" | "RECORD_BYTES" | "FILE_RECORDS") => continue,
            (Scope::Housekeeping, "OBJECT") if value == "TRDR_HK_TABLE" => {
                scope = Scope::Object(value);
                value
            }
            (Scope::Object("TRDR_HK_TABLE"), "END_OBJECT") if value == "TRDR_HK_TABLE" => {
                scope = Scope::Ancillary;
                continue;
            }
            (Scope::Ancillary, "END_OBJECT") if value == "FILE" => {
                scope = Scope::Finished;
                continue;
            }
            (Scope::AfterImageFile | Scope::Housekeeping | Scope::Ancillary | Scope::Finished, _) => {
                return Err(invalid("unexpected file structure"));
            }
            (Scope::File, "OBJECT") if in_file && value == "ROWNUM_TABLE" => {
                scope = Scope::Object(value);
                value
            }
            (Scope::File, "^ROWNUM_TABLE") if in_file => key,
            (Scope::File, "COMPRESSION_TYPE") if value == "\"NONE\"" => key,
            (Scope::File, "GROUP") => {
                scope = Scope::Group(value);
                continue;
            }
            (Scope::Group(group), "END_GROUP") if *group == value => {
                scope = Scope::File;
                continue;
            }
            (Scope::File, "OBJECT") if matches!(value, "IMAGE" | "IMAGE_HEADER") => {
                scope = Scope::Object(value);
                value
            }
            (Scope::File, "OBJECT")
                if detached && matches!(value, "TELEMETRY_TABLE" | "LINE_PREFIX_TABLE" | "VICAR_HEADER" | "VICAR_EXTENSION_HEADER") =>
            {
                scope = Scope::Object(value);
                value
            }
            (Scope::Object(table @ ("TELEMETRY_TABLE" | "ROWNUM_TABLE")), "OBJECT") if value == "COLUMN" => {
                scope = Scope::Column(table);
                continue;
            }
            (Scope::Column(table), "END_OBJECT") if value == "COLUMN" => {
                scope = Scope::Object(table);
                continue;
            }
            (Scope::Object(object), "END_OBJECT") if *object == value => {
                scope = Scope::File;
                continue;
            }
            (_, "GROUP" | "END_GROUP" | "OBJECT" | "END_OBJECT" | "END") => return Err(invalid("unexpected object or group")),
            (Scope::Group(_) | Scope::Column(_), _) => continue,
            (Scope::Object("TRDR_HK_TABLE"), k) if !k.starts_with('^') || k == "^STRUCTURE" => continue,
            (Scope::Object("ROWNUM_TABLE"), "ROWS") => "ROWNUM_ROWS",
            (Scope::Object("ROWNUM_TABLE"), "ROW_BYTES") => "ROWNUM_BYTES",
            (Scope::Object("ROWNUM_TABLE"), "INTERCHANGE_FORMAT") if value == "\"BINARY\"" => continue,
            (Scope::Object("VICAR_HEADER" | "VICAR_EXTENSION_HEADER"), "INTERCHANGE_FORMAT") if value == "ASCII" => continue,
            (Scope::Object("VICAR_HEADER"), "RECORDS") => "VICAR_RECORDS",
            (Scope::Object("VICAR_HEADER"), "HEADER_TYPE") => "VICAR_TYPE",
            (Scope::Object("VICAR_HEADER"), "BYTES") => "VICAR_BYTES",
            (Scope::Object("VICAR_EXTENSION_HEADER"), "RECORDS") => "EXTENSION_RECORDS",
            (Scope::Object("VICAR_EXTENSION_HEADER"), "HEADER_TYPE") => "EXTENSION_TYPE",
            (Scope::Object("VICAR_EXTENSION_HEADER"), "BYTES") => "EXTENSION_BYTES",
            (Scope::File, "IMAGE_NUMBER" | "SPACECRAFT_ID" | "DATA_SET_ID" | "SOURCE_PRODUCT_ID" | "PRODUCT_TYPE") if detached => key,
            (Scope::File, "^TELEMETRY_TABLE" | "^LINE_PREFIX_TABLE" | "^VICAR_HEADER" | "^VICAR_EXTENSION_HEADER") if detached => key,
            (Scope::Object("TELEMETRY_TABLE"), "ROWS") => "TELEMETRY_ROWS",
            (Scope::Object("TELEMETRY_TABLE"), "ROW_BYTES") => "TELEMETRY_BYTES",
            (Scope::Object("LINE_PREFIX_TABLE"), "ROWS") => "PREFIX_ROWS",
            (Scope::Object("LINE_PREFIX_TABLE"), "ROW_BYTES") => "PREFIX_BYTES",
            (Scope::Object("LINE_PREFIX_TABLE"), "ROW_SUFFIX_BYTES") => "PREFIX_SUFFIX",
            (Scope::Object("TELEMETRY_TABLE" | "LINE_PREFIX_TABLE"), _) => continue,
            (
                Scope::Object("IMAGE"),
                "MISSING_CONSTANT"
                | "INVALID_CONSTANT"
                | "NOT_APPLICABLE_CONSTANT"
                | "NULL"
                | "UNKNOWN_CONSTANT"
                | "SATURATION_CONSTANT"
                | "SCALING_FACTOR"
                | "OFFSET",
            ) => key,
            (Scope::Object("IMAGE"), "LINE_PREFIX_BYTES" | "LINE_SUFFIX_BYTES") => key,
            (Scope::File, "PDS_VERSION_ID" | "RECORD_BYTES" | "FILE_RECORDS" | "LABEL_RECORDS" | "^IMAGE" | "^IMAGE_HEADER") => key,
            (Scope::File, "RECORD_TYPE") if value == "FIXED_LENGTH" => key,
            (Scope::File, "PRODUCT_ID") => key,
            (Scope::Object("IMAGE_HEADER"), "BYTES" | "HEADER_TYPE") => key,
            (Scope::Object("IMAGE"), "LINES" | "LINE_SAMPLES" | "SAMPLE_TYPE" | "SAMPLE_BITS" | "SAMPLE_BIT_MASK") => key,
            (Scope::Object("IMAGE"), "BANDS") => key,
            (Scope::Object("IMAGE"), "BAND_STORAGE_TYPE") => key,
            (Scope::Object("IMAGE"), "INTERCHANGE_FORMAT") if value == "BINARY" => key,
            (Scope::Object("IMAGE_HEADER"), "INTERCHANGE_FORMAT") => continue,
            (Scope::Object("IMAGE"), "LINE_DISPLAY_DIRECTION") if matches!(value, "DOWN" | "UP") => key,
            (Scope::Object("IMAGE"), "SAMPLE_DISPLAY_DIRECTION") if matches!(value, "RIGHT" | "LEFT") => key,
            (
                _,
                "RECORD_TYPE"
                | "ENCODING_TYPE"
                | "COMPRESSION_TYPE"
                | "BANDS"
                | "BAND_STORAGE_TYPE"
                | "INTERCHANGE_FORMAT"
                | "LINE_PREFIX_BYTES"
                | "LINE_SUFFIX_BYTES"
                | "LINE_DISPLAY_DIRECTION"
                | "SAMPLE_DISPLAY_DIRECTION",
            ) => return Err(invalid("unsupported image layout")),
            _ if key.starts_with('^') && key != "^DESCRIPTION" => return Err(invalid("unsupported object pointer")),
            _ => continue,
        };
        if fields.insert(keep, value).is_some() {
            return Err(invalid(&format!("duplicate {keep}")));
        }
    }
}

//! Recover the original measurements in a JPL VICAR image.
//!
//! A spacecraft camera file can carry processing notes after its last row and instrument data
//! before each row. [`decode`] reads one uncompressed BSQ band in file order, keeping those bytes
//! separate from the unsigned BYTE or signed HALF samples. It applies no calibration or display
//! stretch. The flat raster [`crate::Image`] has no signed integer sample type.
//!
//! Based on Robert G. Deen, [The VICAR file format](https://nasa-ammos.github.io/VICAR-DOCS/external/VICAR_file_fmt.pdf)
//! (VICAR 8.0 onwards), “Labels”, “System Labels” and “Image area”.
//!
//! ```
//! # fn read(bytes: &[u8]) -> Result<(), craft_image_codecs::vicar::Error> {
//! use craft_image_codecs::{Limits, vicar};
//! if vicar::matches(bytes) {
//!     let image = vicar::decode(bytes, &Limits::default())?;
//!     if let vicar::Samples::Half(values) = &image.samples {
//!         for row in values.chunks_exact(image.width as usize) {
//!             println!("Lowest signed value on this line: {:?}", row.iter().min());
//!         }
//!     }
//! }
//! # Ok(()) }
//! ```

mod label;

use crate::Limits;
use Error::{LimitExceeded, Malformed, Unsupported};

/// File recognition is separate from layout and data validation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("missing VICAR signature")]
    NotVicar,
    #[error("malformed VICAR image: {0}")]
    Malformed(&'static str),
    #[error("unsupported VICAR image: {0}")]
    Unsupported(&'static str),
    #[error("VICAR limit exceeded: {0}")]
    LimitExceeded(&'static str),
}

/// Measurements in line order, samples running from left to right within a line.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Samples {
    Byte(Vec<u8>),
    /// Includes the older WORD spelling.
    Half(Vec<i16>),
}

/// Decoded measurements and borrowed source metadata.
#[derive(Debug)]
#[non_exhaustive]
pub struct Image<'a> {
    pub width: u32,
    pub height: u32,
    pub samples: Samples,
    /// Complete front label allocation, including any padding.
    pub label: &'a [u8],
    /// Complete continuation allocation if EOL is set.
    pub end_label: Option<&'a [u8]>,
    /// Ordered assignments in both labels. Values retain their original quoting and list syntax.
    /// Only the continuation's own LBLSIZE is omitted.
    pub fields: Vec<(&'a str, &'a str)>,
    /// All binary header records together, empty when NLB is zero.
    pub binary_header: &'a [u8],
    /// Bytes per line including its binary prefix.
    pub record_size: usize,
    /// Bytes before the first sample in each line.
    pub prefix_size: usize,
    records: &'a [u8],
}

impl<'a> Image<'a> {
    /// Fields before the first property or history group. Only these describe the layout.
    pub fn system(&self) -> &[(&'a str, &'a str)] {
        system(&self.fields)
    }

    /// Binary prefix for a zero-based line, empty if NBB is zero. None outside the image.
    pub fn prefix(&self, row: u32) -> Option<&'a [u8]> {
        if row >= self.height {
            return None;
        }
        let start = (row as usize).checked_mul(self.record_size)?;
        self.records.get(start..)?.get(..self.prefix_size)
    }
}

/// Check for an opening `LBLSIZE` and equals sign within the label size limit, regardless of filename.
/// A damaged or unsupported VICAR file can still match.
pub fn matches(bytes: &[u8]) -> bool {
    label::size_prefix(bytes).is_some()
}

/// Read one complete VICAR file. [`Limits`] bound the dimensions and decoded sample buffer.
/// All layout fields must precede the image. Other metadata can continue in the end label.
/// Each label allocation is capped at 16 MiB, with up to 65,536 fields total and 65,536 items
/// in any list. Binary header and prefix bytes are borrowed, never interpreted as samples.
pub fn decode<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Image<'a>, Error> {
    read_image(bytes, limits, true).map(|(image, _)| image)
}

/// Read the declared image at the start of an archive record and return the unparsed remainder.
///
/// Some Galileo camera files contain extra bytes after the image or its continuation label.
/// Preserve the returned slice alongside the measurements. Its contents are not validated and
/// may be significant. Use [`decode`] to require a complete standalone file with no remainder.
/// Both entry points require a complete image, including any declared end label.
pub fn decode_prefix<'a>(bytes: &'a [u8], limits: &Limits) -> Result<(Image<'a>, &'a [u8]), Error> {
    read_image(bytes, limits, false)
}

fn read_image<'a>(bytes: &'a [u8], limits: &Limits, strict: bool) -> Result<(Image<'a>, &'a [u8]), Error> {
    let mut fields = Vec::new();
    let (label, body) = label::read(bytes, &mut fields)?;
    let front_system = system(&fields);
    let system_len = front_system.len();
    let layout = Layout::parse(front_system)?;
    let Layout { width, height, record_size, prefix_size, header_records, eol, encoding } = layout;
    if !label.len().is_multiple_of(record_size) {
        return Err(Malformed("front label is not a whole number of records"));
    }
    limits.check_bytes(width, height, encoding.bytes() as u64).map_err(|_| LimitExceeded("sample dimensions or buffer size"))?;
    let (binary_header, data) = take_records(body, header_records, record_size)?;
    let (records, tail) = take_records(data, height, record_size)?;
    let (end_label, remainder) = if eol {
        let (end, extra) = label::read(tail, &mut fields)?;
        if !end.len().is_multiple_of(record_size) || (strict && !extra.is_empty()) {
            return Err(Malformed("invalid end label extent"));
        }
        // The end label continues the current group. Only assignments still in the system
        // section could change the interpretation of the records we just located.
        if system(&fields)[system_len..].iter().any(|(key, _)| is_layout_key(key)) {
            return Err(Unsupported("layout fields in end label"));
        }
        (Some(end), extra)
    } else {
        if strict && !tail.is_empty() {
            return Err(Malformed("unexplained bytes after image"));
        }
        (None, tail)
    };
    // Only reserve pixel storage after the entire record sequence and labels have been checked.
    let samples = layout.samples(records)?;
    let image = Image { width, height, samples, label, end_label, fields, binary_header, record_size, prefix_size, records };
    Ok((image, remainder))
}

fn take_records(data: &[u8], count: u32, record_size: usize) -> Result<(&[u8], &[u8]), Error> {
    let size = (count as usize).checked_mul(record_size).ok_or(LimitExceeded("record extent overflow"))?;
    data.split_at_checked(size).ok_or(Malformed("truncated binary header or image records"))
}

#[derive(Clone, Copy)]
enum Encoding {
    Byte,
    HalfLow,
    HalfHigh,
}

impl Encoding {
    fn bytes(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::HalfLow | Self::HalfHigh => 2,
        }
    }
}

struct Layout {
    width: u32,
    height: u32,
    record_size: usize,
    prefix_size: usize,
    header_records: u32,
    eol: bool,
    encoding: Encoding,
}

impl Layout {
    fn parse(fields: &[(&str, &str)]) -> Result<Self, Error> {
        let header = System(fields);
        if header.string("TYPE")?.unwrap_or("IMAGE") != "IMAGE" {
            return Err(Unsupported("only TYPE=IMAGE is supported"));
        }
        if header.string("COMPRESS")?.unwrap_or("NONE") != "NONE" {
            return Err(Unsupported("compressed records"));
        }
        if header.integer("DIM")?.unwrap_or(3) != 3 || header.integer("N4")?.unwrap_or(0) != 0 {
            return Err(Unsupported("expected DIM=3 and N4=0"));
        }
        if header.string("ORG")?.unwrap_or("BSQ") != "BSQ" {
            return Err(Unsupported("only band-sequential (BSQ) images are supported"));
        }
        let high = match header.string("INTFMT")?.unwrap_or("LOW") {
            "LOW" => false,
            "HIGH" => true,
            _ => return Err(Malformed("invalid INTFMT")),
        };
        let encoding = match header.string("FORMAT")?.ok_or(Malformed("missing FORMAT"))? {
            "BYTE" => Encoding::Byte,
            "HALF" | "WORD" => {
                if high {
                    Encoding::HalfHigh
                } else {
                    Encoding::HalfLow
                }
            }
            _ => return Err(Unsupported("expected BYTE or HALF samples")),
        };
        let (width, height) = header.dimensions()?;
        let eol = match header.integer("EOL")?.unwrap_or(0) {
            0 => false,
            1 => true,
            _ => return Err(Malformed("invalid EOL flag")),
        };
        // BUFSIZ is obsolete, but mandatory. It does not determine the record stride.
        header.integer("BUFSIZ")?.ok_or(Malformed("missing BUFSIZ"))?;
        let prefix_size = header.integer("NBB")?.unwrap_or(0) as usize;
        let header_records = header.integer("NLB")?.unwrap_or(0);
        let record_size = header.integer("RECSIZE")?.ok_or(Malformed("missing RECSIZE"))? as usize;
        if (width as usize).checked_mul(encoding.bytes()).and_then(|n| n.checked_add(prefix_size)) != Some(record_size) {
            return Err(Malformed("RECSIZE disagrees with NBB, NS or FORMAT"));
        }
        Ok(Self { width, height, record_size, prefix_size, header_records, eol, encoding })
    }

    fn samples(&self, records: &[u8]) -> Result<Samples, Error> {
        // The checked record size includes the prefix plus exactly one line.
        let rows = records.chunks_exact(self.record_size).map(|row| &row[self.prefix_size..]);
        let count = (self.width as usize).checked_mul(self.height as usize).ok_or(LimitExceeded("sample count overflow"))?;
        let allocation = LimitExceeded("cannot reserve sample buffer");
        match self.encoding {
            Encoding::Byte => {
                let mut values = Vec::new();
                values.try_reserve_exact(count).map_err(|_| allocation)?;
                for row in rows {
                    values.extend_from_slice(row);
                }
                Ok(Samples::Byte(values))
            }
            Encoding::HalfLow | Encoding::HalfHigh => {
                let read = if matches!(self.encoding, Encoding::HalfHigh) { i16::from_be_bytes } else { i16::from_le_bytes };
                let mut values = Vec::new();
                values.try_reserve_exact(count).map_err(|_| allocation)?;
                for row in rows {
                    values.extend(row.as_chunks::<2>().0.iter().copied().map(read));
                }
                Ok(Samples::Half(values))
            }
        }
    }
}

fn system<'s, 'a>(fields: &'s [(&'a str, &'a str)]) -> &'s [(&'a str, &'a str)] {
    let end = fields.iter().position(|(key, _)| matches!(*key, "PROPERTY" | "TASK")).unwrap_or(fields.len());
    &fields[..end]
}

fn is_layout_key(key: &str) -> bool {
    matches!(
        key,
        "TYPE"
            | "COMPRESS"
            | "DIM"
            | "N4"
            | "ORG"
            | "INTFMT"
            | "FORMAT"
            | "NS"
            | "NL"
            | "NB"
            | "N1"
            | "N2"
            | "N3"
            | "EOL"
            | "BUFSIZ"
            | "NBB"
            | "NLB"
            | "RECSIZE"
    )
}

struct System<'a>(&'a [(&'a str, &'a str)]);

impl<'a> System<'a> {
    fn get(&self, name: &str) -> Result<Option<&'a str>, Error> {
        let mut entries = self.0.iter().filter(|(key, _)| *key == name);
        let first = entries.next().map(|(_, value)| *value);
        if entries.next().is_some() {
            return Err(Malformed("duplicate system layout field"));
        }
        Ok(first)
    }

    fn integer(&self, name: &str) -> Result<Option<u32>, Error> {
        self.get(name)?.map(|v| v.parse().map_err(|_| Malformed("expected unsigned system integer"))).transpose()
    }

    fn string(&self, name: &str) -> Result<Option<&'a str>, Error> {
        let Some(value) = self.get(name)? else { return Ok(None) };
        let value = value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(value).trim_end_matches(' ');
        if value.is_empty() || !value.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
            return Err(Malformed("expected system identifier"));
        }
        Ok(Some(value))
    }

    fn dimensions(&self) -> Result<(u32, u32), Error> {
        let width = self.integer("NS")?.ok_or(Malformed("missing NS"))?;
        let height = self.integer("NL")?.ok_or(Malformed("missing NL"))?;
        let bands = self.integer("NB")?.ok_or(Malformed("missing NB"))?;
        if width == 0 || height == 0 || bands == 0 {
            return Err(Malformed("empty image dimension"));
        }
        if bands != 1 {
            return Err(Unsupported("multiple bands"));
        }
        for (key, size) in [("N1", width), ("N2", height), ("N3", bands)] {
            if self.integer(key)?.unwrap_or(size) != size {
                return Err(Malformed("inconsistent BSQ dimensions"));
            }
        }
        Ok((width, height))
    }
}

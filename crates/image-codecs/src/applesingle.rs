//! Recover pictures from Macintosh AppleSingle files and AppleDouble pairs.
//!
//! Old Mac disks and archives can keep the main contents (the data fork) and
//! a collection of resources (the resource fork) together or in separate files.
//! An illustration missing from `Map` may survive in its companion `._Map`.
//! Keep both originals. A resource fork needs its own reader to locate pictures.
//!
//! ```
//! use craft_image_codecs::{applesingle, decode_with, DecodeOptions, Image};
//!
//! fn main_picture(header: &[u8], companion: Option<&[u8]>, options: &DecodeOptions)
//!     -> Result<Image, Box<dyn std::error::Error>>
//! {
//!     let file = applesingle::parse(header, companion)?;
//!     let data = file.data_fork.ok_or("missing data fork")?;
//!     Ok(decode_with(data, options)?)
//! }
//! ```
//!
//! Layout from Apple's [A/UX 1.0 release notes] (1987, §5, pp. 5-4 to 5-6)
//! and [AppleSingle/AppleDouble Formats for Foreign Files] (1990, chapters 2–3).
//! [CiderPress II] documents the Mac OS X filler and extended Finder information.
//!
//! [A/UX 1.0 release notes]: https://mirrors.apple2.org.za/www.bitsavers.org/pdf/apple/mac/a_ux/aux_1.0/AUX_1.0_Release_Notes_Nov87.pdf#page=66
//! [AppleSingle/AppleDouble Formats for Foreign Files]: https://nulib.com/library/AppleSingle_AppleDouble.pdf
//! [CiderPress II]: https://ciderpress2.com/formatdoc/AppleSingle-notes.html

/// Where to look for the data fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    AppleSingle,
    AppleDouble,
}

/// Parts of one file. An empty slice means present but empty, while `None` means absent.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct AppleFile<'a> {
    pub format: Format,
    /// Major version, 1 or 2.
    pub version: u16,
    /// The embedded data or the exact bytes supplied by the caller for AppleDouble.
    pub data_fork: Option<&'a [u8]>,
    /// Entire resource file, including its map. No resources are decoded.
    pub resource_fork: Option<&'a [u8]>,
    /// Untrusted bytes in the original encoding. Never use them as a path.
    pub real_name: Option<&'a [u8]>,
    /// Raw entry 9, including any extended attributes.
    pub finder_info: Option<&'a [u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    #[error("unknown AppleSingle or AppleDouble signature")]
    Signature,
    #[error("unsupported AppleSingle or AppleDouble version")]
    Version,
    #[error("AppleSingle cannot take a separate data file")]
    UnexpectedCompanion,
    #[error("AppleDouble header contains a data fork")]
    EmbeddedData,
    #[error("truncated AppleSingle or AppleDouble directory")]
    Truncated,
    #[error("entry points outside the payload area")]
    Bounds,
    #[error("invalid entry ID zero")]
    InvalidId,
    #[error("ambiguous duplicate entry {0}")]
    Duplicate(u32),
    #[error("overlapping AppleSingle or AppleDouble entries")]
    Overlap,
}

/// Read a complete, bounded AppleSingle file or AppleDouble header, in big-endian order.
///
/// For AppleDouble, supply the raw data file if available. Pairing is the caller's
/// decision. No name or path in the header establishes identity or causes file access.
/// The home system or filler field is opaque. Unknown entries are range checked
/// but otherwise ignored. Retain the original header to preserve these entries.
///
/// Absolute offsets may be out of order and gaps are legal. Checking all nonempty
/// spans takes O(n log n) time and at most 65,535 pairs of offsets. Fork bytes
/// are borrowed directly, independent of their size.
pub fn parse<'a>(header: &'a [u8], companion: Option<&'a [u8]>) -> Result<AppleFile<'a>, ParseError> {
    let (fixed, rest) = header.split_at_checked(26).ok_or(ParseError::Truncated)?;
    let format = match &fixed[..4] {
        [0, 5, 0x16, 0] => Format::AppleSingle,
        [0, 5, 0x16, 7] => Format::AppleDouble,
        _ => return Err(ParseError::Signature),
    };
    let version = match &fixed[4..8] {
        [0, v @ (1 | 2), 0, 0] => u16::from(*v),
        _ => return Err(ParseError::Version),
    };
    if format == Format::AppleSingle && companion.is_some() {
        return Err(ParseError::UnexpectedCompanion);
    }
    let mut file = AppleFile { format, version, data_fork: companion, resource_fork: None, real_name: None, finder_info: None };
    let count = usize::from(u16::from_be_bytes([fixed[24], fixed[25]]));
    let table = rest.get(..count * 12).ok_or(ParseError::Truncated)?;
    let payload_start = fixed.len() + table.len();
    let mut spans = Vec::with_capacity(count);
    for descriptor in table.as_chunks::<12>().0 {
        let word = |i: usize| u32::from_be_bytes([descriptor[i], descriptor[i + 1], descriptor[i + 2], descriptor[i + 3]]);
        let id = word(0);
        let start = word(4) as usize;
        let end = start.checked_add(word(8) as usize).ok_or(ParseError::Bounds)?;
        if start < payload_start || end > header.len() {
            return Err(ParseError::Bounds);
        }
        if start != end {
            spans.push((start, end));
        }
        let slot = match id {
            0 => return Err(ParseError::InvalidId),
            1 if format == Format::AppleDouble => return Err(ParseError::EmbeddedData),
            1 => &mut file.data_fork,
            2 => &mut file.resource_fork,
            3 => &mut file.real_name,
            9 => &mut file.finder_info,
            _ => continue,
        };
        if slot.replace(&header[start..end]).is_some() {
            return Err(ParseError::Duplicate(id));
        }
    }
    spans.sort_unstable();
    if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(ParseError::Overlap);
    }
    Ok(file)
}

#[cfg(test)]
mod tests;

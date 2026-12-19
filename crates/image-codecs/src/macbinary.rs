//! Recover pictures from single-file MacBinary transfers.
//!
//! Old Macintosh downloads can hold two parts of one file, called forks. For example,
//! a `.bin` file can contain a PNG in the data fork and an icon in the resource fork.
//! Keep the original transfer when editing the PNG so the other fork survives.
//!
//! Parse the complete transfer, then send just the data fork to the appropriate reader.
//! Neither the suffix nor the stored type proves which image is inside. A resource fork
//! has its own structure and should go to a resource reader.
//!
//! ```
//! use craft_image_codecs::{decode_with, macbinary, DecodeOptions, Image};
//!
//! fn picture(bytes: &[u8], options: &DecodeOptions) -> Result<Image, Box<dyn std::error::Error>> {
//!     let file = macbinary::parse(bytes)?;
//!     Ok(decode_with(file.data_fork, options)?)
//! }
//! ```
//!
//! Sources: [MacBinary II, July 1987](https://files.stairways.com/other/macbinaryii-standard-info.txt)
//! (header table and recognition tests), [MacBinary I first extension and III, December 1996]
//! (comment placement and III header), and [CiderPress II's format notes] (CRC variant
//! and files without final padding).
//!
//! [MacBinary I first extension and III, December 1996]: https://github.com/mietek/theunarchiver/wiki/MacBinarySpecs
//! [CiderPress II's format notes]: https://ciderpress2.com/formatdoc/MacBinary-notes.html

const BLOCK: usize = 128;

/// Header layout of one Macintosh file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Version {
    I,
    II,
    III,
}

/// Original bytes, without transfer padding. Absent parts are empty slices.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct MacBinary<'a> {
    pub version: Version,
    /// Original name in the sender's character set. Never use this as an output path.
    pub name: &'a [u8],
    /// Finder type and creator codes are hints, independent of the file contents.
    pub file_type: [u8; 4],
    pub creator: [u8; 4],
    pub secondary_header: &'a [u8],
    pub data_fork: &'a [u8],
    /// Complete resource file, including its map. No individual resource is decoded.
    pub resource_fork: &'a [u8],
    /// Finder Get Info comment in its original encoding.
    pub comment: &'a [u8],
}

/// Why the bytes could not be read as one MacBinary file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    #[error("invalid single-file MacBinary header")]
    Header,
    #[error("unsupported MacBinary version")]
    Version,
    #[error("MacBinary header checksum mismatch")]
    Checksum,
    #[error("truncated MacBinary transfer")]
    Truncated,
    #[error("unexpected MacBinary padding or trailing bytes")]
    Padding,
}

/// Read a complete single-file transfer without allocating or opening any files.
///
/// I has no checksum. We use the conservative II proposal's checks on reserved
/// bytes and fork lengths for I. II and III require the published writer/minimum
/// pairs and a valid header CRC, which does not cover the fork contents.
/// Intermediate padding is required. The final part may end at EOF or be padded
/// with zeros to the next 128-byte boundary. Folder archives are unsupported.
pub fn parse(bytes: &[u8]) -> Result<MacBinary<'_>, ParseError> {
    let (h, body) = bytes.split_at_checked(BLOCK).ok_or(ParseError::Truncated)?;
    if h[0] != 0 || h[74] != 0 || h[82] != 0 || !(1..=63).contains(&h[1]) {
        return Err(ParseError::Header);
    }
    let name = &h[2..2 + usize::from(h[1])];
    if name.contains(&0) || name.contains(&b':') {
        return Err(ParseError::Header);
    }
    let word = |i: usize| u16::from_be_bytes([h[i], h[i + 1]]);
    let long = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    let data_len = long(83);
    let resource_len = long(87);
    let signature = &h[102..106] == b"mBIN";
    let version = match (h[122], h[123]) {
        (0, 0) => {
            if h[101..126].iter().any(|&b| b != 0) || data_len.max(resource_len) > 0x007f_ffff {
                return Err(ParseError::Header);
            }
            Version::I
        }
        (129, 129) if !signature => Version::II,
        (130, 129) if signature && name.len() <= 31 => Version::III,
        (129 | 130, 129) => return Err(ParseError::Header),
        _ => return Err(ParseError::Version),
    };
    if version != Version::I && crc(&h[..124]) != word(124) {
        return Err(ParseError::Checksum);
    }
    let (secondary_header, body) = section(body, usize::from(word(120)))?;
    let (data_fork, body) = section(body, data_len as usize)?;
    let (resource_fork, body) = section(body, resource_len as usize)?;
    let (comment, tail) = section(body, usize::from(word(99)))?;
    if !tail.is_empty() {
        return Err(ParseError::Padding);
    }
    Ok(MacBinary {
        version,
        name,
        file_type: [h[65], h[66], h[67], h[68]],
        creator: [h[69], h[70], h[71], h[72]],
        secondary_header,
        data_fork,
        resource_fork,
        comment,
    })
}

// Split the remaining slice so section lengths never need to be added together,
// including on 32-bit targets. Only the final nonempty section can omit padding.
fn section(bytes: &[u8], len: usize) -> Result<(&[u8], &[u8]), ParseError> {
    let (part, rest) = bytes.split_at_checked(len).ok_or(ParseError::Truncated)?;
    if rest.is_empty() {
        return Ok((part, rest));
    }
    let (padding, next) = rest.split_at_checked((BLOCK - len % BLOCK) % BLOCK).ok_or(ParseError::Truncated)?;
    if padding.iter().any(|&b| b != 0) {
        return Err(ParseError::Padding);
    }
    Ok((part, next))
}

// CRC-16/XMODEM, most significant bit first.
fn crc(header: &[u8]) -> u16 {
    let mut value = 0u16;
    for &byte in header {
        value ^= u16::from(byte) << 8;
        for _ in 0..8 {
            let feedback = if value & 0x8000 == 0 { 0 } else { 0x1021 };
            value = (value << 1) ^ feedback;
        }
    }
    value
}

#[cfg(test)]
mod tests;

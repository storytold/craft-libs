//! Recover the contents of a BinHex 4.0 mail attachment.
//!
//! Old Macintosh mail and download archives often hold a file as printable
//! text (`.hqx`). A picture can be in the main contents (the data fork) or
//! inside a separate collection of resources (the resource fork). For example,
//! the data fork might be a GIF, with a thumbnail in the resources.
//!
//! Keep the original. This reader checks the transfer and separates the forks.
//! It neither interprets the resource map nor opens nested archives.
//!
//! ```
//! use craft_image_codecs::{binhex, decode_with, DecodeOptions, Image};
//!
//! fn main_picture(text: &[u8], opts: &DecodeOptions) -> Result<Image, Box<dyn std::error::Error>> {
//!     let file = binhex::parse(text, &opts.limits)?;
//!     Ok(decode_with(&file.data_fork, opts)?)
//! }
//! ```
//!
//! [RFC 1741 Appendix A](https://www.rfc-editor.org/rfc/rfc1741#appendix-A)
//! (December 1994) describes the layout and compression. Its printed space
//! after the hyphen is not one of the 64 symbols. See also the [BinHex CRC
//! description](https://docs.python.org/3.10/library/binascii.html#binascii.crc_hqx).

use crate::Limits;

const BANNER: &[u8] = b"(This file must be converted with BinHex 4.0)";
const ALPHABET: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
const MARKER: u8 = 0x90;

/// One verified transfer. Empty forks have length zero.
#[derive(Debug)]
#[non_exhaustive]
pub struct BinHex {
    /// Untrusted bytes in the sender's encoding. Never use this name as a path.
    pub name: Vec<u8>,
    /// Finder hints, independent of the actual contents.
    pub file_type: [u8; 4],
    pub creator: [u8; 4],
    /// All flag bits as transmitted.
    pub flags: u16,
    pub data_fork: Vec<u8>,
    /// Entire resource file, including the map.
    pub resource_fork: Vec<u8>,
}

/// Failure to recover a single complete transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    #[error("expected one colon-delimited BinHex 4.0 transfer")]
    Framing,
    #[error("invalid BinHex character or final bits")]
    Encoding,
    #[error("invalid BinHex run")]
    Run,
    #[error("invalid BinHex name length or version")]
    Header,
    #[error("incomplete BinHex transfer")]
    Truncated,
    #[error("BinHex {0} checksum mismatch")]
    Checksum(&'static str),
    #[error("BinHex forks exceed the allocation limit or available memory")]
    Limit,
    #[error("extra data after the BinHex resource checksum")]
    TrailingData,
}

/// Decode a bounded attachment or its bare `:...:` body. Prose may precede
/// the standard banner. Accept CR, LF and CRLF wrapping at any column, and
/// only whitespace after the closing colon. An earlier colon-delimited body
/// with a verified header is ambiguous. No MIME or mailbox parsing.
///
/// The sum of the two fork lengths must fit `limits.max_alloc`. The name
/// takes at most 63 additional bytes. Bound the input separately and apply
/// the image decoder's own limits when opening a recovered picture.
pub fn parse(text: &[u8], limits: &Limits) -> Result<BinHex, ParseError> {
    let mut input = Reader::new(body(text)?);
    let header = read_header(&mut input)?;
    let n = usize::from(header[0]);
    let (name, fields) = header[1..20 + n].split_at(n);
    let four = |i: usize| [fields[i], fields[i + 1], fields[i + 2], fields[i + 3]];
    let data_len = u32::from_be_bytes(four(11));
    let resource_len = u32::from_be_bytes(four(15));
    if u64::from(data_len) + u64::from(resource_len) > limits.max_alloc {
        return Err(ParseError::Limit);
    }
    let data_fork = input.fork(data_len as usize, "data fork")?;
    let resource_fork = input.fork(resource_len as usize, "resource fork")?;
    if input.repeats != 0 || input.packed()?.is_some() {
        return Err(ParseError::TrailingData);
    }
    Ok(BinHex {
        name: name.to_vec(),
        file_type: four(1),
        creator: four(5),
        flags: u16::from_be_bytes([fields[9], fields[10]]),
        data_fork,
        resource_fork,
    })
}

fn read_header(input: &mut Reader<'_>) -> Result<[u8; 83], ParseError> {
    // Length byte, up to 63 name bytes, then 19 fixed bytes before the CRC.
    let mut header = [0; 83];
    header[0] = input.byte()?;
    let n = usize::from(header[0]);
    if !(1..=63).contains(&n) {
        return Err(ParseError::Header);
    }
    for slot in &mut header[1..20 + n] {
        *slot = input.byte()?;
    }
    input.verify(&header[..20 + n], "header")?;
    if header[1 + n] != 0 {
        return Err(ParseError::Header);
    }
    Ok(header)
}

fn body(text: &[u8]) -> Result<&[u8], ParseError> {
    let mut rest = text;
    let mut lines = text;
    while let Some(end) = lines.iter().position(|&b| matches!(b, b'\r' | b'\n')) {
        let preamble = &text[..text.len() - lines.len()];
        let line = &lines[..end];
        lines = &lines[end + 1..];
        if line.trim_ascii_end() == BANNER {
            // Only fields between colons can be bare transfers. Check each
            // header once, without expanding either fork or pairing prose colons.
            let mut fields = preamble.split(|&b| b == b':');
            fields.next();
            fields.next_back();
            if fields.any(|field| read_header(&mut Reader::new(field)).is_ok()) {
                return Err(ParseError::Framing);
            }
            rest = lines;
            while matches!(rest.first(), Some(b'\r' | b'\n')) {
                rest = &rest[1..];
            }
            break;
        }
    }
    rest.trim_ascii_end().strip_prefix(b":").and_then(|s| s.strip_suffix(b":")).ok_or(ParseError::Framing)
}

// Keep one stream across the header, both forks and all three CRCs. A run
// can span a section boundary, even when one or both forks are empty.
struct Reader<'a> {
    text: std::slice::Iter<'a, u8>,
    bits: u16,
    available: u8,
    last: Option<u8>,
    repeats: u8,
}

impl<'a> Reader<'a> {
    fn new(text: &'a [u8]) -> Self {
        Self { text: text.iter(), bits: 0, available: 0, last: None, repeats: 0 }
    }

    fn packed(&mut self) -> Result<Option<u8>, ParseError> {
        const VALUES: [u8; 256] = {
            let mut table = [u8::MAX; 256];
            let mut i = 0;
            while i < ALPHABET.len() {
                table[ALPHABET[i] as usize] = i as u8;
                i += 1;
            }
            table
        };
        for &symbol in self.text.by_ref() {
            if matches!(symbol, b'\r' | b'\n') {
                continue;
            }
            let value = VALUES[symbol as usize];
            if value == u8::MAX {
                return Err(ParseError::Encoding);
            }
            self.bits = (self.bits << 6) | u16::from(value);
            self.available += 6;
            if self.available >= 8 {
                self.available -= 8;
                return Ok(Some((self.bits >> self.available) as u8));
            }
        }
        // One leftover symbol is impossible. Two or four unused bits must be zero.
        if self.available == 6 || self.bits & ((1 << self.available) - 1) != 0 {
            return Err(ParseError::Encoding);
        }
        Ok(None)
    }

    fn byte(&mut self) -> Result<u8, ParseError> {
        if self.repeats > 0 {
            self.repeats -= 1;
            return self.last.ok_or(ParseError::Run);
        }
        let mut byte = self.packed()?.ok_or(ParseError::Truncated)?;
        if byte == MARKER {
            match self.packed()?.ok_or(ParseError::Truncated)? {
                0 => {}
                1 => return Err(ParseError::Run),
                count => {
                    // Includes the preceding byte and the one returned now.
                    self.repeats = count - 2;
                    byte = self.last.ok_or(ParseError::Run)?;
                }
            }
        }
        self.last = Some(byte);
        Ok(byte)
    }

    fn fork(&mut self, len: usize, part: &'static str) -> Result<Vec<u8>, ParseError> {
        let mut bytes = Vec::new();
        // A tiny, truncated input with a valid header must not reserve gigabytes.
        while bytes.len() < len {
            let chunk = (len - bytes.len()).min(bytes.len().max(4096));
            bytes.try_reserve_exact(chunk).map_err(|_| ParseError::Limit)?;
            for _ in 0..chunk {
                bytes.push(self.byte()?);
            }
        }
        self.verify(&bytes, part)?;
        Ok(bytes)
    }

    fn verify(&mut self, bytes: &[u8], part: &'static str) -> Result<(), ParseError> {
        let stored = u16::from_be_bytes([self.byte()?, self.byte()?]);
        if crc16(bytes) != stored {
            return Err(ParseError::Checksum(part));
        }
        Ok(())
    }
}

// CRC-16/XMODEM, starting from zero independently for each section.
fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 { crc << 1 } else { (crc << 1) ^ 0x1021 };
        }
    }
    crc
}

#[cfg(test)]
mod tests;

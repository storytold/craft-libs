//! ISO/IEC 18181-1:2024, D.2–D.3 and E.2, through the colour space.
//! A channel name uses at most 1071 bytes. Even with 256 extra channels
//! we neither store the names nor concatenate codestream boxes.

use super::{MAX_BOXES, SIGNATURE, be32, is_jxl_container};
use crate::Orientation;
use crate::cr3::box_iter_with_prefix;

/// The image canvas and sample description in a JPEG XL codestream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Header {
    /// Width and height in pixels before orientation, independent of the optional intrinsic size.
    pub stored_size: (u32, u32),
    pub orientation: Orientation,
    pub bits_per_sample: u8,
    pub float_samples: bool,
    /// One for grayscale, three otherwise. Excludes all extra channels.
    pub color_channels: u8,
    pub has_alpha: bool,
    pub animated: bool,
}

impl Header {
    /// Width and height in pixels after applying the codestream orientation.
    pub fn display_size(&self) -> (u32, u32) {
        let (w, h) = self.stored_size;
        if self.orientation.swaps_axes() { (h, w) } else { (w, h) }
    }
}

/// The required JPEG XL header fields are missing, malformed or outside the supported bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderError;

impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid or incomplete JPEG XL header")
    }
}

impl std::error::Error for HeaderError {}

/// Read a bare or boxed JPEG XL header without decoding pixels or inflating metadata.
/// Stops once the sample description is known. Later fields, boxes and frames are not
/// validated. Accepts up to 4096 boxes and Main profile level 10 image dimensions and channel counts.
pub fn header(bytes: &[u8]) -> Result<Header, HeaderError> {
    let mut budget = MAX_BOXES;
    let mut boxes = box_iter_with_prefix(bytes, SIGNATURE.len(), bytes.len(), &mut budget, |kind| matches!(kind, b"jxlc" | b"jxlp"));
    let mut index = 0;
    let bare = (!is_jxl_container(bytes)).then_some(bytes);
    let mut last = bare.is_some();
    // ISO/IEC 18181-2: jxlc is complete, jxlp has a last flag and a 31-bit index.
    let parts = std::iter::from_fn(|| {
        if last {
            return None;
        }
        for b in boxes.by_ref() {
            let body = bytes.get(b.body..b.end)?;
            match &b.kind {
                b"jxlc" => {
                    last = true;
                    return (index == 0).then_some(body);
                }
                b"jxlp" => {
                    let tag = be32(body, 0)?;
                    if tag & 0x7fff_ffff != index {
                        return None;
                    }
                    index += 1;
                    last = tag >> 31 != 0;
                    return body.get(4..);
                }
                _ => {}
            }
        }
        None
    });
    let stream = bare.into_iter().chain(parts).flatten().copied();
    Bits { stream, buffer: 0, available: 0 }.image().ok_or(HeaderError)
}

struct Bits<I> {
    stream: I,
    buffer: u64,
    available: u8,
}

impl<I: Iterator<Item = u8>> Bits<I> {
    // All field widths are fixed by the syntax, at most 32 bits, least significant bit first.
    fn read(&mut self, n: u8) -> Option<u32> {
        while self.available < n {
            self.buffer |= u64::from(self.stream.next()?) << self.available;
            self.available += 8;
        }
        let value = self.buffer & ((1u64 << n) - 1);
        self.buffer >>= n;
        self.available -= n;
        Some(value as u32)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.read(1)? != 0)
    }

    // U32 selects one of four (base, additional bits) pairs with a two-bit selector.
    fn uint(&mut self, choices: [(u32, u8); 4]) -> Option<u32> {
        let (base, n) = choices[self.read(2)? as usize];
        Some(base + self.read(n)?)
    }

    fn enumeration(&mut self) -> Option<u32> {
        self.uint([(0, 0), (1, 0), (2, 4), (18, 6)])
    }

    fn size(&mut self, preview: bool) -> Option<(u32, u32)> {
        let div8 = self.flag()?;
        let dimension = |bits: &mut Self| match (preview, div8) {
            (false, true) => Some(8 * (1 + bits.read(5)?)),
            (false, false) => bits.uint([(1, 9), (1, 13), (1, 18), (1, 30)]),
            (true, true) => Some(8 * bits.uint([(16, 0), (32, 0), (1, 5), (33, 9)])?),
            (true, false) => bits.uint([(1, 6), (65, 8), (321, 10), (1345, 12)]),
        };
        let h = dimension(self)?;
        let ratio = self.read(3)?;
        let w = if ratio == 0 {
            dimension(self)?
        } else {
            let (num, den) = [(1u64, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)][ratio as usize - 1];
            u32::try_from(u64::from(h) * num / den).ok()?
        };
        let max_side = if preview { 4096 } else { 1 << 30 };
        (w <= max_side && h <= max_side && u64::from(w) * u64::from(h) <= 1 << 40).then_some((w, h))
    }

    fn depth(&mut self) -> Option<(u8, bool)> {
        let float = self.flag()?;
        let bits = if float {
            let bits = self.uint([(32, 0), (16, 0), (24, 0), (1, 6)])?;
            let exponent = 1 + self.read(4)?;
            if !(2..=8).contains(&exponent) || !(2..=23).contains(&bits.checked_sub(exponent + 1)?) {
                return None;
            }
            bits
        } else {
            self.uint([(8, 0), (10, 0), (12, 0), (1, 6)]).filter(|&n| n <= 31)?
        };
        Some((bits as u8, float))
    }

    fn extra_is_alpha(&mut self) -> Option<bool> {
        if self.flag()? {
            return Some(true); // default 8-bit alpha
        }
        let kind = self.enumeration()?;
        self.depth()?;
        let shift = self.uint([(0, 0), (3, 0), (4, 0), (1, 3)])?;
        if shift > 6 {
            return None;
        }
        let name_len = self.uint([(0, 0), (0, 4), (16, 5), (48, 10)])?;
        for _ in 0..name_len {
            self.read(8)?;
        }
        match kind {
            0 => {
                self.flag()?; // associated alpha
            }
            2 => {
                // spot colour and solidity
                for _ in 0..4 {
                    self.read(16)?;
                }
            }
            5 => {
                self.uint([(1, 0), (0, 2), (3, 4), (19, 8)])?; // CFA index
            }
            1 | 3 | 4 | 6 | 15 | 16 => {}
            _ => return None,
        }
        Some(kind == 0)
    }

    fn image(&mut self) -> Option<Header> {
        if self.read(16)? != 0x0aff {
            return None;
        }
        let mut header = Header {
            stored_size: self.size(false)?,
            orientation: Orientation::Normal,
            bits_per_sample: 8,
            float_samples: false,
            color_channels: 3,
            has_alpha: false,
            animated: false,
        };
        if self.flag()? {
            // all_default
            return Some(header);
        }
        if self.flag()? {
            // extra_fields
            header.orientation = Orientation::from_exif(1 + self.read(3)? as u16);
            if self.flag()? {
                self.size(false)?; // intrinsic size
            }
            if self.flag()? {
                self.size(true)?;
            }
            header.animated = self.flag()?;
            if header.animated {
                self.uint([(100, 0), (1000, 0), (1, 10), (1, 30)])?;
                self.uint([(1, 0), (1001, 0), (1, 8), (1, 10)])?;
                self.uint([(0, 0), (0, 3), (0, 16), (0, 32)])?;
                self.flag()?; // timecodes
            }
        }
        (header.bits_per_sample, header.float_samples) = self.depth()?;
        self.flag()?; // modular_16bit_buffers
        let extra = self.uint([(0, 0), (1, 0), (2, 4), (1, 12)])?;
        if extra > 256 {
            return None;
        }
        for _ in 0..extra {
            header.has_alpha |= self.extra_is_alpha()?;
        }
        self.flag()?; // xyb_encoded
        if !self.flag()? {
            // non-default colour encoding
            self.flag()?; // want_icc
            header.color_channels = match self.enumeration()? {
                1 => 1,
                0 | 2 | 3 => 3,
                _ => return None,
            };
        }
        Some(header)
    }
}

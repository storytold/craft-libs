//! Samsung private strip encodings, measured from CC0 raw.pixls.us SRWs.
//! V1 (881, 1832, 5365, 6880) and V3 (837, 3668–3671) read little-endian
//! 32-bit words high bit first. 32772 (1190, 3765, 6854) is a continuous
//! MSB-first byte stream of Huffman differences.
use crate::huffman::{Bits, Huffman, diff};
use crate::{RawError, Result};
use craft_tiff::Ifd;

fn bad() -> RawError {
    RawError::Corrupt("invalid Samsung compressed strip".into())
}

// In the raw IFD (separate from the maker note) these tags locate an
// array of little-endian byte offsets relative to the start of the strip.
pub(super) fn row_table<'a>(file: &'a [u8], raw: &Ifd, h: usize) -> Option<&'a [u8]> {
    let start = raw.u32(0xa010)? as usize;
    let size = raw.u32(0xa011)? as usize;
    if size != h.checked_mul(4)? {
        return None;
    }
    file.get(start..start.checked_add(size)?)
}

/// The two word codecs use the same bit order, independent of TIFF byte order.
/// Keep only the current word and its successor, even for a whole V3 strip.
struct Words<'a> {
    src: &'a [u8],
    acc: u64,
    left: u32,
}
impl<'a> Words<'a> {
    fn new(src: &'a [u8]) -> Self {
        Self { src, acc: 0, left: 0 }
    }
    // Requests are at most 15 bits, including signed residuals.
    #[inline]
    fn get(&mut self, n: u32) -> Result<u32> {
        if self.left < n {
            let (word, rest) = self.src.split_first_chunk::<4>().ok_or_else(bad)?;
            self.src = rest;
            self.acc = (self.acc << 32) | u64::from(u32::from_le_bytes(*word));
            self.left += 32;
        }
        self.left -= n;
        Ok(((self.acc >> self.left) as u32) & ((1 << n) - 1))
    }

    /// Each line ends with zero fill to a whole number of 8- or 16-byte units.
    fn align(&mut self, unit: usize) -> Result<()> {
        let n = self.src.len() % unit;
        if self.acc & ((1u64 << self.left) - 1) != 0 || self.src[..n].iter().any(|&v| v != 0) {
            return Err(bad());
        }
        self.src = &self.src[n..];
        self.left = 0;
        Ok(())
    }
}

// Four groups of four signed residuals. Each two-bit command keeps, increments,
// decrements or replaces its group's width. All commands precede all replacements.
fn block(bits: &mut Words<'_>, widths: &mut [u32; 4]) -> Result<[i32; 16]> {
    let commands = bits.get(8)?;
    let mut values = [0; 16];
    for (i, w) in widths.iter_mut().enumerate() {
        *w = match (commands >> (6 - 2 * i)) & 3 {
            0 => *w,
            1 => *w + 1,
            2 => w.checked_sub(1).ok_or_else(bad)?,
            _ => bits.get(4)?,
        };
        if *w > 15 {
            return Err(bad());
        }
    }
    for (chunk, &w) in values.as_chunks_mut::<4>().0.iter_mut().zip(widths.iter()) {
        if w != 0 {
            for v in chunk {
                *v = ((bits.get(w)? << (32 - w)) as i32) >> (32 - w);
            }
        }
    }

    Ok(values)
}

/// V1 predicts even columns from one row up and odd columns from two
/// rows up, or both from the preceding pair. A short final block still
/// carries sixteen residuals, including samples outside the declared width.
pub(super) fn v1(src: &[u8], table: &[u8], w: usize, out: &mut [u16]) -> Result<()> {
    let mut offsets = table.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p) as usize).chain([src.len()]);
    let initial = i32::from(u16::from_le_bytes([src[12], src[13]]));
    let mut start = offsets.next().ok_or_else(bad)?;
    if start != 16 {
        return Err(bad());
    }
    for (y, end) in offsets.enumerate() {
        let row = src.get(start..end).ok_or_else(bad)?;
        if !row.len().is_multiple_of(8) {
            return Err(bad());
        }
        let mut bits = Words::new(row);
        let mut widths = [if y < 2 { 7 } else { 4 }; 4];
        for x in (0..w).step_by(16) {
            let vertical = bits.get(1)? != 0;
            if vertical && y < 2 {
                return Err(bad());
            }
            let v = block(&mut bits, &mut widths)?;
            for g in 0..2 {
                let left = if x == 0 { initial } else { out[y * w + x + g - 2] as i32 };
                for j in 0..8 {
                    let col = x + j * 2 + g;
                    if col >= w {
                        break;
                    }
                    let p = if vertical { out[(y - 1 - g) * w + col] as i32 } else { left };
                    let val = p + v[g * 8 + j];
                    if !(0..=4095).contains(&val) {
                        return Err(bad());
                    }
                    out[y * w + col] = val as u16;
                }
            }
        }
        bits.align(8)?;
        if !bits.src.is_empty() {
            return Err(bad());
        }
        start = end;
    }
    // The coded 2x2 cells are transposed. Restore spatial order only
    // after prediction, which references the untransposed rows.
    for pair in out.chunks_exact_mut(2 * w) {
        for col in (0..w).step_by(2) {
            pair.swap(col + 1, w + col);
        }
    }
    Ok(())
}

// The two frequent six-bit words in the dark margins are zero (110100)
// and a one-bit change (11011 plus sign). Extending the code tree at
// transitions into the active image gives the larger categories. Entries
// are left aligned in twelve bits, indexed by the residual's magnitude class.
fn table() -> Result<Huffman> {
    Huffman::new(&[
        (0xd00, 6),
        (0xd80, 5),
        (0xf00, 4),
        (0xc00, 4),
        (0, 3),
        (0x800, 2),
        (0x400, 2),
        (0x200, 3),
        (0xe00, 4),
        (0xd40, 7),
        (0xd60, 8),
        (0xd70, 9),
        (0xd78, 10),
    ])
}

/// The TIFF pattern in all three 32772 samples is GBRG. Their actual
/// green diagonal differs. Use the closer pair of sites across the same
/// bounded prefix on probe and full decode. Red is on the first row in
/// both measured layouts (checked against the embedded JPEG).
pub(super) fn green_first(samples: &[u16], w: usize) -> bool {
    let mut main = 0u64;
    let mut other = 0u64;
    for rows in samples.chunks_exact(2 * w) {
        for x in (0..w).step_by(2) {
            main += u64::from(rows[x].abs_diff(rows[w + x + 1]));
            other += u64::from(rows[x + 1].abs_diff(rows[w + x]));
        }
    }
    main <= other
}

pub(super) fn prefix_len(w: usize, n: usize) -> usize {
    n.min(w.saturating_mul(128)).min(1 << 20)
}

/// The first two samples predict from the same column two rows up.
/// The rest predict from the previous sample of the same colour.
pub(super) fn huffman(src: &[u8], w: usize, out: &mut [u16], full: bool) -> Result<()> {
    let h = table()?;
    let mut b = Bits::new(src);
    for i in 0..out.len() {
        let p = if i % w >= 2 {
            out[i - 2]
        } else if i >= 2 * w {
            out[i - 2 * w]
        } else {
            0
        };
        let val = i32::from(p) + diff(&mut b, &h).ok_or_else(bad)?;
        if !(0..=4095).contains(&val) {
            if i < 2 {
                return Err(RawError::Unsupported("Samsung compressed raw with unknown initial codes".into()));
            }
            return Err(bad());
        }
        out[i] = val as u16;
    }
    if b.overrun() {
        return Err(bad());
    }
    if full {
        if b.consumed_bits().div_ceil(8) != src.len() {
            return Err(bad());
        }
        let fill = ((8 - b.consumed_bits() % 8) % 8) as u32;
        if b.get(fill) != (1 << fill) - 1 {
            return Err(bad());
        }
    }
    Ok(())
}

/// V3 encodes green first, then red or blue. Mode 7 uses the last
/// same-colour sample before the block. Modes 0..6 predict from a
/// displaced group above. The two intermediate modes average neighbours.
pub(super) fn v3(src: &[u8], w: usize, out: &mut [u16]) -> Result<()> {
    let depth = (src[1] & 15) + 1;
    let normal = src[0] == 0x45;
    let initial = i32::from(u16::from_le_bytes([src[12], src[13]]));
    let limit = (1 << depth) - 1;

    let mut bits = Words::new(&src[16..]);

    for y in 0..out.len() / w {
        let mut widths = [if y < 2 { 7 } else { 4 }; 4];
        let mut mode = 7;
        let mut q = 0i32;
        for x in (0..w).step_by(16) {
            // Normal compression changes the quantizer every four blocks.
            // Lossless omits both the quantizer and the zero-block flag.
            if normal && x % 64 == 0 {
                q = match bits.get(2)? {
                    0 => q,
                    1 => q + 1,
                    2 => q - 1,
                    _ => bits.get(12)? as i32,
                };
                if !(0..=4095).contains(&q) {
                    return Err(bad());
                }
            }
            if bits.get(1)? == 0 {
                mode = bits.get(3)?;
            }
            let v = if normal && bits.get(1)? != 0 { [0; 16] } else { block(&mut bits, &mut widths)? };
            for g in 0..2 {
                let parity = g ^ (y % 2);
                let left = if x == 0 { initial } else { out[y * w + x + parity - 2] as i32 };
                for j in 0..8 {
                    let col = x + 2 * j + parity;
                    let p = if mode == 7 {
                        left
                    } else {
                        let above = y.checked_sub(g + 1).ok_or_else(bad)?;
                        let offset = [-2, -1, -1, 0, 0, 1, 2][mode as usize];
                        let phase = if g == 0 { 1 - parity } else { parity };
                        let source = (x + 2 * j + phase).checked_add_signed(offset * 2).ok_or_else(bad)?;
                        let average = mode == 2 || mode == 4;
                        if source >= w || (average && source + 2 >= w) {
                            return Err(bad());
                        }
                        let k = above * w + source;
                        let a = i32::from(out[k]);
                        if average { (a + i32::from(out[k + 2]) + 1) >> 1 } else { a }
                    };
                    // The midpoint of the quantization interval. Only the
                    // quantized variant can cross a sample rail by rounding.
                    let val = p + v[g * 8 + j] * (2 * q + 1) + q;
                    if !normal && !(0..=limit).contains(&val) {
                        return Err(bad());
                    }
                    out[y * w + col] = val.clamp(0, limit) as u16;
                }
            }
        }
        bits.align(16)?;
    }
    if !bits.src.is_empty() {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests;

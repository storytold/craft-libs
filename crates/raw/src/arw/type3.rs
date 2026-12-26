//! Sony 32767, raw IFD 0x7000 = 3. See docs/arw-type3.md and the
//! independent recovery script there for the code and traversal evidence.
use super::{BLACK_LEVEL, Ifd, ImageInfo, Layout, Limits, Mode, RawError, Result, photometric, t};
use crate::huffman::{Bits, Huffman, diff};

pub(super) fn black(sr2: &crate::sr2::SubIfd) -> Option<f32> {
    // Unlike the 14-bit path these levels include zero.
    let values = sr2.shorts(BLACK_LEVEL)?;
    (values.len() == 4 && values.iter().all(|&v| v == values[0] && (0.0..4095.0).contains(&v))).then(|| values[0] as f32)
}

fn codes() -> Result<Huffman> {
    // Left align each category prefix in the shared 12-bit lookup.
    // After the four short codes, category n has n-2 zeros and a one.
    let mut table = [(0u16, 0u8); 13];
    table[..4].copy_from_slice(&[(0b011 << 9, 3), (0b11 << 10, 2), (0b10 << 10, 2), (0b010 << 9, 3)]);
    for (n, entry) in table.iter_mut().enumerate().skip(4) {
        *entry = (1 << (13 - n), n as u8 - 1);
    }
    Huffman::new(&table)
}

/// Check cardinalities before ImageInfo copies arrays and builds chunk descriptors.
/// The generic TIFF reader normalizes a zero sample count to one.
pub(super) fn check_directory(raw: &Ifd) -> Result<()> {
    for tag in [t::STRIP_OFFSETS, t::STRIP_BYTE_COUNTS, t::BITS_PER_SAMPLE] {
        if raw.value(tag).is_none_or(|v| v.count() != 1) {
            return Err(RawError::Corrupt("expected one Sony type 3 strip and sample precision".into()));
        }
    }
    for tag in [t::SAMPLES_PER_PIXEL, t::PREDICTOR, t::PLANAR_CONFIGURATION, t::SAMPLE_FORMAT] {
        if let Some(v) = raw.value(tag)
            && (v.count() != 1 || v.get_u64(0) != Some(1))
        {
            return Err(RawError::Corrupt("invalid Sony type 3 sample layout".into()));
        }
    }
    Ok(())
}

pub(super) fn decode(src: &[u8], info: &ImageInfo, mode: Mode, limits: &Limits) -> Result<Vec<u16>> {
    let (w, h) = (info.width as usize, info.height as usize);
    if info.photometric != photometric::CFA
        || info.bits_per_sample != [12]
        || info.samples_per_pixel != 1
        || info.sample_format != 1
        || !matches!(info.layout, Layout::Strips { rows_per_strip } if rows_per_strip >= info.height)
        || info.offsets.len() != 1
        || info.byte_counts != [src.len() as u64]
        || !h.is_multiple_of(2)
    {
        return Err(RawError::Corrupt("invalid Sony type 3 strip layout".into()));
    }
    let n = w.checked_mul(h).filter(|&n| n > 0 && n <= limits.samples() && n <= isize::MAX as usize / 2).ok_or(RawError::Limit("image too large"))?;
    // Every symbol costs 3..23 bits. Check even a headers-only probe
    // against impossible sizes before allocating. Reserve lookahead in Bits.
    let count = w as u64 * (h as u64 + 8);
    let size = src.len() as u64 * 8;
    if !src.len().is_multiple_of(4)
        || src.len() > usize::MAX / 8 - 16
        || size < (count * 3 + 24).next_multiple_of(32)
        || size > (count * 23 + 24).next_multiple_of(32)
    {
        return Err(RawError::Corrupt("invalid Sony type 3 strip length".into()));
    }
    if mode == Mode::Header {
        return Ok(Vec::new());
    }
    let tree = codes()?;
    let mut bits = Bits::new(src);
    let mut out = vec![0; n];
    let mut predictor = 0i32;
    for x in (0..w).rev() {
        for parity in 0..2 {
            // Four extra samples in each pass advance the same predictor
            // but are outside the TIFF image rectangle.
            for y in (parity..h + 8).step_by(2) {
                predictor += diff(&mut bits, &tree).ok_or_else(|| RawError::Corrupt("invalid Sony type 3 prefix".into()))?;
                if !(0..4096).contains(&predictor) {
                    return Err(RawError::Corrupt("Sony type 3 sample outside 12 bits".into()));
                }
                if y < h {
                    out[y * w + x] = predictor as u16;
                }
            }
        }
    }
    // 23 zeros and a one, then just enough zero bits for word alignment.
    // Bits supplies zero lookahead, so check actual consumption too.
    if bits.get(24) != 1
        || bits.overrun()
        || bits.consumed_bits().next_multiple_of(32) != src.len() * 8
        || bits.get((src.len() * 8 - bits.consumed_bits()) as u32) != 0
    {
        return Err(RawError::Corrupt("invalid Sony type 3 end marker or padding".into()));
    }
    Ok(out)
}

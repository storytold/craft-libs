//! Snappy raw (unframed) compression, written from the public Snappy format description: a varint
//! of the uncompressed length, then literal and copy elements. Hap video (`craft-video`) uses it as
//! the second-stage compressor of its texture data.
//!
//! - [`decompress`] expands a stream to the length the caller expects, checked before anything
//!   is allocated; a damaged stream is an error, never a panic.
//! - [`uncompressed_len`] reads the length a stream declares.
//! - [`compress`] writes a stream: greedy matching over a hash of four bytes. The format's length
//!   holds at most 4 GiB less one byte, so longer input is an error.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Why a stream couldn't be expanded or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The stream is cut short, or an element in it is out of range.
    #[error("Snappy data is damaged")]
    Damaged,
    /// The stream declares another length than the caller expects.
    #[error("Snappy data expands to {found} bytes, expected {expected}")]
    Length { found: u64, expected: usize },
    /// There isn't room in memory for the `expected` bytes.
    #[error("Snappy data expands to {expected} bytes, more than there is memory for")]
    TooLarge { expected: usize },
    /// The input to [`compress`] is longer than a stream's length can say.
    #[error("{len} bytes are more than a Snappy stream holds (4 GiB less one byte)")]
    TooLong { len: usize },
}

/// Decompress `src`, which must expand to exactly `expected` bytes. The length in the preamble is
/// checked before anything is allocated, so a hostile stream cannot ask for more than `expected`.
pub fn decompress(src: &[u8], expected: usize) -> Result<Vec<u8>, Error> {
    let bad = || Error::Damaged;
    // The varint preamble.
    let (mut len, mut shift, mut pos) = (0u64, 0u32, 0usize);
    loop {
        let b = *src.get(pos).ok_or_else(bad)?;
        pos += 1;
        len |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(bad());
        }
    }
    // The format's length holds at most 4 GiB less one byte; more is damage, whatever the caller
    // expects, and is refused before anything is reserved.
    if u32::try_from(len).is_err() {
        return Err(bad());
    }
    if len != expected as u64 {
        return Err(Error::Length { found: len, expected });
    }
    // A failed reservation is an error, where `with_capacity` would panic past `isize::MAX`
    // (2 GiB on a 32-bit target) or abort when the allocation fails.
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(expected).map_err(|_| Error::TooLarge { expected })?;
    while pos < src.len() {
        let tag = src[pos];
        pos += 1;
        match tag & 3 {
            0 => {
                let mut n = usize::from(tag >> 2);
                if n >= 60 {
                    let extra = n - 59;
                    let bytes = src.get(pos..pos + extra).ok_or_else(bad)?;
                    n = bytes.iter().rev().fold(0usize, |a, &b| (a << 8) | usize::from(b));
                    pos += extra;
                }
                // Four extra bytes can hold `usize::MAX` on a 32-bit target.
                n = n.checked_add(1).ok_or_else(bad)?;
                let lit = src.get(pos..pos.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
                if out.len() + n > expected {
                    return Err(bad());
                }
                out.extend_from_slice(lit);
                pos += n;
            }
            kind => {
                let (n, offset) = match kind {
                    1 => {
                        let b = *src.get(pos).ok_or_else(bad)?;
                        pos += 1;
                        (4 + usize::from((tag >> 2) & 7), (usize::from(tag >> 5) << 8) | usize::from(b))
                    }
                    2 => {
                        let b = src.get(pos..pos + 2).ok_or_else(bad)?;
                        pos += 2;
                        (usize::from(tag >> 2) + 1, usize::from(u16::from_le_bytes([b[0], b[1]])))
                    }
                    _ => {
                        let b = src.get(pos..pos + 4).ok_or_else(bad)?;
                        pos += 4;
                        (usize::from(tag >> 2) + 1, u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
                    }
                };
                if offset == 0 || offset > out.len() || out.len() + n > expected {
                    return Err(bad());
                }
                // Copies may overlap their own output, so go byte by byte.
                let start = out.len() - offset;
                for i in 0..n {
                    let b = out[start + i];
                    out.push(b);
                }
            }
        }
    }
    if out.len() != expected {
        return Err(bad());
    }
    Ok(out)
}

/// The uncompressed length a Snappy stream declares, or `None` if the length is cut short or more
/// than the format's 4 GiB less one byte.
pub fn uncompressed_len(src: &[u8]) -> Option<usize> {
    let (mut len, mut shift) = (0u64, 0u32);
    for &b in src.iter().take(5) {
        len |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return u32::try_from(len).ok().and_then(|n| usize::try_from(n).ok());
        }
        shift += 7;
    }
    None
}

fn push_literal(out: &mut Vec<u8>, lit: &[u8]) {
    let mut rest = lit;
    while !rest.is_empty() {
        let n = rest.len().min(1 << 24);
        let (now, later) = rest.split_at(n);
        let m = n - 1;
        if m < 60 {
            out.push((m as u8) << 2);
        } else if m < 1 << 8 {
            out.extend_from_slice(&[60 << 2, m as u8]);
        } else if m < 1 << 16 {
            out.extend_from_slice(&[61 << 2, m as u8, (m >> 8) as u8]);
        } else {
            out.extend_from_slice(&[62 << 2, m as u8, (m >> 8) as u8, (m >> 16) as u8]);
        }
        out.extend_from_slice(now);
        rest = later;
    }
}

fn push_copy(out: &mut Vec<u8>, offset: usize, mut len: usize) {
    while len > 0 {
        // Copies of 4 to 11 bytes at offsets below 2048 take two bytes; the rest take three.
        let n = if len >= 68 {
            64
        } else if len > 64 {
            60
        } else {
            len
        };
        if (4..=11).contains(&n) && offset < 2048 {
            out.push(1 | (((n - 4) as u8) << 2) | (((offset >> 8) as u8) << 5));
            out.push(offset as u8);
        } else {
            out.push(2 | (((n - 1) as u8) << 2));
            out.extend_from_slice(&(offset as u16).to_le_bytes());
        }
        len -= n;
    }
}

/// Compress `src` into a Snappy stream: greedy matching over a hash of four bytes, offsets up to
/// 64 KiB. Input of 4 GiB or more is [`Error::TooLong`]: the format's length can't say it, and
/// other decoders refuse such a stream.
pub fn compress(src: &[u8]) -> Result<Vec<u8>, Error> {
    if u32::try_from(src.len()).is_err() {
        return Err(Error::TooLong { len: src.len() });
    }
    let mut out = Vec::with_capacity(src.len() / 2 + 16);
    let mut n = src.len();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
    const BITS: u32 = 15;
    let mut table = vec![usize::MAX; 1 << BITS];
    let hash = |i: usize| -> usize {
        let v = u32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]);
        (v.wrapping_mul(0x1E35_A7BD) >> (32 - BITS)) as usize
    };
    let (mut i, mut lit_start) = (0usize, 0usize);
    while i + 4 <= src.len() {
        let h = hash(i);
        let cand = table[h];
        table[h] = i;
        if cand != usize::MAX && i - cand <= 65535 && src[cand..cand + 4] == src[i..i + 4] {
            let mut len = 4;
            while i + len < src.len() && src[cand + len] == src[i + len] {
                len += 1;
            }
            push_literal(&mut out, &src[lit_start..i]);
            push_copy(&mut out, i - cand, len);
            i += len;
            lit_start = i;
        } else {
            i += 1;
        }
    }
    push_literal(&mut out, &src[lit_start..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_assorted_data() {
        let mut seed = 1u32;
        let mut noise = Vec::new();
        for _ in 0..5000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            noise.push(seed as u8);
        }
        let cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![7],
            vec![1, 2, 3],
            vec![0; 100_000],
            (0..70_000u32).map(|i| (i % 251) as u8).collect(),
            noise.clone(),
            [noise.clone(), noise].concat(),
            b"abcabcabcabcabcabcabcabcabcabcabcabcabcabcabc".repeat(20),
        ];
        for data in cases {
            let packed = compress(&data).expect("compress");
            assert_eq!(decompress(&packed, data.len()).expect("decompress"), data, "len {}", data.len());
        }
    }

    #[test]
    fn repetitive_data_gets_smaller() {
        assert!(compress(&vec![5u8; 50_000]).expect("compress").len() < 3_000);
    }

    #[test]
    fn decodes_the_format_description_forms() {
        // A literal, then a 1-byte-offset copy that overlaps its own output.
        let s = [9, 0x0C, b'a', b'b', b'c', b'd', 0b0000_0101, 4];
        // "abcd" + copy len 4+... : length field (5>>2)&7 = 1 -> 5 bytes, offset 4 -> total 9.
        assert_eq!(decompress(&s, 9).expect("decode"), b"abcdabcda");
        // A literal of 61 bytes uses the extra-length form.
        let mut s = vec![61, 60 << 2, 60];
        s.extend_from_slice(&[3; 61]);
        assert_eq!(decompress(&s, 61).expect("decode"), vec![3; 61]);
    }

    #[test]
    fn hostile_streams_are_errors() {
        // Wrong length in the preamble.
        assert!(decompress(&[5, 0x00, b'x'], 10).is_err());
        // Copy before any output.
        assert!(decompress(&[4, 0b0000_0001, 1], 4).is_err());
        // Offset of zero.
        assert!(decompress(&[8, 0x0C, b'a', b'b', b'c', b'd', 0b0000_0001, 0], 8).is_err());
        // Literal longer than the stream.
        assert!(decompress(&[4, 0x0C, b'a'], 4).is_err());
        // Overlong varint.
        assert!(decompress(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01], 0).is_err());
        // A literal length of 2^32 - 1 in four extra bytes, the most a 32-bit `usize` holds.
        assert!(decompress(&[0, 0xFC, 0xFF, 0xFF, 0xFF, 0xFF], 0).is_err());
        // A declared 2 GiB, more than a 32-bit target can reserve.
        #[cfg(target_pointer_width = "32")]
        assert_eq!(decompress(&[0x80, 0x80, 0x80, 0x80, 0x08], 1 << 31), Err(Error::TooLarge { expected: 1 << 31 }));
        // Output past the stated length.
        assert!(decompress(&[2, 0x0C, b'a', b'b', b'c', b'd'], 2).is_err());
        // Too short.
        assert!(decompress(&[4, 0x00, b'a'], 4).is_err());
        assert!(decompress(&[], 0).is_err());
    }

    #[test]
    fn declared_lengths_past_the_format_limit_are_damaged() {
        // 2^32 - 1, the most a stream's length holds, and 2^32, one more.
        let (most, past) = ([0xFF, 0xFF, 0xFF, 0xFF, 0x0F], [0x80, 0x80, 0x80, 0x80, 0x10]);
        assert_eq!(uncompressed_len(&most), usize::try_from(u32::MAX).ok());
        assert_eq!(uncompressed_len(&past), None);
        // Damaged whatever the caller expects, not a length mismatch.
        assert_eq!(decompress(&past, 0), Err(Error::Damaged));
    }
}

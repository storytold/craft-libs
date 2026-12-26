//! Structural checks after decoding. The decoder verifies CRCs, Block Checks
//! and LZMA coding. Field references are to the .xz format, version 1.2.1.
use super::{Result, State, invalid};

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (field, rest) = data.split_at_checked(size).ok_or_else(|| invalid("truncated XZ field"))?;
    *data = rest;
    Ok(field)
}

fn byte(data: &mut &[u8]) -> Result<u8> {
    let (&value, rest) = data.split_first().ok_or_else(|| invalid("truncated XZ byte"))?;
    *data = rest;
    Ok(value)
}

// Section 1.2 requires a minimal representation with at most 63 bits.
fn vli(data: &mut &[u8]) -> Result<u64> {
    let mut n = 0;
    for shift in (0..63).step_by(7) {
        let b = byte(data)?;
        if shift != 0 && b == 0 {
            return Err(invalid("noncanonical XZ integer"));
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Ok(n);
        }
    }
    Err(invalid("oversized XZ integer"))
}

fn padding(data: &mut &[u8], size: usize) -> Result<()> {
    if take(data, (4 - size % 4) % 4)?.iter().any(|&b| b != 0) {
        return Err(invalid("nonzero XZ padding"));
    }
    Ok(())
}

// Only the last filter changes length, so the sum of LZMA2 chunk
// lengths is also the uncompressed size after undoing BCJ and Delta.
fn filters(header: &mut &[u8], last: u8) -> Result<()> {
    for position in 0..=last {
        let id = vli(header)?;
        let len = usize::try_from(vli(header)?).map_err(|_| invalid("oversized XZ properties"))?;
        let properties = take(header, len)?;
        let valid = match (position == last, id, properties) {
            (true, 0x21, [0..=40]) | (false, 3, [_]) | (false, 4..=11, []) => true,
            (false, 4..=11, [low, _, _, _]) => {
                // All BCJ alignments in section 5.3.2 divide 256.
                let alignment = match id {
                    4 => 1,
                    6 => 16,
                    8 | 11 => 2,
                    _ => 4,
                };
                low % alignment == 0
            }
            _ => false,
        };
        if !valid {
            return Err(invalid("invalid XZ filter chain or properties"));
        }
    }
    if header.iter().any(|&b| b != 0) {
        return Err(invalid("nonzero XZ header padding"));
    }
    Ok(())
}

fn chunk_len(data: &mut &[u8]) -> Result<usize> {
    Ok(usize::from(u16::from_be_bytes([byte(data)?, byte(data)?])) + 1)
}

// Read packet framing only. The decoder already validated reset transitions,
// range coding and the LZMA properties byte inside compressed packets.
fn lzma2(data: &mut &[u8], ctl: &State<'_>) -> Result<u64> {
    let mut size = 0u64;
    loop {
        ctl.check()?;
        let control = byte(data)?;
        let (packed, plain) = match control {
            0 => return Ok(size),
            1 | 2 => {
                let n = chunk_len(data)?;
                (n, n)
            }
            128..=255 => {
                let plain = (usize::from(control & 31) << 16) + chunk_len(data)?;
                let packed = chunk_len(data)?;
                if control & 64 != 0 {
                    byte(data)?;
                }
                (packed, plain)
            }
            _ => return Err(invalid("reserved LZMA2 control")),
        };
        take(data, packed)?;
        size = size.checked_add(plain as u64).ok_or_else(|| invalid("XZ block size overflow"))?;
    }
}

fn block(data: &mut &[u8], check: usize, ctl: &State<'_>) -> Result<(u64, u64)> {
    let units = byte(data)?;
    if units == 0 {
        return Err(invalid("expected XZ block"));
    }
    let header_size = (usize::from(units) + 1) * 4;
    let mut header = take(data, header_size - 5)?;
    take(data, 4)?; // Header CRC
    let flags = byte(&mut header)?;
    if flags & 0x3c != 0 {
        return Err(invalid("reserved XZ block flags"));
    }
    let packed = (flags & 64 != 0).then(|| vli(&mut header)).transpose()?;
    let plain = (flags & 128 != 0).then(|| vli(&mut header)).transpose()?;
    filters(&mut header, flags & 3)?;

    let start = data.len();
    let size = lzma2(data, ctl)?;
    let compressed = start - data.len();
    if packed.is_some_and(|n| n != compressed as u64) || plain.is_some_and(|n| n != size) {
        return Err(invalid("XZ block size mismatch"));
    }
    padding(data, compressed)?;
    take(data, check)?;
    // All three lengths are disjoint portions of the original slice.
    Ok(((header_size + compressed + check) as u64, size))
}

pub(super) fn validate_envelope(mut bytes: &[u8], inflated: usize, ctl: &State<'_>) -> Result<()> {
    let mut remaining = inflated as u64;
    loop {
        ctl.check()?;
        if take(&mut bytes, 6)? != b"\xfd7zXZ\0" {
            return Err(invalid("invalid XZ stream magic"));
        }
        let flags = take(&mut bytes, 2)?;
        let check = match flags {
            [0, 0] => 0,
            [0, 1] => 4,
            [0, 4] => 8,
            [0, 10] => 32,
            _ => return Err(invalid("invalid XZ stream flags")),
        };
        take(&mut bytes, 4)?; // Stream Header CRC

        // Locate the Index independently of its records. Replay the bounded
        // Block region alongside it for exact, ordered comparisons in O(1) space.
        let mut start = bytes;
        while bytes.first() != Some(&0) {
            block(&mut bytes, check, ctl)?;
        }
        let block_len = start.len() - bytes.len();
        let mut blocks = take(&mut start, block_len)?;
        let index_start = bytes.len();
        byte(&mut bytes)?;
        let count = vli(&mut bytes)?;
        for _ in 0..count {
            let record = (vli(&mut bytes)?, vli(&mut bytes)?);
            if record != block(&mut blocks, check, ctl)? {
                return Err(invalid("XZ index record mismatch"));
            }
            remaining = remaining.checked_sub(record.1).ok_or_else(|| invalid("XZ inflated size mismatch"))?;
        }
        if !blocks.is_empty() {
            return Err(invalid("missing XZ index records"));
        }
        let index_len = index_start - bytes.len();
        padding(&mut bytes, index_len)?;
        take(&mut bytes, 4)?; // Index CRC
        let backward = (index_start - bytes.len()) / 4 - 1;
        take(&mut bytes, 4)?; // Footer CRC
        let stored = u32::try_from(backward).map_err(|_| invalid("oversized XZ index"))?;
        if take(&mut bytes, 4)? != stored.to_le_bytes() || take(&mut bytes, 2)? != flags || take(&mut bytes, 2)? != b"YZ" {
            return Err(invalid("invalid XZ footer or backward size"));
        }
        while bytes.starts_with(&[0; 4]) {
            ctl.check()?;
            take(&mut bytes, 4)?;
        }
        if bytes.is_empty() {
            break;
        }
    }
    if remaining != 0 {
        return Err(invalid("XZ inflated size mismatch"));
    }
    Ok(())
}

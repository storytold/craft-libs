//! The OBUs of a chunk (5.3), and an MSB-first bit reader for their headers and the uncompressed frame
//! header (4.10 descriptors).

use crate::av1::decode::header::SequenceHeader;
use crate::av1::decode::{Error, Result};

#[derive(Clone)]
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    /// Position in bits.
    pos: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        BitReader { data, pos: 0 }
    }

    pub fn byte_pos(&self) -> usize {
        self.pos.div_ceil(8)
    }

    #[inline]
    pub fn bit(&mut self) -> Result<u32> {
        let byte = *self.data.get(self.pos >> 3).ok_or(Error::Truncated)?;
        let b = (byte >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        Ok(b as u32)
    }

    /// `f(n)`, n ≤ 32.
    pub fn f(&mut self, n: u32) -> Result<u32> {
        let mut x: u64 = 0;
        for _ in 0..n {
            x = (x << 1) | self.bit()? as u64;
        }
        Ok(x as u32)
    }

    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.bit()? == 1)
    }

    /// `uvlc()`
    pub fn uvlc(&mut self) -> Result<u32> {
        let mut leading = 0u32;
        while self.bit()? == 0 {
            leading += 1;
            if leading > 40 {
                return Err(Error::Invalid("uvlc"));
            }
        }
        if leading >= 32 {
            return Ok(u32::MAX);
        }
        let v = self.f(leading)?;
        Ok(v + ((1u64 << leading) - 1) as u32)
    }

    /// `su(n)`
    pub fn su(&mut self, n: u32) -> Result<i32> {
        let v = self.f(n)? as i64;
        let sign = 1i64 << (n - 1);
        Ok(if v & sign != 0 { (v - 2 * sign) as i32 } else { v as i32 })
    }

    /// `ns(n)`
    pub fn ns(&mut self, n: u32) -> Result<u32> {
        if n <= 1 {
            return Ok(0);
        }
        let w = 32 - n.leading_zeros(); // FloorLog2(n) + 1
        let m = (1u32 << w) - n;
        let v = self.f(w - 1)?;
        if v < m {
            return Ok(v);
        }
        let extra = self.bit()?;
        Ok((v << 1) - m + extra)
    }

    /// `byte_alignment()`
    pub fn byte_align(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }
}

/// Read a leb128 from a byte slice; returns (value, bytes used).
pub(crate) fn leb128(data: &[u8]) -> Result<(u64, usize)> {
    let mut v = 0u64;
    for i in 0..8 {
        let b = *data.get(i).ok_or(Error::Truncated)? as u64;
        v |= (b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok((v, i + 1));
        }
    }
    Err(Error::Truncated)
}

/// `obu_type` values (6.2.2).
pub(crate) const OBU_SEQUENCE_HEADER: u8 = 1;
pub(crate) const OBU_TEMPORAL_DELIMITER: u8 = 2;
pub(crate) const OBU_FRAME_HEADER: u8 = 3;
pub(crate) const OBU_TILE_GROUP: u8 = 4;
pub(crate) const OBU_METADATA: u8 = 5;
pub(crate) const OBU_FRAME: u8 = 6;
pub(crate) const OBU_REDUNDANT_FRAME_HEADER: u8 = 7;

/// An open bitstream unit (5.3.1).
pub(crate) struct Obu<'a> {
    pub obu_type: u8,
    /// The layer it belongs to, 0 without an extension header.
    pub temporal_id: u32,
    pub spatial_id: u32,
    pub payload: &'a [u8],
}

/// Takes the next OBU to decode off `data`, `None` at its end. One without `obu_has_size_field` runs
/// to the end. Those of a layer that is not in the operating point of `seq`, the last sequence header,
/// are left out (`drop_obu`).
pub(crate) fn next_obu<'a>(data: &mut &'a [u8], seq: Option<&SequenceHeader>) -> Result<Option<Obu<'a>>> {
    while let Some((&header, mut body)) = data.split_first() {
        if header & 0x80 != 0 {
            return Err(Error::Invalid("obu_forbidden_bit"));
        }
        let obu_type = (header >> 3) & 0xf;
        let has_extension = header & 4 != 0;
        let mut extension = 0;
        if has_extension {
            (extension, body) = body.split_first().map(|(&e, rest)| (u32::from(e), rest)).ok_or(Error::Truncated)?;
        }
        let (temporal_id, spatial_id) = (extension >> 5, (extension >> 3) & 3);
        let size = if header & 2 != 0 {
            let (size, n) = leb128(body)?;
            body = &body[n..];
            usize::try_from(size).map_err(|_| Error::Truncated)?
        } else {
            body.len()
        };
        let payload;
        (payload, *data) = body.split_at_checked(size).ok_or(Error::Truncated)?;
        let dropped = has_extension
            && !matches!(obu_type, OBU_SEQUENCE_HEADER | OBU_TEMPORAL_DELIMITER)
            && seq.is_some_and(|seq| seq.op_idc != 0 && ((seq.op_idc >> temporal_id) & 1 == 0 || (seq.op_idc >> (spatial_id + 8)) & 1 == 0));
        if !dropped {
            return Ok(Some(Obu { obu_type, temporal_id, spatial_id, payload }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_lengths_leb128_requires_termination() {
        for byte in [0x80, 0xff] {
            let mut data = [byte; 9];
            data[8] = 0; // A ninth byte cannot terminate an eight-byte AV1 LEB128.
            for len in 0..=data.len() {
                let result = std::panic::catch_unwind(|| leb128(&data[..len]));
                assert!(matches!(result.expect("LEB128 parsing must not panic"), Err(Error::Truncated)));
            }
        }
    }

    #[test]
    fn hostile_lengths_leb128_preserves_terminated_values() {
        assert_eq!(leb128(&[0]).unwrap(), (0, 1));
        for len in 1..=8 {
            let mut data = [0xff; 9];
            data[len - 1] = 0x7f;
            assert_eq!(leb128(&data).unwrap(), ((1u64 << (7 * len)) - 1, len));
        }
    }
}

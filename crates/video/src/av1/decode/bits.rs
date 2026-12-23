//! MSB-first bit reader for OBU headers and the uncompressed frame header (spec 4.10 descriptors).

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

/// The OBU at the start of `data` (5.3.1): its type, its payload, and the bytes after it. Without
/// `obu_has_size_field` it runs to the end.
pub(crate) fn split_obu(data: &[u8]) -> Result<(u8, &[u8], &[u8])> {
    let header = *data.first().ok_or(Error::Truncated)?;
    if header & 0x80 != 0 {
        return Err(Error::Invalid("obu_forbidden_bit"));
    }
    // obu_extension_flag adds a byte
    let body = data.get(1 + usize::from(header & 4 != 0)..).ok_or(Error::Truncated)?;
    let (payload, rest) = if header & 2 != 0 {
        let (size, n) = leb128(body)?;
        let size = usize::try_from(size).map_err(|_| Error::Truncated)?;
        body.get(n..).and_then(|body| body.split_at_checked(size)).ok_or(Error::Truncated)?
    } else {
        (body, &[][..])
    };
    Ok(((header >> 3) & 0xf, payload, rest))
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

//! Bounds-checked little-endian reading and writing.

use crate::{Result, VdbError};

/// A read position in a byte slice. Every read checks the remaining length first.
#[derive(Debug, Clone)]
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Moves to an absolute offset inside the data.
    pub(crate) fn seek(&mut self, pos: usize) -> Result<()> {
        if pos > self.data.len() {
            return Err(VdbError::Truncated { offset: pos });
        }
        self.pos = pos;
        Ok(())
    }

    pub(crate) fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(VdbError::Truncated { offset: self.pos })?;
        let slice = self.data.get(self.pos..end).ok_or(VdbError::Truncated { offset: self.pos })?;
        self.pos = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn i32(&mut self) -> Result<i32> {
        self.array().map(i32::from_le_bytes)
    }

    pub(crate) fn i64(&mut self) -> Result<i64> {
        self.array().map(i64::from_le_bytes)
    }

    pub(crate) fn f32(&mut self) -> Result<f32> {
        self.array().map(f32::from_le_bytes)
    }

    pub(crate) fn f64(&mut self) -> Result<f64> {
        self.array().map(f64::from_le_bytes)
    }

    pub(crate) fn vec3d(&mut self) -> Result<[f64; 3]> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }

    pub(crate) fn coord(&mut self) -> Result<[i32; 3]> {
        Ok([self.i32()?, self.i32()?, self.i32()?])
    }

    /// A length-prefixed string (`u32` byte count, then the bytes), at most `max` bytes.
    pub(crate) fn string(&mut self, max: usize) -> Result<String> {
        let len = usize::try_from(self.u32()?).map_err(|_| VdbError::LimitExceeded("string length"))?;
        if len > max {
            return Err(VdbError::LimitExceeded("string length"));
        }
        let bytes = self.bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    /// A node mask of `words` 64-bit words.
    pub(crate) fn mask(&mut self, words: usize) -> Result<Vec<u64>> {
        let bytes = self.bytes(words.checked_mul(8).ok_or(VdbError::LimitExceeded("mask size"))?)?;
        Ok(bytes.chunks_exact(8).map(|c| u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]])).collect())
    }
}

/// Little-endian output helpers.
pub(crate) trait Put {
    fn put_u8(&mut self, v: u8);
    fn put_u32(&mut self, v: u32);
    fn put_i32(&mut self, v: i32);
    fn put_i64(&mut self, v: i64);
    fn put_f32(&mut self, v: f32);
    fn put_f64(&mut self, v: f64);
    fn put_string(&mut self, s: &str) -> Result<()>;
    fn put_mask(&mut self, words: &[u64]);
}

impl Put for Vec<u8> {
    fn put_u8(&mut self, v: u8) {
        self.push(v);
    }
    fn put_u32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_i32(&mut self, v: i32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_i64(&mut self, v: i64) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(&mut self, v: f32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f64(&mut self, v: f64) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put_string(&mut self, s: &str) -> Result<()> {
        let len = u32::try_from(s.len()).map_err(|_| VdbError::Encode("string longer than 4 GiB".into()))?;
        self.put_u32(len);
        self.extend_from_slice(s.as_bytes());
        Ok(())
    }
    fn put_mask(&mut self, words: &[u64]) {
        for w in words {
            self.extend_from_slice(&w.to_le_bytes());
        }
    }
}

/// Whether bit `i` of a mask is set; `false` out of range.
pub(crate) fn bit(mask: &[u64], i: usize) -> bool {
    mask.get(i >> 6).is_some_and(|w| w >> (i & 63) & 1 == 1)
}

/// Sets bit `i` of a mask; ignored out of range.
pub(crate) fn set_bit(mask: &mut [u64], i: usize) {
    if let Some(w) = mask.get_mut(i >> 6) {
        *w |= 1u64 << (i & 63);
    }
}

/// Number of set bits.
pub(crate) fn count_on(mask: &[u64]) -> usize {
    mask.iter().map(|w| w.count_ones() as usize).sum()
}

//! A hash that is the same in every run, build and platform, for keys that are saved.

use std::fmt;

/// 128-bit FNV-1a. It keeps different content apart by accident, not against someone who looks for a collision.
pub(crate) struct StableHash(u128);

impl StableHash {
    pub(crate) const fn new() -> Self {
        StableHash(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d)
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    }

    /// `bytes` after their length, so parts that follow each other never run together.
    pub(crate) fn part(&mut self, bytes: &[u8]) {
        self.count(bytes.len());
        self.bytes(bytes);
    }

    pub(crate) fn count(&mut self, count: usize) {
        self.bytes(&(count as u64).to_le_bytes());
    }

    pub(crate) fn number(&mut self, number: f32) {
        self.bytes(&number.to_bits().to_le_bytes());
    }

    pub(crate) const fn finish(&self) -> u128 {
        self.0
    }

    /// The hash in 64 bits.
    pub(crate) const fn short(&self) -> u64 {
        (self.0 >> 64) as u64 ^ self.0 as u64
    }
}

/// The name of a unit variant goes in by `{:?}`: it stays the same where variants are added or change places.
impl fmt::Write for StableHash {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.bytes(text.as_bytes());
        Ok(())
    }
}

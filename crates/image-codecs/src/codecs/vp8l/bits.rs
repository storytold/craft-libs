//! The VP8L bit writer: values go out least significant bit first, packed into bytes from the
//! lowest bit up (RFC 9649 §3.2 read in reverse).

use super::may_allocate;
use crate::error::CodecError;

pub(super) struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
    allocation_failed: bool,
}

impl BitWriter {
    pub(super) fn new() -> Self {
        Self { out: Vec::new(), acc: 0, n: 0, allocation_failed: false }
    }

    /// Reserves room for about `bits` more bits; an allocator refusal is
    /// [`CodecError::LimitExceeded`].
    pub(super) fn reserve_bits(&mut self, bits: u64) -> Result<(), CodecError> {
        self.check_allocation()?;
        let bytes = usize::try_from(bits / 8 + 8).unwrap_or(usize::MAX);
        if !may_allocate() || self.out.try_reserve(bytes).is_err() {
            return Err(CodecError::LimitExceeded(format!("cannot allocate {bytes} bytes for the WebP bitstream")));
        }
        Ok(())
    }

    /// Writes the low `n` bits of `value` (`n` ≤ 32).
    #[inline(always)]
    pub(super) fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n <= 32 && (n == 32 || value >> n == 0));
        self.acc |= u64::from(value) << self.n;
        self.n += n;
        if self.n >= 32 {
            // The piece estimate can undercount. Grow only when the next word needs room.
            if self.out.capacity() - self.out.len() >= 4 || (!self.allocation_failed && may_allocate() && self.out.try_reserve(4).is_ok()) {
                self.out.extend_from_slice(&(self.acc as u32).to_le_bytes());
            } else {
                self.allocation_failed = true;
            }
            self.acc >>= 32;
            self.n -= 32;
        }
    }

    /// Appends everything `other` wrote, bit for bit.
    pub(super) fn append(&mut self, other: BitWriter) -> Result<(), CodecError> {
        other.check_allocation()?;
        self.reserve_bits(other.out.len() as u64 * 8)?;
        let (words, rest) = other.out.as_chunks::<4>();
        for w in words {
            self.put(u32::from_le_bytes(*w), 32);
        }
        for &b in rest {
            self.put(u32::from(b), 8);
        }
        self.put((other.acc & 0xffff_ffff) as u32, other.n);
        Ok(())
    }

    pub(super) fn check_allocation(&self) -> Result<(), CodecError> {
        if self.allocation_failed {
            return Err(CodecError::LimitExceeded("cannot grow the WebP bitstream".into()));
        }
        Ok(())
    }

    /// The bytes written, the last one padded with zero bits.
    pub(super) fn finish(mut self) -> Result<Vec<u8>, CodecError> {
        self.check_allocation()?;
        let bytes = self.n.div_ceil(8) as usize;
        if !may_allocate() || self.out.try_reserve(bytes).is_err() {
            return Err(CodecError::LimitExceeded("cannot finish the WebP bitstream".into()));
        }
        self.out.extend_from_slice(&self.acc.to_le_bytes()[..bytes]);
        Ok(self.out)
    }
}

//! The VP8L bit writer: values go out least significant bit first, packed into bytes from the
//! lowest bit up (RFC 9649 §3.2 read in reverse).

use crate::error::CodecError;

pub(super) struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    pub(super) fn new() -> Self {
        Self { out: Vec::new(), acc: 0, n: 0 }
    }

    /// Reserves room for about `bits` more bits; an allocator refusal is
    /// [`CodecError::LimitExceeded`].
    pub(super) fn reserve_bits(&mut self, bits: u64) -> Result<(), CodecError> {
        let bytes = usize::try_from(bits / 8 + 8).unwrap_or(usize::MAX);
        self.out.try_reserve(bytes).map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {bytes} bytes for the WebP bitstream")))
    }

    /// Writes the low `n` bits of `value` (`n` ≤ 32).
    #[inline(always)]
    pub(super) fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n <= 32 && (n == 32 || value >> n == 0));
        self.acc |= u64::from(value) << self.n;
        self.n += n;
        if self.n >= 32 {
            self.out.extend_from_slice(&(self.acc as u32).to_le_bytes());
            self.acc >>= 32;
            self.n -= 32;
        }
    }

    /// Appends everything `other` wrote, bit for bit.
    pub(super) fn append(&mut self, other: BitWriter) -> Result<(), CodecError> {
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

    /// The bytes written, the last one padded with zero bits.
    pub(super) fn finish(mut self) -> Vec<u8> {
        let bytes = self.n.div_ceil(8) as usize;
        self.out.extend_from_slice(&self.acc.to_le_bytes()[..bytes]);
        self.out
    }
}

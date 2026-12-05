//! ECMA-363 (4th edition), clause 10: inverse of the normative arithmetic encoder.
//! Bits travel least-significant-first within each byte; literal byte symbols are reversed.
use super::{Budget, large, malformed, push};
use crate::Result;
use std::collections::BTreeMap;

struct Histogram {
    counts: Vec<u16>,
    tree: Vec<u32>,
    total: u32,
}

impl Histogram {
    fn new() -> Self {
        Self { counts: vec![1], tree: vec![0, 1], total: 1 }
    }

    fn find(&self, target: u32) -> Result<(u32, u32, u32)> {
        let mut index = 0usize;
        let mut sum = 0;
        let mut step = self.counts.len();
        while step != 0 {
            let next = index + step;
            if next <= self.counts.len() {
                let value = self.tree.get(next).copied().unwrap_or(0);
                if sum + value <= target {
                    index = next;
                    sum += value;
                }
            }
            step >>= 1;
        }
        let frequency = self.counts.get(index).copied().filter(|f| *f > 0).ok_or_else(|| malformed("invalid arithmetic symbol"))?;
        Ok((index as u32, sum, u32::from(frequency)))
    }

    fn rebuild(&mut self) {
        self.tree.fill(0);
        self.total = 0;
        for (i, count) in self.counts.iter().enumerate() {
            self.total += u32::from(*count);
            let index = i + 1;
            // The arrays are allocated together; get_mut keeps corrupted indices out of this path.
            if let Some(v) = self.tree.get_mut(index) {
                *v += u32::from(*count);
            }
            let value = self.tree.get(index).copied().unwrap_or(0);
            let parent = index + (index & index.wrapping_neg());
            if let Some(v) = self.tree.get_mut(parent) {
                *v += value;
            }
        }
    }

    fn add(&mut self, symbol: u32, budget: &mut Budget) -> Result<()> {
        // §10.4.9 (normative) skips the update only for symbols above 0xFFFF; informative Annex A
        // also skips 0xFFFF itself. This follows §10.4.9. The two differ only for a compressed U16
        // value of 0xFFFE.
        if symbol > 0xffff {
            return Ok(());
        }
        let index = symbol as usize;
        if index >= self.counts.len() {
            let size = (index + 1).next_power_of_two();
            budget.bytes((size - self.counts.len()).checked_mul(6).ok_or_else(|| large("histogram"))?)?;
            self.counts.try_reserve_exact(size - self.counts.len()).map_err(|_| large("histogram allocation"))?;
            self.tree.try_reserve_exact(size + 1 - self.tree.len()).map_err(|_| large("histogram allocation"))?;
            self.counts.resize(size, 0);
            self.tree.resize(size + 1, 0);
            budget.work(size)?;
            self.rebuild();
        }
        if self.total >= 0x1fff {
            budget.work(self.counts.len())?;
            for count in &mut self.counts {
                *count /= 2;
            }
            if let Some(escape) = self.counts.first_mut() {
                *escape += 1;
            }
            self.rebuild();
        }
        if let Some(count) = self.counts.get_mut(index) {
            *count += 1;
        }
        self.total += 1;
        let mut i = index + 1;
        while let Some(value) = self.tree.get_mut(i) {
            *value += 1;
            i += i & i.wrapping_neg();
        }
        Ok(())
    }
}

/// Each block starts a fresh coder and fresh contexts. Context labels are internal: only
/// sharing the same histogram for occurrences of the same specification label matters.
pub(super) struct Reader<'a, 'b> {
    data: &'a [u8],
    bit: usize,
    low: u32,
    high: u32,
    code: u32,
    contexts: BTreeMap<&'static str, Histogram>,
    compressed: bool,
    no_compression: bool,
    pub budget: &'b mut Budget,
}

impl<'a, 'b> Reader<'a, 'b> {
    pub fn new(data: &'a [u8], no_compression: bool, budget: &'b mut Budget) -> Result<Self> {
        data.len().checked_mul(8).and_then(|n| n.checked_add(16)).ok_or_else(|| large("bit stream exceeds the address space"))?;
        let mut r = Self { data, bit: 0, low: 0, high: 0xffff, code: 0, contexts: BTreeMap::new(), compressed: false, no_compression, budget };
        for _ in 0..16 {
            r.code = (r.code << 1) | r.bit()?;
        }
        Ok(r)
    }

    fn bit(&mut self) -> Result<u32> {
        // Sixteen bits of lookahead may run beyond the block. They are not input: each
        // symbol separately verifies that its consumed bits were physically present.
        if self.bit >= self.data.len().saturating_mul(8).saturating_add(16) {
            return Err(malformed("truncated bit stream"));
        }
        let value = self.data.get(self.bit / 8).map_or(0, |v| (v >> (self.bit % 8)) & 1);
        self.bit += 1;
        Ok(u32::from(value))
    }

    fn target(&mut self, total: u32) -> Result<u32> {
        self.budget.work(1)?;
        if total == 0 || self.code < self.low || self.code > self.high {
            return Err(malformed("invalid arithmetic interval"));
        }
        Ok(((self.code - self.low + 1) * total - 1) / (self.high - self.low + 1))
    }

    fn interval(&mut self, lower: u32, count: u32, total: u32) -> Result<()> {
        let range = self.high - self.low + 1;
        let high = self.low + range * (lower + count) / total;
        let low = self.low + range * lower / total;
        if high <= low {
            return Err(malformed("empty arithmetic interval"));
        }
        self.high = high - 1;
        self.low = low;
        while (self.high ^ self.low) & 0x8000 == 0 {
            self.low = (self.low << 1) & 0xffff;
            self.high = ((self.high << 1) | 1) & 0xffff;
            self.code = ((self.code << 1) | self.bit()?) & 0xffff;
        }
        while self.low & 0x4000 != 0 && self.high & 0x4000 == 0 {
            self.low = (self.low << 1) & 0x7fff;
            self.high = ((self.high << 1) | 0x8001) & 0xffff;
            self.code = (((self.code ^ 0x4000) << 1) | self.bit()?) & 0xffff;
        }
        if self.bit.saturating_sub(16) > self.data.len().saturating_mul(8) {
            return Err(malformed("truncated arithmetic value"));
        }
        Ok(())
    }

    fn uniform(&mut self, range: u32) -> Result<u32> {
        let value = self.target(range)?;
        self.interval(value, 1, range)?;
        Ok(value)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok((self.uniform(256)? as u8).reverse_bits())
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes([self.u8()?, self.u8()?, self.u8()?, self.u8()?]))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from(self.u32()?) | (u64::from(self.u32()?) << 32))
    }
    pub fn f32(&mut self) -> Result<f32> {
        let v = f32::from_bits(self.u32()?);
        if v.is_finite() { Ok(v) } else { Err(malformed("non-finite floating-point value")) }
    }
    pub fn f64(&mut self) -> Result<f64> {
        let v = f64::from_bits(self.u64()?);
        if v.is_finite() { Ok(v) } else { Err(malformed("non-finite floating-point value")) }
    }
    pub fn vector<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f32()?;
        }
        Ok(out)
    }
    pub fn string(&mut self) -> Result<String> {
        let n = usize::from(self.u16()?);
        let mut bytes = Vec::new();
        for _ in 0..n {
            let value = self.u8()?;
            push(&mut bytes, value, self.budget)?;
        }
        String::from_utf8(bytes).map_err(|_| malformed("name is not UTF-8"))
    }
    pub fn index(&mut self, range: usize) -> Result<u32> {
        if range == 0 {
            return Err(malformed("index into an empty pool"));
        }
        let value = if self.no_compression || range > 0x3ffe {
            self.u32()?
        } else {
            self.compressed = true;
            self.uniform(range as u32)?
        };
        if value as usize >= range {
            return Err(malformed("index outside its pool"));
        }
        Ok(value)
    }
    pub fn compressed(&mut self, context: &'static str, width: u8) -> Result<u32> {
        if self.no_compression {
            return self.literal(width);
        }
        self.compressed = true;
        if !self.contexts.contains_key(context) {
            self.budget.bytes(128)?;
            self.contexts.insert(context, Histogram::new());
        }
        let total = self.contexts.get(context).map_or(0, |h| h.total);
        let target = self.target(total)?;
        let (symbol, lower, count) = self.contexts.get(context).ok_or_else(|| malformed("missing histogram"))?.find(target)?;
        self.interval(lower, count, total)?;
        self.contexts.get_mut(context).ok_or_else(|| malformed("missing histogram"))?.add(symbol, self.budget)?;
        if symbol != 0 {
            let value = symbol - 1;
            if (width == 1 && value > u32::from(u8::MAX)) || (width == 2 && value > u32::from(u16::MAX)) {
                return Err(malformed("compressed scalar exceeds its width"));
            }
            return Ok(value);
        }
        let value = self.literal(width)?;
        if let Some(symbol) = value.checked_add(1) {
            self.contexts.get_mut(context).ok_or_else(|| malformed("missing histogram"))?.add(symbol, self.budget)?;
        }
        Ok(value)
    }
    fn literal(&mut self, width: u8) -> Result<u32> {
        match width {
            1 => Ok(u32::from(self.u8()?)),
            2 => Ok(u32::from(self.u16()?)),
            4 => self.u32(),
            _ => Err(malformed("invalid scalar width")),
        }
    }
    pub fn byte_position(&self) -> Result<usize> {
        let bits = self.bit.saturating_sub(16);
        if self.compressed || !bits.is_multiple_of(8) {
            return Err(malformed("expected an uncompressed byte boundary"));
        }
        Ok(bits / 8)
    }
    /// Encoded image bytes are a raw tail, independent of the file's compression profile.
    pub fn raw_rest(&mut self) -> Result<&'a [u8]> {
        let start = self.byte_position()?;
        let rest = self.data.get(start..).ok_or_else(|| malformed("raw block extent"))?;
        self.budget.work(rest.len())?;
        self.bit = self.data.len().checked_mul(8).and_then(|v| v.checked_add(16)).ok_or_else(|| large("bit offset overflow"))?;
        self.code = 0;
        Ok(rest)
    }
    pub fn finish(&mut self) -> Result<()> {
        if self.compressed && self.u32()? != 0 {
            return Err(malformed("nonzero arithmetic terminator"));
        }
        let used = self.bit.saturating_sub(16);
        if used.div_ceil(8) != self.data.len() {
            return Err(malformed("unexpected trailing block data"));
        }
        Ok(())
    }
}

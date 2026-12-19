//! Independent, test-only implementation of the normative ECMA-363 clause 10 encoder.
//! The production decoder uses a Fenwick histogram; this small writer uses ordered maps.
use std::collections::BTreeMap;

pub struct Encoder {
    low: u32,
    high: u32,
    pending: usize,
    bytes: Vec<u8>,
    bits: usize,
    contexts: BTreeMap<&'static str, BTreeMap<u32, u32>>,
    compressed: bool,
}
impl Encoder {
    pub fn new() -> Self {
        Self { low: 0, high: 65535, pending: 0, bytes: Vec::new(), bits: 0, contexts: BTreeMap::new(), compressed: false }
    }
    fn bit(&mut self, bit: u32) {
        if self.bits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        self.bytes[self.bits / 8] |= (bit as u8) << (self.bits % 8);
        self.bits += 1;
    }
    fn symbol(&mut self, lower: u32, frequency: u32, total: u32) {
        let width = self.high - self.low + 1;
        self.high = self.low + width * (lower + frequency) / total - 1;
        self.low += width * lower / total;
        while (self.low ^ self.high) & 0x8000 == 0 {
            let bit = self.low >> 15;
            self.bit(bit);
            for _ in 0..self.pending {
                self.bit(1 - bit);
            }
            self.pending = 0;
            self.low = (self.low << 1) & 65535;
            self.high = ((self.high << 1) | 1) & 65535;
        }
        while self.low & 0x4000 != 0 && self.high & 0x4000 == 0 {
            self.low = (self.low << 1) & 0x7fff;
            self.high = ((self.high << 1) | 0x8001) & 65535;
            self.pending += 1;
        }
    }
    pub fn u8(&mut self, value: u8) {
        self.symbol(u32::from(value.reverse_bits()), 1, 256);
    }
    pub fn u16(&mut self, value: u16) {
        for b in value.to_le_bytes() {
            self.u8(b);
        }
    }
    pub fn u32(&mut self, value: u32) {
        for b in value.to_le_bytes() {
            self.u8(b);
        }
    }
    pub fn floats(&mut self, values: &[f32]) {
        for v in values {
            self.u32(v.to_bits());
        }
    }
    pub fn string(&mut self, value: &str) {
        self.u16(value.len() as u16);
        for b in value.bytes() {
            self.u8(b);
        }
    }
    pub fn index(&mut self, value: u32, range: u32) {
        assert!(value < range);
        if range > 0x3ffe {
            self.u32(value);
        } else {
            self.compressed = true;
            self.symbol(value, 1, range);
        }
    }
    fn add(&mut self, context: &'static str, symbol: u32) {
        if symbol > 65535 {
            return;
        }
        let h = self.contexts.get_mut(context).unwrap();
        if h.values().sum::<u32>() >= 8191 {
            for count in h.values_mut() {
                *count /= 2;
            }
            *h.entry(0).or_default() += 1;
        }
        *h.entry(symbol).or_default() += 1;
    }
    pub fn dynamic(&mut self, context: &'static str, value: u32, width: u8) {
        self.compressed = true;
        let h = self.contexts.entry(context).or_insert_with(|| BTreeMap::from([(0, 1)]));
        let symbol = value.checked_add(1).filter(|s| h.get(s).copied().unwrap_or(0) > 0).unwrap_or(0);
        let count = h.get(&symbol).copied().unwrap();
        let lower = h.range(..symbol).map(|(_, n)| n).sum();
        let total = h.values().sum();
        self.symbol(lower, count, total);
        self.add(context, symbol);
        if symbol == 0 {
            match width {
                1 => self.u8(value as u8),
                2 => self.u16(value as u16),
                4 => self.u32(value),
                _ => panic!("test encoder width"),
            }
            if let Some(symbol) = value.checked_add(1) {
                self.add(context, symbol);
            }
        }
    }
    pub fn finish(mut self) -> Vec<u8> {
        if self.compressed {
            self.u32(0);
        }
        self.bytes
    }
}

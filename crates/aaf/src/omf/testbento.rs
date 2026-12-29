//! A builder of version 2 Bento containers for tests, entry by entry.

use super::bento::MAGIC;

/// Standard ids of the specification.
pub(crate) const ASCII: u32 = 21;
/// Property ID for a global type name.
pub(crate) const TYPE_NAME: u32 = 23;
pub(crate) const PROPERTY_NAME: u32 = 24;
pub(crate) const REFERENCES: u32 = 31;
pub(crate) const REFERENCE_DATA: u32 = 32;

/// A test fixture builder for version 2 Bento containers.
pub(crate) struct Standard {
    little: bool,
    /// The length of a TOC buffer in KiB. The caller ends the buffers of a longer TOC.
    pub buffer: u16,
    /// Bytes stored before the TOC.
    pub data: Vec<u8>,
    /// Encoded TOC entries.
    pub toc: Vec<u8>,
}

impl Standard {
    /// Creates an empty container in the selected byte order.
    pub fn new(little: bool) -> Standard {
        Standard { little, buffer: 256, data: Vec::new(), toc: Vec::new() }
    }

    /// Encodes a 16-bit integer in container byte order.
    pub fn u16(&self, n: u16) -> [u8; 2] {
        if self.little { n.to_le_bytes() } else { n.to_be_bytes() }
    }

    /// Encodes a 32-bit integer in container byte order.
    pub fn u32(&self, n: u32) -> [u8; 4] {
        if self.little { n.to_le_bytes() } else { n.to_be_bytes() }
    }

    /// One TOC operation with its operands.
    pub fn op(&mut self, op: u8, operands: &[u32]) {
        self.toc.push(op);
        for &n in operands {
            self.toc.extend(self.u32(n));
        }
    }

    /// The bytes of a value, as its first segment (operation 5) or a later one (6).
    pub fn segment(&mut self, op: u8, bytes: &[u8]) {
        self.op(op, &[self.data.len() as u32, bytes.len() as u32]);
        self.data.extend_from_slice(bytes);
    }

    /// Gives the property or type `id` its global name.
    pub fn name(&mut self, id: u32, kind: u32, name: &str) {
        self.op(1, &[id, kind, ASCII]);
        self.segment(5, name.as_bytes());
    }

    /// The object `id` that holds a reference list of (key, object id) pairs.
    pub fn list(&mut self, id: u32, pairs: &[(u32, u32)]) {
        let bytes: Vec<u8> = pairs.iter().flat_map(|&(key, id)| [self.u32(key), self.u32(id)].concat()).collect();
        self.op(1, &[id, REFERENCES, REFERENCE_DATA]);
        self.segment(5, &bytes);
    }

    /// Returns the data, TOC, and label as a single file.
    pub fn finish(self) -> Vec<u8> {
        let mut out = self.data.clone();
        out.extend_from_slice(&self.toc);
        out.extend_from_slice(&MAGIC);
        out.extend(if self.little { [1, 1] } else { [0, 0] });
        out.extend(self.u16(self.buffer));
        out.extend(self.u16(2));
        out.extend(self.u16(0));
        out.extend(self.u32(self.data.len() as u32));
        out.extend(self.u32(self.toc.len() as u32));
        out
    }
}

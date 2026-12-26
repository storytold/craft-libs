//! The decoder input buffers of the P-STD (H.222.0 §2.5.2.3), as the writer keeps them: the bytes
//! each buffer holds, and when they leave it.

use std::collections::BTreeMap;

/// One input buffer B_n: the PES payload bytes of one stream id (all private stream 1
/// sub-streams share one).
pub(super) struct Buffer {
    pub(super) stream_id: u8,
    /// BS_n in bytes.
    pub(super) size: u64,
    /// The P-STD_buffer_scale (1024-byte units when set) and P-STD_buffer_size coding `size`.
    pub(super) kilobytes: bool,
    pub(super) units: u16,
    /// Bytes in the buffer that have not been removed yet, by removal time (27 MHz).
    removals: BTreeMap<i64, u64>,
    /// Sum of `removals`.
    fill: u64,
    /// The next PES packet of this stream id carries the P-STD buffer size.
    pub(super) size_due: bool,
}

impl Buffer {
    pub(super) fn new(stream_id: u8, size: u64, kilobytes: bool, units: u16) -> Self {
        Self { stream_id, size, kilobytes, units, removals: BTreeMap::new(), fill: 0, size_due: true }
    }

    /// Removes what has been decoded by `time`.
    pub(super) fn advance(&mut self, time: i64) {
        while let Some(entry) = self.removals.first_entry() {
            if *entry.key() > time {
                break;
            }
            let bytes = entry.remove();
            self.fill = self.fill.saturating_sub(bytes);
        }
    }

    /// Adds `bytes` that leave the buffer at `removal`.
    pub(super) fn add(&mut self, removal: i64, bytes: u64) {
        if bytes > 0 {
            *self.removals.entry(removal).or_insert(0) += bytes;
            self.fill += bytes;
        }
    }

    /// Bytes that are still in the buffer at `time`: those removed at or after it.
    pub(super) fn held_from(&self, time: i64) -> u64 {
        self.removals.range(time..).map(|(_, n)| n).sum()
    }

    /// The earliest time (27 MHz) at which `bytes` more fit: `i64::MIN` when they fit now, after
    /// what [`Buffer::advance`] removed, and `None` when they never fit.
    pub(super) fn room_at(&self, bytes: u64) -> Option<i64> {
        let Some(mut over) = (self.fill + bytes).checked_sub(self.size).filter(|&n| n > 0) else { return Some(i64::MIN) };
        for (&t, &n) in &self.removals {
            if n >= over {
                return Some(t);
            }
            over -= n;
        }
        None
    }
}

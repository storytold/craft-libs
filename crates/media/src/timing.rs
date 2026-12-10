//! Packet timing for audio read from containers whose timestamps are coarser than a sample.
//! [`contiguous_starts`] turns each packet's container timestamp into a start position in output
//! samples so decoded packets lie back to back instead of leaving clicks.

#![warn(missing_docs)]

/// Where the container puts one audio packet, for [`contiguous_starts`]. Build it with [`PacketTime::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketTime {
    stamp: i64,
    stamped: bool,
    samples: Option<i64>,
}

impl PacketTime {
    /// A packet with its container timestamp `stamp`, in output samples.
    ///
    /// `stamped` tells whether `stamp` is the packet's own. A Matroska frame after the first in a laced
    /// block without a duration repeats the block's timestamp, so it is not. `samples` is how many
    /// samples the packet decodes to, when known.
    #[must_use]
    pub const fn new(stamp: i64, stamped: bool, samples: Option<i64>) -> Self {
        Self { stamp, stamped, samples }
    }
}

/// Packet start positions in output samples: each packet starts where the previous one ends,
/// unless its own timestamp is more than `tolerance` samples from there (a real gap or overlap in
/// the recording) or the previous packet's length is unknown; then it starts at its timestamp.
///
/// Container timestamps are coarser than a sample. Matroska stores milliseconds, and a remux to MP4
/// turns that rounding into uneven sample durations: a 1024-sample AAC frame at 48 kHz lasts
/// 21.33 ms, so frames are stamped at 0, 1008, 2064, 3072… Placing each decoded packet at its
/// stamp overwrote the end of one packet and left a hole of silence after another, a click every
/// few packets: crackling throughout playback and export (`storytold/effectcraft#1546`,
/// `storytold/filmcraft#359`).
pub fn contiguous_starts(packets: impl IntoIterator<Item = PacketTime>, tolerance: i64) -> Vec<i64> {
    let tolerance = tolerance.max(0).unsigned_abs();
    let mut next = None;
    packets.into_iter().map(|p| place_packet(p, &mut next, tolerance)).collect()
}

/// Where `packet` starts when the previous packet ended at `next` (`None` when that packet's length
/// is unknown, or for the first packet): at `next` if the packet is unstamped or its stamp is within
/// `tolerance` samples of it, otherwise at its own stamp.
pub fn packet_start(packet: PacketTime, next: Option<i64>, tolerance: u64) -> i64 {
    match next {
        Some(n) if !packet.stamped || n.abs_diff(packet.stamp) <= tolerance => n,
        _ => packet.stamp,
    }
}

/// One step of [`contiguous_starts`] for a caller that places packets one at a time: returns where
/// `packet` starts (see [`packet_start`]) and moves `next` to where it ends, or to `None` when its
/// length is unknown.
pub fn place_packet(packet: PacketTime, next: &mut Option<i64>, tolerance: u64) -> i64 {
    let start = packet_start(packet, *next, tolerance);
    *next = packet.samples.and_then(|n| start.checked_add(n));
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1024-sample frames at 48 kHz stamped to the nearest millisecond, then back in samples.
    fn ms_stamps(count: i64) -> Vec<i64> {
        (0..count).map(|k| (k * 1024 * 1000 + 24_000) / 48_000 * 48).collect()
    }

    fn timed(stamps: &[i64], samples: Option<i64>) -> Vec<PacketTime> {
        stamps.iter().map(|&stamp| PacketTime { stamp, stamped: true, samples }).collect()
    }

    #[test]
    fn rounded_stamps_give_back_to_back_packets() {
        let stamps = ms_stamps(200);
        assert_eq!(&stamps[..4], [0, 1008, 2064, 3072]);
        let starts = contiguous_starts(timed(&stamps, Some(1024)), 512);
        assert_eq!(starts, (0..200).map(|k| k * 1024).collect::<Vec<_>>());
    }

    #[test]
    fn real_gaps_and_overlaps_resynchronise() {
        // A 100 ms gap after packet 3, then a packet stamped 600 samples early.
        let mut stamps: Vec<i64> = (0..8).map(|k| k * 1024).collect();
        for s in &mut stamps[4..] {
            *s += 4800;
        }
        stamps[7] -= 600;
        let starts = contiguous_starts(timed(&stamps, Some(1024)), 512);
        assert_eq!(starts, [0, 1024, 2048, 3072, 8896, 9920, 10944, 11368]);
        // Within the tolerance: runs on.
        stamps[7] += 200;
        assert_eq!(contiguous_starts(timed(&stamps, Some(1024)), 512)[7], 11968);
    }

    #[test]
    fn unstamped_packets_follow_on_and_unknown_lengths_resynchronise() {
        let packets = [0, 1024, 1024, 1024, 4096].map(|stamp| PacketTime { stamp, stamped: true, samples: Some(1024) });
        let mut laced = packets;
        laced[2].stamped = false;
        laced[3].stamped = false;
        assert_eq!(contiguous_starts(laced, 512), [0, 1024, 2048, 3072, 4096]);
        let mut unknown = timed(&[0, 1024, 2100, 3124], Some(1024));
        unknown[1].samples = None;
        assert_eq!(contiguous_starts(unknown, 512), [0, 1024, 2100, 3124]);
    }

    #[test]
    fn hostile_values_stay_finite() {
        let packets = [
            PacketTime { stamp: i64::MAX, stamped: true, samples: Some(i64::MAX) },
            PacketTime { stamp: i64::MIN, stamped: false, samples: Some(-5) },
            PacketTime { stamp: 0, stamped: true, samples: Some(i64::MIN) },
            PacketTime { stamp: 7, stamped: true, samples: None },
        ];
        assert_eq!(contiguous_starts(packets, i64::MIN).len(), 4);
        assert_eq!(contiguous_starts(packets, i64::MAX).len(), 4);
        assert!(contiguous_starts([], 512).is_empty());
    }
}

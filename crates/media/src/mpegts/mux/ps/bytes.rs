//! The bytes of a program stream: pack headers (H.222.0 §2.5.3.3), system headers (§2.5.3.5),
//! PES packet headers (§2.4.3.6), padding packets, and the DVD-Video sub-stream headers of private
//! stream 1.

use super::super::pes::{WRAP_90K, timestamp};

/// The SCR is a 33-bit base at 90 kHz and a 9-bit extension, 300 ticks of 27 MHz per base tick.
pub(super) const WRAP_SCR: i64 = WRAP_90K * 300;

/// Bytes in a pack header without stuffing.
pub(super) const PACK_HEADER: usize = 14;

/// Bytes of a system header before its stream entries.
pub(super) const SYSTEM_HEADER_FIXED: usize = 12;

/// The bytes of a PES header before its optional fields: start code, stream id,
/// PES_packet_length, two flag bytes and PES_header_data_length.
pub(super) const PES_FIXED: usize = 9;

/// A PES extension holding only the P-STD buffer size: the flag byte and two bytes.
pub(super) const PSTD_EXTENSION: usize = 3;

/// A padding packet's start code, stream id and length.
pub(super) const PADDING_FIXED: usize = 6;

/// Most stuffing bytes a PES header may hold (§2.4.3.6).
pub(super) const MAX_PES_STUFFING: usize = 32;

/// The program end code (§2.5.3.2).
pub(super) const END_CODE: [u8; 4] = [0, 0, 1, 0xB9];

/// Writes a pack header (no stuffing) with this SCR (27 MHz, written modulo 2^33 × 300) and
/// program_mux_rate (50 bytes per second units, 22 bits).
pub(super) fn pack_header(out: &mut Vec<u8>, scr: i64, mux_rate: u32) {
    let v = scr.rem_euclid(WRAP_SCR);
    let (base, ext) = (v / 300, v % 300);
    out.extend_from_slice(&[
        0,
        0,
        1,
        0xBA,
        // '01', SCR base [32..30], marker, SCR base [29..28]
        0x40 | ((base >> 27) & 0x38) as u8 | 0x04 | ((base >> 28) & 0x03) as u8,
        (base >> 20) as u8,
        // SCR base [19..15], marker, SCR base [14..13]
        ((base >> 12) & 0xF8) as u8 | 0x04 | ((base >> 13) & 0x03) as u8,
        (base >> 5) as u8,
        // SCR base [4..0], marker, SCR extension [8..7]
        ((base << 3) & 0xF8) as u8 | 0x04 | ((ext >> 7) & 0x03) as u8,
        // SCR extension [6..0], marker
        ((ext << 1) & 0xFE) as u8 | 0x01,
        (mux_rate >> 14) as u8,
        (mux_rate >> 6) as u8,
        // program_mux_rate [5..0], two markers
        ((mux_rate << 2) & 0xFC) as u8 | 0x03,
        // five reserved bits, pack_stuffing_length 0
        0xF8,
    ]);
}

/// One stream entry of a system header: the stream id (or 0xB8 / 0xB9 for all audio or all
/// video streams), the scale (`true` for 1024-byte units) and the bound in those units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) stream_id: u8,
    pub(super) kilobytes: bool,
    pub(super) units: u16,
}

/// The fields of a system header.
pub(super) struct SystemHeader<'a> {
    pub(super) rate_bound: u32,
    pub(super) audio_bound: u8,
    pub(super) video_bound: u8,
    pub(super) audio_lock: bool,
    pub(super) video_lock: bool,
    pub(super) entries: &'a [Entry],
}

/// The bytes of a system header (§2.5.3.5): variable rate, not a CSPS.
pub(super) fn system_header(h: &SystemHeader<'_>) -> Vec<u8> {
    let length = 6 + 3 * h.entries.len();
    let mut v = Vec::with_capacity(SYSTEM_HEADER_FIXED + 3 * h.entries.len());
    v.extend_from_slice(&[0, 0, 1, 0xBB, (length >> 8) as u8, length as u8]);
    let r = h.rate_bound;
    v.extend_from_slice(&[
        // marker, rate_bound [21..15]
        0x80 | ((r >> 15) & 0x7F) as u8,
        (r >> 7) as u8,
        // rate_bound [6..0], marker
        ((r << 1) & 0xFE) as u8 | 0x01,
        // audio_bound, fixed_flag 0, CSPS_flag 0
        (h.audio_bound & 0x3F) << 2,
        // system_audio_lock_flag, system_video_lock_flag, marker, video_bound
        u8::from(h.audio_lock) << 7 | u8::from(h.video_lock) << 6 | 0x20 | (h.video_bound & 0x1F),
        // packet_rate_restriction_flag 0, reserved_bits
        0x7F,
    ]);
    for e in h.entries {
        v.extend_from_slice(&[e.stream_id, 0xC0 | u8::from(e.kilobytes) << 5 | ((e.units >> 8) & 0x1F) as u8, e.units as u8]);
    }
    v
}

/// What a PES packet header holds besides the stream id and length.
pub(super) struct PesHeader {
    pub(super) stream_id: u8,
    /// Bytes after PES_packet_length.
    pub(super) length: u16,
    /// data_alignment_indicator.
    pub(super) aligned: bool,
    pub(super) pts: Option<i64>,
    /// Written only with a PTS.
    pub(super) dts: Option<i64>,
    /// P-STD_buffer_scale and P-STD_buffer_size.
    pub(super) pstd: Option<(bool, u16)>,
    pub(super) stuffing: usize,
}

impl PesHeader {
    /// PES_header_data_length.
    pub(super) fn data_length(&self) -> usize {
        let ts = match (self.pts, self.dts) {
            (Some(_), Some(_)) => 10,
            (Some(_), None) => 5,
            _ => 0,
        };
        ts + if self.pstd.is_some() { PSTD_EXTENSION } else { 0 } + self.stuffing
    }

    /// Appends the header (§2.4.3.6: not scrambled, original, PTS and DTS, the P-STD buffer size
    /// in a PES extension, stuffing bytes).
    pub(super) fn write(&self, out: &mut Vec<u8>) {
        let [hi, lo] = self.length.to_be_bytes();
        let flags = match (self.pts, self.dts) {
            (Some(_), Some(_)) => 0xC0,
            (Some(_), None) => 0x80,
            _ => 0,
        } | u8::from(self.pstd.is_some());
        out.extend_from_slice(&[0, 0, 1, self.stream_id, hi, lo, 0x81 | u8::from(self.aligned) << 2, flags, self.data_length() as u8]);
        match (self.pts, self.dts) {
            (Some(p), Some(d)) => {
                out.extend_from_slice(&timestamp(3, p));
                out.extend_from_slice(&timestamp(1, d));
            }
            (Some(p), None) => out.extend_from_slice(&timestamp(2, p)),
            _ => {}
        }
        if let Some((kilobytes, units)) = self.pstd {
            // only P-STD_buffer_flag set, the three reserved bits, then '01', the scale and size
            out.extend_from_slice(&[0x1E, 0x40 | u8::from(kilobytes) << 5 | ((units >> 8) & 0x1F) as u8, units as u8]);
        }
        out.resize(out.len() + self.stuffing, 0xFF);
    }
}

/// Appends a padding packet of `total` bytes (at least [`PADDING_FIXED`]).
pub(super) fn padding(out: &mut Vec<u8>, total: usize) {
    let n = total.saturating_sub(PADDING_FIXED);
    out.extend_from_slice(&[0, 0, 1, 0xBE, (n >> 8) as u8, n as u8]);
    out.resize(out.len() + n, 0xFF);
}

/// The DVD-Video LPCM fields after the first access unit pointer: emphasis off, mute off, the
/// frame number (modulo 20) of the first frame, the sample size, rate and channel count, and a
/// dynamic range byte of 0x80 (no change).
pub(super) fn lpcm_fields(frame_number: u64, bits: u32, sample_rate: u32, channels: u32) -> [u8; 3] {
    let quantization = match bits {
        20 => 1,
        24 => 2,
        _ => 0,
    };
    let rate = u8::from(sample_rate == 96_000);
    [(frame_number % 20) as u8, quantization << 6 | rate << 4 | ((channels.saturating_sub(1)) & 7) as u8, 0x80]
}

//! An independent reading of the program streams the writer makes: every pack, system header and
//! PES packet checked against H.222.0's syntax, and the decoder model (§2.5.2) replayed from the
//! bytes and the SCRs.

use std::collections::{BTreeMap, HashMap};

/// One PES packet (or padding packet) of a pack.
#[derive(Debug, Clone)]
pub struct Packet {
    pub stream_id: u8,
    /// Byte offset of its first payload byte in its pack.
    pub payload_at: usize,
    pub payload: Vec<u8>,
    pub pts: Option<i64>,
    pub dts: Option<i64>,
    /// P-STD_buffer_scale (1024-byte units) and P-STD_buffer_size.
    pub pstd: Option<(bool, u16)>,
    pub aligned: bool,
}

#[derive(Debug, Clone)]
pub struct Pack {
    pub offset: usize,
    pub size: usize,
    /// 27 MHz.
    pub scr: i64,
    pub mux_rate: u32,
    pub system_header: Option<Vec<u8>>,
    pub packets: Vec<Packet>,
}

/// The fields of a system header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemHeader {
    pub rate_bound: u32,
    pub audio_bound: u8,
    pub video_bound: u8,
    pub fixed: bool,
    pub csps: bool,
    /// (stream id, bound in bytes).
    pub bounds: Vec<(u8, u64)>,
}

fn timestamp(b: &[u8], prefix: u8) -> i64 {
    assert_eq!(b[0] >> 4, prefix, "timestamp prefix");
    assert_eq!([b[0] & 1, b[2] & 1, b[4] & 1], [1, 1, 1], "timestamp marker bits");
    (((b[0] >> 1) & 7) as i64) << 30 | (b[1] as i64) << 22 | ((b[2] >> 1) as i64) << 15 | (b[3] as i64) << 7 | (b[4] >> 1) as i64
}

pub fn system_header(b: &[u8]) -> SystemHeader {
    assert_eq!(&b[..4], &[0, 0, 1, 0xBB]);
    let len = u16::from_be_bytes([b[4], b[5]]) as usize;
    assert_eq!(len + 6, b.len());
    assert_eq!((len - 6) % 3, 0);
    assert_eq!((b[6] >> 7, b[8] & 1, (b[10] >> 5) & 1, b[11] & 0x7F), (1, 1, 1, 0x7F), "system header markers and reserved bits");
    let rate_bound = u32::from(b[6] & 0x7F) << 15 | u32::from(b[7]) << 7 | u32::from(b[8]) >> 1;
    let bounds = b[12..]
        .chunks(3)
        .map(|e| {
            assert_eq!(e[1] >> 6, 3, "'11' before the buffer bound");
            let units = u64::from(e[1] & 0x1F) << 8 | u64::from(e[2]);
            (e[0], units * if e[1] & 0x20 != 0 { 1024 } else { 128 })
        })
        .collect();
    SystemHeader { rate_bound, audio_bound: b[9] >> 2, video_bound: b[10] & 0x1F, fixed: b[9] & 2 != 0, csps: b[9] & 1 != 0, bounds }
}

/// Reads a PES packet's header (H.222.0 syntax) at `p`; returns the packet and its length.
fn pes(b: &[u8], at: usize) -> (Packet, usize) {
    let id = b[at + 3];
    let len = 6 + u16::from_be_bytes([b[at + 4], b[at + 5]]) as usize;
    assert!(at + len <= b.len(), "a packet runs past its pack");
    if matches!(id, 0xBE | 0xBF | 0xBC | 0xFF) {
        if id == 0xBE {
            assert!(b[at + 6..at + len].iter().all(|&x| x == 0xFF), "padding bytes");
        }
        return (
            Packet { stream_id: id, payload_at: at + 6, payload: b[at + 6..at + len].to_vec(), pts: None, dts: None, pstd: None, aligned: false },
            len,
        );
    }
    let h = &b[at..at + len];
    assert_eq!(h[6] & 0xC0, 0x80, "MPEG-2 PES header");
    assert_eq!(h[6] & 0x30, 0, "not scrambled");
    let flags = h[7];
    assert_ne!(flags >> 6, 1, "PTS_DTS_flags 01 is forbidden");
    assert_eq!(flags & 0x3E, 0, "no ESCR, ES rate, trick mode, copy info or CRC");
    let end = 9 + h[8] as usize;
    let mut i = 9;
    let (mut pts, mut dts) = (None, None);
    if flags & 0x80 != 0 {
        pts = Some(timestamp(&h[i..i + 5], if flags & 0x40 != 0 { 3 } else { 2 }));
        i += 5;
        if flags & 0x40 != 0 {
            dts = Some(timestamp(&h[i..i + 5], 1));
            i += 5;
        }
    }
    let mut pstd = None;
    if flags & 1 != 0 {
        assert_eq!(h[i], 0x1E, "only the P-STD buffer field in the PES extension");
        assert_eq!(h[i + 1] >> 6, 1);
        pstd = Some((h[i + 1] & 0x20 != 0, u16::from(h[i + 1] & 0x1F) << 8 | u16::from(h[i + 2])));
        i += 3;
    }
    assert!(end - i <= 32, "at most 32 stuffing bytes");
    assert!(h[i..end].iter().all(|&x| x == 0xFF), "stuffing bytes");
    (Packet { stream_id: id, payload_at: at + end, payload: h[end..].to_vec(), pts, dts, pstd, aligned: h[6] & 4 != 0 }, len)
}

/// Every pack of `ps`, checked against the syntax; also whether it ends with the program end code.
pub fn walk(ps: &[u8]) -> (Vec<Pack>, bool) {
    let mut packs = Vec::new();
    let mut at = 0;
    while at < ps.len() {
        if ps[at..] == [0, 0, 1, 0xB9] {
            return (packs, true);
        }
        let b = &ps[at..];
        assert_eq!(&b[..4], &[0, 0, 1, 0xBA], "a pack at {at}");
        assert_eq!(b[4] >> 6, 1, "MPEG-2 pack header");
        assert_eq!([b[4] & 4, b[6] & 4, b[8] & 4, b[9] & 1, b[12] & 3], [4, 4, 4, 1, 3], "pack header markers");
        let base = (((b[4] >> 3) & 7) as i64) << 30
            | ((b[4] & 3) as i64) << 28
            | (b[5] as i64) << 20
            | ((b[6] >> 3) as i64) << 15
            | ((b[6] & 3) as i64) << 13
            | (b[7] as i64) << 5
            | (b[8] >> 3) as i64;
        let ext = (((b[8] & 3) as i64) << 7) | (b[9] >> 1) as i64;
        assert!(ext < 300);
        let mux_rate = u32::from(b[10]) << 14 | u32::from(b[11]) << 6 | u32::from(b[12]) >> 2;
        assert_eq!(b[13] >> 3, 0x1F, "reserved bits");
        let mut i = 14 + (b[13] & 7) as usize;
        let mut system_header = None;
        if b[i..].starts_with(&[0, 0, 1, 0xBB]) {
            let len = 6 + u16::from_be_bytes([b[i + 4], b[i + 5]]) as usize;
            system_header = Some(b[i..i + len].to_vec());
            i += len;
        }
        let mut packets = Vec::new();
        while i + 4 <= b.len() && b[i..i + 3] == [0, 0, 1] && !matches!(b[i + 3], 0xB9 | 0xBA) {
            let (p, len) = pes(b, i);
            packets.push(p);
            i += len;
        }
        packs.push(Pack { offset: at, size: i, scr: base * 300 + ext, mux_rate, system_header, packets });
        at += i;
    }
    (packs, false)
}

/// The sub-stream id of a private stream 1 packet, and the bytes of its sub-stream header.
pub fn sub_stream(p: &Packet) -> Option<(u8, usize)> {
    if p.stream_id != 0xBD {
        return None;
    }
    let id = *p.payload.first()?;
    Some((
        id,
        match id {
            0x80..=0x8F => 4,
            0xA0..=0xAF => 7,
            _ => 1,
        },
    ))
}

/// One elementary stream of the model: its PES stream id and sub-stream id, and its access units
/// in decoding order (bytes and decoding time, 90 kHz).
pub struct EsModel {
    pub stream_id: u8,
    pub sub_id: Option<u8>,
    pub units: Vec<(usize, i64)>,
}

/// Replays the P-STD of H.222.0 §2.5.2 on `packs`: each payload byte arrives at
/// `SCR + (i - i') / program_mux_rate` (equation 2-21), enters its stream id's buffer, and every
/// access unit leaves at its DTS. A private stream 1 sub-stream header leaves with the last access
/// unit whose bytes are in its packet. Checks that every access unit is in whole by its DTS, that
/// none of its bytes arrived more than `max_delay` (90 kHz) before it, that no buffer holds more
/// than its size (`sizes`, by stream id) while a packet arrives, and that packs do not overlap.
pub fn replay(packs: &[Pack], streams: &[EsModel], sizes: &HashMap<u8, u64>, max_delay: i64) {
    // the time of byte `i` of a pack, scaled by mux_rate (27 MHz × mux_rate), exactly
    let at = |p: &Pack, i: usize| p.scr as i128 * p.mux_rate as i128 + (i as i128 - 8) * 540_000;
    for w in packs.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        assert!(b.scr > a.scr, "SCR goes back at pack {}", b.offset);
        assert!(
            at(b, 0) * a.mux_rate as i128 >= at(a, a.size) * b.mux_rate as i128,
            "pack at {} starts before the one before it has arrived",
            b.offset
        );
        assert!(b.scr - a.scr <= 18_900_000, "SCRs {} apart at pack {}", b.scr - a.scr, b.offset);
    }
    // position in each stream's access units: (unit index, bytes of it seen)
    let mut pos: HashMap<(u8, Option<u8>), (usize, usize)> = HashMap::new();
    // per buffer: removal time (27 MHz) -> bytes
    let mut held: HashMap<u8, BTreeMap<i64, u64>> = HashMap::new();
    for pack in packs {
        for p in &pack.packets {
            if !matches!(p.stream_id, 0xBD | 0xC0..=0xEF) {
                continue;
            }
            let (sub_id, skip) = sub_stream(p).map_or((None, 0), |(id, n)| (Some(id), n));
            let es = streams.iter().find(|s| s.stream_id == p.stream_id && s.sub_id == sub_id).expect("a packet of an unknown stream");
            let rate = pack.mux_rate as i128;
            let first = at(pack, p.payload_at);
            let (mut unit, mut seen) = pos.get(&(p.stream_id, sub_id)).copied().unwrap_or((0, 0));
            let buf = held.entry(p.stream_id).or_default();
            // what was decoded before the packet's first byte has left the buffer
            buf.retain(|t, _| (*t as i128) * rate >= first);
            let mut bytes = p.payload.len() - skip;
            let mut offset = p.payload_at + skip;
            let mut last_dts = None;
            while bytes > 0 {
                let (size, dts) = es.units[unit];
                let take = bytes.min(size - seen);
                let td = dts as i128 * 300 * rate;
                assert!(
                    td - at(pack, offset) <= max_delay as i128 * 300 * rate,
                    "a byte of unit {unit} of 0x{:02X} waits longer than max_delay",
                    p.stream_id
                );
                assert!(at(pack, offset + take - 1) <= td, "unit {unit} of 0x{:02X} {sub_id:?} is not in by its DTS", p.stream_id);
                *buf.entry(dts * 300).or_default() += take as u64;
                last_dts = Some(dts);
                bytes -= take;
                offset += take;
                seen += take;
                if seen == size {
                    unit += 1;
                    seen = 0;
                }
            }
            if let Some(d) = last_dts {
                *buf.entry(d * 300).or_default() += skip as u64;
            }
            pos.insert((p.stream_id, sub_id), (unit, seen));
            // an upper bound of the fill while the packet arrives: all delivered so far, minus what
            // was decoded before its first byte
            let fill: u64 = buf.values().sum();
            let size = sizes[&p.stream_id];
            assert!(fill <= size, "buffer 0x{:02X} holds {fill} of {size} bytes at pack {}", p.stream_id, pack.offset);
        }
    }
    for s in streams {
        let (unit, seen) = pos.get(&(s.stream_id, s.sub_id)).copied().unwrap_or((0, 0));
        assert_eq!((unit, seen), (s.units.len(), 0), "stream 0x{:02X} {:?}: not every unit was written", s.stream_id, s.sub_id);
    }
}

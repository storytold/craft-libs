//! The `.sub` half of a VobSub pair: subpicture units in an MPEG-2 program stream.
//!
//! The units travel in private stream 1 PES packets whose first payload byte is the sub-stream id
//! (`0x20` to `0x3F`: subpicture stream 0 to 31). A unit larger than one packet continues in the
//! next packets of its stream; only the first carries the presentation time stamp. The program
//! stream syntax is ITU-T H.222.0 | ISO/IEC 13818-1, §2.5.3 (packs) and §2.4.3.6 (PES packets).

use super::{Error, Result};
use crate::bitmap::{tick_from_90k, tick_to_90k, warn};
use crate::time::Tick;

const PACK_START: u8 = 0xBA;
const PROGRAM_END: u8 = 0xB9;
const SYSTEM_HEADER: u8 = 0xBB;
const PRIVATE_STREAM_1: u8 = 0xBD;
const PADDING_STREAM: u8 = 0xBE;
/// The pack size of DVD program streams, which `.sub` files keep.
const PACK_SIZE: usize = 2048;
const PACK_HEADER_SIZE: usize = 14;
/// The first subpicture sub-stream id.
const SUBPICTURE_BASE: u8 = 0x20;
/// The 33-bit range of an MPEG time stamp.
const PTS_RANGE: i64 = 1 << 33;
/// How long a pack takes at the program mux rate, in 90 kHz units (2048 bytes at 10.08 Mbit/s).
const PACK_TICKS: i64 = 147;
/// How far ahead of its presentation time a unit's first pack is sent, in 90 kHz units.
const SEND_AHEAD: i64 = 9_000;

/// One subpicture unit found in a program stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubUnit {
    /// Subpicture stream number, 0 to 31.
    pub stream: u8,
    /// The presentation time stamp of the unit's first packet.
    pub pts: Option<Tick>,
    /// Byte offset of the pack that holds the unit's first packet (the `.idx` `filepos`).
    pub position: u64,
    /// The unit's bytes, as [`decode_spu`](super::decode_spu) reads them.
    pub data: Vec<u8>,
}

struct Open {
    pts: Option<Tick>,
    position: u64,
    data: Vec<u8>,
}

/// Finds the subpicture units of every subpicture stream in a program stream (a `.sub` file, or a
/// DVD `.vob`), in stream order. Other streams are skipped, as is a packet whose PES header is
/// malformed; bytes that are not a start code are skipped to the next one. A unit cut off by the
/// end of the data, or by a new unit of its stream, is dropped with a warning. A packet with a
/// time stamp starts a new unit, except that one repeating the open unit's time stamp continues
/// it unless its bytes start a unit.
pub fn scan_sub(data: &[u8]) -> Result<(Vec<SubUnit>, Vec<String>)> {
    if data.len() > crate::MAX_INPUT {
        return Err(Error::TooLarge("subpicture file"));
    }
    let mut units = Vec::new();
    let mut warnings = Vec::new();
    let mut open: Vec<Option<Open>> = (0..32).map(|_| None).collect();
    let mut pack_position = 0u64;
    let mut pos = 0usize;
    while let Some(start) = find_start_code(data, pos) {
        let Some(&id) = data.get(start + 3) else { break };
        pos = start + 4;
        match id {
            PACK_START => {
                pack_position = start as u64;
                let Some(&mode) = data.get(start + 4) else { break };
                pos = if mode & 0xC0 == 0x40 {
                    let Some(&stuffing) = data.get(start + 13) else { break };
                    start + PACK_HEADER_SIZE + usize::from(stuffing & 7)
                } else {
                    // ISO/IEC 11172-1 pack header.
                    start + 12
                };
            }
            PROGRAM_END => {}
            0xBB..=0xFF => {
                let Some(length) = data.get(start + 4..start + 6) else { break };
                let end = start + 6 + usize::from(u16::from_be_bytes([length[0], length[1]]));
                pos = end;
                if id != PRIVATE_STREAM_1 {
                    continue;
                }
                let Some(packet) = data.get(start + 6..end) else {
                    warn(&mut warnings, || format!("the packet at byte {start} is cut off"));
                    break;
                };
                if let Some((pts, payload)) = private_payload(packet) {
                    collect(payload, pts, pack_position, &mut open, &mut units, &mut warnings);
                }
            }
            _ => {}
        }
    }
    for (stream, unit) in open.iter().enumerate() {
        if let Some(unit) = unit {
            warn(&mut warnings, || format!("subpicture stream {stream}: the unit at byte {} is cut off", unit.position));
        }
    }
    Ok((units, warnings))
}

/// The next `00 00 01` at or after `from`.
fn find_start_code(data: &[u8], from: usize) -> Option<usize> {
    let rest = data.get(from..)?;
    rest.windows(3).position(|w| w == [0, 0, 1]).map(|i| from + i)
}

/// The time stamp and the payload after the PES header of an MPEG-2 private stream 1 packet;
/// `None` for a packet whose `PTS_DTS_flags` are `01`, which H.222.0 §2.4.3.7 forbids, or whose
/// header is too short for the time stamps it declares.
fn private_payload(packet: &[u8]) -> Option<(Option<Tick>, &[u8])> {
    let &[flags, pts_dts, header_length] = packet.get(..3)? else { return None };
    if flags & 0xC0 != 0x80 {
        return None;
    }
    let stamps = match pts_dts >> 6 {
        0 => 0,
        2 => 5,
        3 => 10,
        _ => return None,
    };
    if usize::from(header_length) < stamps {
        return None;
    }
    let payload = packet.get(3 + usize::from(header_length)..)?;
    let pts = if stamps > 0 { packet.get(3..8).map(read_timestamp).map(tick_from_90k) } else { None };
    Some((pts, payload))
}

fn read_timestamp(b: &[u8]) -> i64 {
    let at = |i: usize| i64::from(b.get(i).copied().unwrap_or(0));
    ((at(0) >> 1) & 7) << 30 | at(1) << 22 | (at(2) >> 1) << 15 | at(3) << 7 | at(4) >> 1
}

fn collect(payload: &[u8], pts: Option<Tick>, position: u64, open: &mut [Option<Open>], units: &mut Vec<SubUnit>, warnings: &mut Vec<String>) {
    let Some((&sub_id, mut bytes)) = payload.split_first() else { return };
    if !(SUBPICTURE_BASE..SUBPICTURE_BASE + 32).contains(&sub_id) {
        return;
    }
    let stream = sub_id - SUBPICTURE_BASE;
    let Some(slot) = open.get_mut(usize::from(stream)) else { return };
    // A packet with a new time stamp starts a new unit; one without continues the open one, and so
    // does one that repeats the open unit's time stamp, unless its bytes start a unit.
    if let Some(unit) = slot.as_ref()
        && pts.is_some()
        && (pts != unit.pts || starts_unit(&unit.data, bytes))
    {
        warn(warnings, || format!("subpicture stream {stream}: the unit at byte {} is cut off", unit.position));
        *slot = None;
    }
    while !bytes.is_empty() {
        let unit = slot.get_or_insert_with(|| Open { pts, position, data: Vec::new() });
        let size = unit_size(&unit.data, bytes);
        let want = size.map_or(2, |s| s.saturating_sub(unit.data.len()));
        let take = want.min(bytes.len());
        unit.data.extend_from_slice(&bytes[..take]);
        bytes = &bytes[take..];
        match size {
            Some(size) if size < 4 => {
                warn(warnings, || format!("subpicture stream {stream}: a unit at byte {} has size {size}", unit.position));
                *slot = None;
                return;
            }
            Some(size) if unit.data.len() >= size => {
                if let Some(done) = slot.take() {
                    units.push(SubUnit { stream, pts: done.pts, position: done.position, data: done.data });
                }
                // Bytes after a complete unit in the same packet are not a unit of their own.
                return;
            }
            _ => {}
        }
    }
}

/// Whether a packet's `bytes` that repeat the time stamp of an open unit (`have`, still short of
/// its size) start a new unit instead of continuing it. A unit's time stamp belongs in its first
/// packet only (US 5,721,720), but some streams repeat it on the packets that continue the unit,
/// so the time stamp alone does not tell. The bytes start a unit when they begin with a unit
/// header (a control table offset of at least 4 and below the unit's size) and cannot continue
/// the open unit: they run past its size, they are exactly the unit their header declares, or
/// they repeat the open unit's own header.
fn starts_unit(have: &[u8], bytes: &[u8]) -> bool {
    let word = |b: &[u8], i: usize| b.get(i..i + 2).map(|w| usize::from(u16::from_be_bytes([w[0], w[1]])));
    let (Some(size), Some(table), Some(open_size)) = (word(bytes, 0), word(bytes, 2), unit_size(have, &[])) else {
        return false;
    };
    (4..size).contains(&table) && (bytes.len() > open_size.saturating_sub(have.len()) || bytes.len() == size || have.get(..4) == bytes.get(..4))
}

/// The size of the unit whose first bytes are `have` followed by `more`, once two bytes are known.
fn unit_size(have: &[u8], more: &[u8]) -> Option<usize> {
    let mut head = have.iter().chain(more).take(2);
    let hi = *head.next()?;
    let lo = *head.next()?;
    Some(usize::from(u16::from_be_bytes([hi, lo])))
}

/// Writes subpicture units as a program stream of 2048-byte packs, each unit starting a pack and
/// its first packet carrying its time as the presentation time stamp; the first pack also holds
/// the system header. Returns the stream and each unit's pack position (its `.idx` `filepos`).
/// Units are written in the order given; streams are numbered 0 to 31. A stream that would be
/// larger than [`MAX_INPUT`](crate::MAX_INPUT), which [`scan_sub`] reads, is refused.
///
/// The stream holds the units' packs only, as a `.sub` cut from a disc does: the system clock
/// reference rises through a unit's packs, then jumps to 0.1 s before the next unit's time. So
/// two successive packs' clocks can be more than 0.7 s apart, which H.222.0 §2.7.1 does not allow
/// in a complete program stream (that would take a padding pack for every 0.7 s without a unit):
/// they are where a unit's time is more than 0.8 s after the clock of the pack before it.
pub fn write_sub(units: &[(u8, Tick, &[u8])]) -> Result<(Vec<u8>, Vec<u64>)> {
    let mut out = Vec::new();
    let mut positions = Vec::with_capacity(units.len());
    let mut clock: Option<i64> = None;
    for &(stream, time, data) in units {
        if stream >= 32 {
            return Err(Error::Invalid("subpicture stream number"));
        }
        let pts = tick_to_90k(time);
        if !(0..PTS_RANGE).contains(&pts) {
            return Err(Error::Invalid("time outside the 33-bit presentation clock"));
        }
        positions.push(out.len() as u64);
        let mut rest = data;
        let mut first = true;
        while first || !rest.is_empty() {
            // The system clock reference rises from pack to pack, leading the units' times.
            let scr = match clock {
                Some(c) if !first => c + PACK_TICKS,
                Some(c) => (c + PACK_TICKS).max(pts - SEND_AHEAD),
                None => (pts - SEND_AHEAD).max(0),
            } % PTS_RANGE;
            if out.len() + PACK_SIZE > crate::MAX_INPUT {
                return Err(Error::TooLarge("subpicture file"));
            }
            let pack_start = out.len();
            write_pack_header(&mut out, scr);
            if clock.is_none() {
                write_system_header(&mut out);
            }
            clock = Some(scr);
            // PES header: start code, length, flags, header length, time stamp; then the sub-stream id.
            let header = 6 + 3 + if first { 5 } else { 0 } + 1;
            let room = PACK_SIZE - (out.len() - pack_start) - header;
            let take = room.min(rest.len());
            let gap = room - take;
            // A gap too small for a padding packet goes into the PES header as stuffing bytes.
            let stuffing = if gap < 6 { gap } else { 0 };
            let length = header - 6 + stuffing + take;
            out.extend_from_slice(&[0, 0, 1, PRIVATE_STREAM_1]);
            out.extend_from_slice(&(length as u16).to_be_bytes());
            out.push(0x81);
            out.push(if first { 0x80 } else { 0x00 });
            out.push((if first { 5 } else { 0 } + stuffing) as u8);
            if first {
                write_timestamp(&mut out, pts);
            }
            out.extend(std::iter::repeat_n(0xFF, stuffing));
            out.push(SUBPICTURE_BASE + stream);
            out.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if gap >= 6 {
                out.extend_from_slice(&[0, 0, 1, PADDING_STREAM]);
                out.extend_from_slice(&((gap - 6) as u16).to_be_bytes());
                out.extend(std::iter::repeat_n(0xFF, gap - 6));
            }
            first = false;
        }
    }
    Ok((out, positions))
}

/// A system header (H.222.0 §2.5.3.5), which the first pack of a program stream carries: DVD's
/// rate bound, no audio or video streams, and private stream 1 with a 58 KB buffer bound.
fn write_system_header(out: &mut Vec<u8>) {
    let rate: u32 = 25_200;
    out.extend_from_slice(&[
        0,
        0,
        1,
        SYSTEM_HEADER,
        0,
        9,
        0x80 | (rate >> 15) as u8,
        (rate >> 7) as u8,
        (((rate & 0x7F) << 1) | 1) as u8,
        0x00,
        0x20,
        0x7F,
        PRIVATE_STREAM_1,
        0xE0,
        58,
    ]);
}

/// An MPEG-2 pack header with the system clock reference `scr` (90 kHz, no extension) and DVD's
/// program mux rate (10.08 Mbit/s).
fn write_pack_header(out: &mut Vec<u8>, scr: i64) {
    let s = scr as u64;
    let rate: u32 = 25_200;
    out.extend_from_slice(&[
        0,
        0,
        1,
        PACK_START,
        0x44 | (((s >> 30) & 7) << 3) as u8 | ((s >> 28) & 3) as u8,
        ((s >> 20) & 0xFF) as u8,
        0x04 | (((s >> 15) & 0x1F) << 3) as u8 | ((s >> 13) & 3) as u8,
        ((s >> 5) & 0xFF) as u8,
        0x04 | ((s & 0x1F) << 3) as u8,
        0x01,
        (rate >> 14) as u8,
        (rate >> 6) as u8,
        (((rate & 0x3F) << 2) | 3) as u8,
        0xF8,
    ]);
}

/// A presentation time stamp with the `0010` prefix (PTS only).
fn write_timestamp(out: &mut Vec<u8>, pts: i64) {
    let t = pts as u64;
    out.extend_from_slice(&[
        0x21 | (((t >> 30) & 7) << 1) as u8,
        ((t >> 22) & 0xFF) as u8,
        0x01 | (((t >> 15) & 0x7F) << 1) as u8,
        ((t >> 7) & 0xFF) as u8,
        0x01 | ((t & 0x7F) << 1) as u8,
    ]);
}
